//! Importing a self-hosted Outline wiki as reference material.
//!
//! Every document becomes an archived item (searchable, used for dedupe,
//! never scheduled unless you restore it). Syncs are incremental: documents
//! are listed newest-edit first and paging stops at the last sync's cursor.
//! Edited documents update their item's title and text (keeping its status
//! and schedule); callers re-enrich the ones that had been enriched.

use crate::db::NewItem;
use crate::dedupe;
use crate::ingest::Vault;
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

const KEYCHAIN_SERVICE: &str = "com.maetek.roost";
/// Where keys were kept before the app identifier changed; moved on first read.
const LEGACY_KEYCHAIN_SERVICE: &str = "dev.tony.roost";
const KEYCHAIN_ACCOUNT: &str = "outline-api-key";
const CURSOR_KEY: &str = "outline_cursor";
const LAST_SYNC_KEY: &str = "outline_last_sync";
const PAGE: usize = 100;

// ---------------------------------------------------------------- API key

fn keychain() -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).context("opening the Keychain")
}

/// The Outline API key from the macOS Keychain, if one is saved.
pub fn api_key() -> Result<Option<String>> {
    match keychain()?.get_password() {
        Ok(k) if !k.trim().is_empty() => Ok(Some(k)),
        Ok(_) | Err(keyring::Error::NoEntry) => migrate_legacy_key(),
        Err(e) => Err(anyhow!("reading the Outline API key from the Keychain: {e}")),
    }
}

/// Move a key saved under the old service name to the current one.
fn migrate_legacy_key() -> Result<Option<String>> {
    let legacy = keyring::Entry::new(LEGACY_KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .context("opening the Keychain")?;
    match legacy.get_password() {
        Ok(k) if !k.trim().is_empty() => {
            set_api_key(&k)?;
            let _ = legacy.delete_credential();
            Ok(Some(k))
        }
        // Missing, empty or unreadable: there's simply no key yet.
        _ => Ok(None),
    }
}

pub fn set_api_key(key: &str) -> Result<()> {
    keychain()?
        .set_password(key.trim())
        .map_err(|e| anyhow!("saving the Outline API key to the Keychain: {e}"))
}

pub fn forget_api_key() -> Result<()> {
    match keychain()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(anyhow!("removing the Outline API key from the Keychain: {e}")),
    }
}

// ---------------------------------------------------------------- client

pub struct Client {
    http: reqwest::Client,
    base: String,
    key: String,
}

/// Who the API key belongs to (to confirm a key works).
#[derive(Debug, Clone, Serialize)]
pub struct Whoami {
    pub user: String,
    pub team: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub text: Option<String>,
    /// Relative, e.g. `/doc/onboarding-AbC123`.
    #[serde(default)]
    pub url: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl Client {
    pub fn new(base_url: &str, key: &str) -> Result<Self> {
        let base = base_url.trim().trim_end_matches('/').to_string();
        if !(base.starts_with("https://") || base.starts_with("http://")) {
            bail!("the Outline URL must start with https://");
        }
        Ok(Self {
            http: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(10))
                .timeout(std::time::Duration::from_secs(60))
                .build()?,
            base,
            key: key.trim().to_string(),
        })
    }

    async fn post<T: serde::de::DeserializeOwned>(&self, method: &str, body: serde_json::Value) -> Result<T> {
        let res = self
            .http
            .post(format!("{}/api/{method}", self.base))
            .bearer_auth(&self.key)
            .json(&body)
            .send()
            .await
            .with_context(|| format!("can't reach Outline at {}", self.base))?;
        let status = res.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            bail!("Outline rejected the API key (401) — check it in Outline → Settings → API");
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            bail!("Outline is rate-limiting requests (429) — try again in a minute");
        }
        if !status.is_success() {
            let text = res.text().await.unwrap_or_default();
            bail!("Outline {method} failed ({status}): {}", text.chars().take(200).collect::<String>());
        }
        #[derive(Deserialize)]
        struct Envelope<T> {
            data: T,
        }
        let env: Envelope<T> = res
            .json()
            .await
            .with_context(|| format!("unexpected response from Outline {method}"))?;
        Ok(env.data)
    }

    pub async fn whoami(&self) -> Result<Whoami> {
        #[derive(Deserialize)]
        struct Named {
            name: String,
        }
        #[derive(Deserialize)]
        struct Info {
            user: Named,
            team: Named,
        }
        let info: Info = self.post("auth.info", json!({})).await?;
        Ok(Whoami {
            user: info.user.name,
            team: info.team.name,
        })
    }

    /// One page of documents, most recently edited first.
    pub async fn list(&self, offset: usize) -> Result<Vec<Doc>> {
        self.post(
            "documents.list",
            json!({ "offset": offset, "limit": PAGE, "sort": "updatedAt", "direction": "DESC" }),
        )
        .await
    }

    /// A single document (for lists that come back without text).
    pub async fn info(&self, id: &str) -> Result<Doc> {
        self.post("documents.info", json!({ "id": id })).await
    }

    fn doc_url(&self, doc: &Doc) -> Option<String> {
        doc.url.as_ref().map(|u| format!("{}{}", self.base, u))
    }
}

// ---------------------------------------------------------------- sync

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncReport {
    pub at: String,
    /// New documents imported as reference items.
    pub added: usize,
    /// Documents whose text changed since the last sync.
    pub updated: usize,
    /// Documents matched to an item you'd already saved (same URL).
    pub linked: usize,
    pub unchanged: usize,
    /// Documents that couldn't be fetched (sync stops at the first).
    pub error: Option<String>,
    /// Items whose text changed and had been AI-enriched: re-enrich these.
    #[serde(skip)]
    pub reenrich: Vec<i64>,
}

/// Bring the vault up to date with Outline. `progress(done)` is called as
/// documents are processed. The report is also saved for status displays.
pub async fn sync(
    vault: &impl Vault,
    client: &Client,
    mut progress: impl FnMut(usize),
) -> Result<SyncReport> {
    let cursor: Option<DateTime<Utc>> = vault
        .with(|db| db.get_setting(CURSOR_KEY))?
        .and_then(|c| DateTime::parse_from_rfc3339(&c).ok())
        .map(|d| d.with_timezone(&Utc));
    let mut report = SyncReport::default();
    let mut newest: Option<DateTime<Utc>> = None;
    let mut offset = 0;
    let mut done = 0;

    let outcome: Result<()> = async {
        'pages: loop {
            let docs = client.list(offset).await?;
            let n = docs.len();
            for mut doc in docs {
                if cursor.is_some_and(|c| doc.updated_at <= c) {
                    break 'pages; // everything older was synced last time
                }
                if doc.text.is_none() {
                    doc = client.info(&doc.id).await?;
                }
                apply(vault, client, &doc, &mut report)?;
                newest = newest.max(Some(doc.updated_at));
                done += 1;
                progress(done);
            }
            if n < PAGE {
                break;
            }
            offset += n;
        }
        Ok(())
    }
    .await;

    if let Err(e) = outcome {
        report.error = Some(format!("{e:#}"));
    }
    report.at = Utc::now().to_rfc3339();
    vault.with(|db| {
        // Only advance the cursor after a complete run; a partial one will
        // revisit the same documents (harmlessly: unchanged ones are skipped).
        if report.error.is_none() {
            if let Some(n) = newest {
                db.set_setting(CURSOR_KEY, &n.to_rfc3339())?;
            }
        }
        db.set_setting(LAST_SYNC_KEY, &serde_json::to_string(&report)?)
    })?;
    Ok(report)
}

/// The last sync's report, if there has been one.
pub fn last_sync(db: &crate::Db) -> Result<Option<SyncReport>> {
    Ok(db
        .get_setting(LAST_SYNC_KEY)?
        .and_then(|s| serde_json::from_str(&s).ok()))
}

/// Forget the sync cursor, so the next sync re-checks every document.
pub fn reset_cursor(db: &crate::Db) -> Result<()> {
    db.set_setting(CURSOR_KEY, "")
}

fn apply(vault: &impl Vault, client: &Client, doc: &Doc, report: &mut SyncReport) -> Result<()> {
    let source_id = format!("outline:{}", doc.id);
    let updated_at = doc.updated_at.to_rfc3339();
    let title = if doc.title.trim().is_empty() { "Untitled".to_string() } else { doc.title.trim().to_string() };
    let text = doc.text.clone().unwrap_or_default();
    let url = client.doc_url(doc);

    vault.with(|db| {
        if let Some((item, seen)) = db.find_by_source(&source_id)? {
            if seen.as_deref() == Some(updated_at.as_str()) {
                report.unchanged += 1;
                return Ok(());
            }
            db.update_from_source(item.id, &title, &text, &source_id, &updated_at)?;
            if item.enriched_at.is_some() {
                report.reenrich.push(item.id);
            }
            report.updated += 1;
            return Ok(());
        }
        // Saved earlier from the browser? Attach it instead of duplicating.
        if let Some(url) = &url {
            if let Some(d) = dedupe::find_by_url(db, url)? {
                if d.item.source_id.is_none() {
                    db.update_from_source(d.item.id, &title, &text, &source_id, &updated_at)?;
                    if d.item.enriched_at.is_some() {
                        report.reenrich.push(d.item.id);
                    }
                    report.linked += 1;
                    return Ok(());
                }
            }
        }
        let new = NewItem {
            kind: "outline".into(),
            title,
            url,
            content: Some(text),
        };
        db.insert_reference(&new, &source_id, &updated_at)?;
        report.added += 1;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;

    fn doc(id: &str, title: &str, text: &str, updated: &str) -> Doc {
        Doc {
            id: id.into(),
            title: title.into(),
            text: Some(text.into()),
            url: Some(format!("/doc/{id}")),
            updated_at: DateTime::parse_from_rfc3339(updated).unwrap().with_timezone(&Utc),
        }
    }

    #[test]
    fn apply_adds_updates_links_and_skips_unchanged() {
        let db = Db::open_in_memory().unwrap();
        let client = Client::new("https://wiki.invalid/", "k").unwrap();
        let mut r = SyncReport::default();

        let d1 = doc("a1", "Runbook", "v1", "2026-01-01T00:00:00Z");
        apply(&db, &client, &d1, &mut r).unwrap();
        let (item, _) = db.find_by_source("outline:a1").unwrap().unwrap();
        assert_eq!((item.kind.as_str(), item.status.as_str()), ("outline", "archived"));
        assert_eq!(item.url.as_deref(), Some("https://wiki.invalid/doc/a1"));
        assert_eq!(db.due_count().unwrap(), 0); // reference only

        apply(&db, &client, &d1, &mut r).unwrap(); // same version
        db.set_enrichment(item.id, Some("s"), &[], None).unwrap();
        let d1b = doc("a1", "Runbook v2", "v2", "2026-02-01T00:00:00Z");
        apply(&db, &client, &d1b, &mut r).unwrap();
        let updated = db.get(item.id).unwrap();
        assert_eq!((updated.title.as_str(), updated.content.as_deref()), ("Runbook v2", Some("v2")));
        assert_eq!(updated.summary.as_deref(), Some("s")); // kept until re-enriched
        assert_eq!(r.reenrich, vec![item.id]);

        // A page saved from the browser earlier gets linked, not duplicated.
        let saved = db
            .insert(&NewItem {
                kind: "url".into(),
                title: "From browser".into(),
                url: Some("https://wiki.invalid/doc/b2/".into()),
                content: Some("page text".into()),
            })
            .unwrap();
        apply(&db, &client, &doc("b2", "Guide", "md", "2026-03-01T00:00:00Z"), &mut r).unwrap();
        let linked = db.get(saved).unwrap();
        assert_eq!(linked.source_id.as_deref(), Some("outline:b2"));
        assert_eq!(linked.status, "active"); // your item keeps its status

        assert_eq!((r.added, r.updated, r.linked, r.unchanged), (1, 1, 1, 1));
    }

    #[test]
    fn client_validates_url() {
        assert!(Client::new("outline.local", "k").is_err());
        assert_eq!(Client::new("https://w.invalid/", "k").unwrap().base, "https://w.invalid");
    }
}
