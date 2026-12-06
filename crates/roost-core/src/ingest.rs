//! The one capture pipeline every entry point uses (CLI, app, hotkey,
//! extension, Outline sync).
//!
//! It's split into network steps and DB steps because the app holds the vault
//! behind a mutex and must not keep it locked across an `await`:
//!
//! ```text
//! let new = ingest::prepare(input).await?;          // network: fetch page
//! let id  = db.insert(&new)?;                       // db
//! let e   = enricher.enrich(&text).await;           // network: Ollama
//! ingest::store_enrichment(&db, id, e.as_ref())?;   // db
//! ```
//!
//! [`add`] runs the capture half (dedupe check, fetch, insert) for any
//! [`Vault`]; callers enrich afterwards, inline (CLI) or in the background
//! (app).

use crate::capture;
use crate::db::{Db, Item, NewItem};
use crate::dedupe::{self, Duplicate, MatchKind};
use crate::enrich::{Enricher, Enrichment};
use crate::settings::Settings;
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Short, synchronous access to the vault. The CLI owns a [`Db`]; the app
/// locks a mutex per call. [`add`] never holds access across an `await`.
pub trait Vault {
    fn with<T>(&self, f: impl FnOnce(&Db) -> Result<T>) -> Result<T>;
}

impl Vault for Db {
    fn with<T>(&self, f: impl FnOnce(&Db) -> Result<T>) -> Result<T> {
        f(self)
    }
}

/// What to do when a capture matches something already saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnDuplicate {
    /// Don't save; report the match so the caller can ask.
    #[default]
    Report,
    /// Don't save; bring the existing item back (active, due now).
    Bump,
    /// Skip the check and save regardless.
    Save,
}

#[derive(Debug, Clone, Copy)]
pub struct AddOptions {
    pub on_duplicate: OnDuplicate,
    /// Also check embedding similarity (needs Ollama). URLs are always
    /// checked unless `on_duplicate` is `Save`.
    pub semantic: bool,
}

/// A capture that was prepared but not saved because it matched something.
#[derive(Debug, Clone)]
pub struct Pending {
    pub new: NewItem,
    pub embedding: Option<Vec<f32>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Added {
    Saved { item: Item },
    /// Not saved; the existing item was bumped.
    Bumped { duplicate: Duplicate },
    /// Not saved (`OnDuplicate::Report`). `pending` is the prepared item
    /// for similarity matches (URL matches stop before fetching).
    Duplicate {
        duplicate: Duplicate,
        #[serde(skip)]
        pending: Option<Pending>,
    },
}

/// Capture `input`: check for duplicates, fetch, insert. Doesn't enrich,
/// but stores the embedding computed for the similarity check.
pub async fn add(vault: &impl Vault, input: Input, opts: AddOptions) -> Result<Added> {
    let check = opts.on_duplicate != OnDuplicate::Save;
    if check {
        if let Some(url) = input.url() {
            if let Some(d) = vault.with(|db| dedupe::find_by_url(db, url))? {
                return resolve(vault, d, None, opts.on_duplicate);
            }
        }
    }
    let new = prepare(input).await?;
    let mut embedding = None;
    if check && opts.semantic {
        let settings = vault.with(Settings::effective)?;
        if let Some(text) = new.content.as_deref() {
            embedding = Enricher::new(&settings).embed(text).await;
        }
        if let Some(e) = &embedding {
            let found = vault.with(|db| dedupe::find_similar(db, e, settings.dedupe_threshold))?;
            if let Some(d) = found {
                return resolve(vault, d, Some(Pending { new, embedding }), opts.on_duplicate);
            }
        }
    }
    let item = save_pending(vault, Pending { new, embedding })?;
    Ok(Added::Saved { item })
}

/// Save a capture that [`add`] held back as a duplicate.
pub fn save_pending(vault: &impl Vault, pending: Pending) -> Result<Item> {
    vault.with(|db| {
        let id = db.insert(&pending.new)?;
        if let Some(e) = &pending.embedding {
            db.set_embedding(id, e)?;
        }
        db.get(id)
    })
}

fn resolve(
    vault: &impl Vault,
    mut duplicate: Duplicate,
    pending: Option<Pending>,
    on_duplicate: OnDuplicate,
) -> Result<Added> {
    if on_duplicate == OnDuplicate::Bump {
        let id = duplicate.item.id;
        let fresh = vault.with(|db| {
            db.bump(id)?;
            db.get(id)
        })?;
        duplicate.item.status = fresh.status;
        duplicate.item.due_at = fresh.due_at;
        return Ok(Added::Bumped { duplicate });
    }
    Ok(Added::Duplicate { duplicate, pending })
}

impl Duplicate {
    /// "same URL" / "93% similar", for messages.
    pub fn reason(&self) -> String {
        match self.kind {
            MatchKind::Url => "same URL".into(),
            MatchKind::Similar => format!("{:.0}% similar", self.similarity * 100.0),
        }
    }
}

/// Something to capture. `title`, when given, wins over the page title or
/// the text's first line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Url { url: String, title: Option<String> },
    Text { text: String, title: Option<String> },
    /// A page whose text was already extracted (e.g. by the browser
    /// extension, which can read pages behind a login). Empty `text`
    /// falls back to fetching `url`.
    Page {
        url: String,
        title: Option<String>,
        text: String,
    },
}

impl Input {
    /// A URL if it looks like one, otherwise text.
    pub fn parse(value: &str) -> Input {
        Self::parse_titled(value, None)
    }

    /// [`Input::parse`] with a user-supplied title (blank = none).
    /// The URL, for inputs that have one.
    pub fn url(&self) -> Option<&str> {
        match self {
            Input::Url { url, .. } | Input::Page { url, .. } => Some(url),
            Input::Text { .. } => None,
        }
    }

    pub fn parse_titled(value: &str, title: Option<String>) -> Input {
        let title = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let v = value.trim();
        if (v.starts_with("http://") || v.starts_with("https://")) && !v.contains(char::is_whitespace)
        {
            Input::Url {
                url: v.to_string(),
                title,
            }
        } else {
            Input::Text {
                text: value.to_string(),
                title,
            }
        }
    }
}

/// Turn input into a ready-to-insert item. Fetches the page for URLs.
pub async fn prepare(input: Input) -> Result<NewItem> {
    match input {
        Input::Page { url, title, text } if !text.trim().is_empty() => {
            let title = title
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| title_from_text(&text));
            Ok(NewItem {
                kind: "url".into(),
                title,
                url: Some(url),
                content: Some(tidy_page_text(&text)),
            })
        }
        Input::Page { url, title, .. } => Box::pin(prepare(Input::Url { url, title })).await,
        Input::Url { url, title } => {
            let cap = capture::fetch_url(&url).await?;
            Ok(NewItem {
                kind: "url".into(),
                title: title.unwrap_or(cap.title),
                url: Some(url),
                content: Some(cap.text),
            })
        }
        Input::Text { text, title } => {
            if text.trim().is_empty() {
                anyhow::bail!("nothing to save: text is empty");
            }
            let title = title.unwrap_or_else(|| title_from_text(&text));
            Ok(NewItem {
                kind: "text".into(),
                title,
                url: None,
                content: Some(text),
            })
        }
    }
}

/// Browser-extracted text: trim lines, collapse runs of blank lines, cap
/// at capture's size limit.
fn tidy_page_text(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines().map(str::trim_end) {
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line.trim_start());
    }
    out.chars().take(MAX_PAGE_CHARS).collect()
}

/// Longest page text kept from the browser (~a long book chapter).
const MAX_PAGE_CHARS: usize = 500_000;

/// First non-blank line, whitespace-collapsed, at most 80 chars.
pub fn title_from_text(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("untitled");
    line.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect()
}

/// Save enrichment if there is any. Returns whether the item was enriched.
pub fn store_enrichment(db: &Db, id: i64, enrichment: Option<&Enrichment>) -> Result<bool> {
    let Some(e) = enrichment else {
        return Ok(false);
    };
    db.set_enrichment(id, e.summary.as_deref(), &e.tags, e.embedding.as_deref())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_distinguishes_urls_from_text() {
        assert_eq!(
            Input::parse("  https://a.b/c "),
            Input::Url {
                url: "https://a.b/c".into(),
                title: None
            }
        );
        assert_eq!(
            Input::parse_titled("https://a.b/c", Some("  ".into())),
            Input::parse("https://a.b/c")
        );
        assert!(matches!(Input::parse("http is a protocol"), Input::Text { .. }));
        assert!(matches!(
            Input::parse("https://a.b see this"),
            Input::Text { .. }
        ));
    }

    #[test]
    fn title_from_text_skips_blank_lines_and_collapses() {
        assert_eq!(title_from_text("\n\n  hello    world \nmore"), "hello world");
        assert_eq!(title_from_text("   "), "untitled");
        assert_eq!(title_from_text(&"y".repeat(200)).len(), 80);
    }

    #[tokio::test]
    async fn prepare_text_uses_given_title_or_derives_one() {
        let n = prepare(Input::parse_titled("body", Some(" Mine ".into())))
            .await
            .unwrap();
        assert_eq!((n.kind.as_str(), n.title.as_str()), ("text", "Mine"));
        let n = prepare(Input::Text {
            text: "first line\nsecond".into(),
            title: None,
        })
        .await
        .unwrap();
        assert_eq!(n.title, "first line");
        assert!(prepare(Input::Text {
            text: "  ".into(),
            title: None
        })
        .await
        .is_err());
    }

    #[test]
    fn store_enrichment_none_is_a_noop() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .insert(&NewItem {
                kind: "text".into(),
                title: "t".into(),
                url: None,
                content: Some("c".into()),
            })
            .unwrap();
        assert!(!store_enrichment(&db, id, None).unwrap());
        assert!(db.get(id).unwrap().enriched_at.is_none());
        let e = Enrichment {
            tags: vec!["x".into()],
            ..Default::default()
        };
        assert!(store_enrichment(&db, id, Some(&e)).unwrap());
        assert_eq!(db.get(id).unwrap().tags, vec!["x"]);
    }

    #[tokio::test]
    async fn add_reports_or_bumps_url_duplicates_without_fetching() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .insert(&NewItem {
                kind: "url".into(),
                title: "Doc".into(),
                // .invalid never resolves: a fetch here would fail the test.
                url: Some("https://docs.invalid/page".into()),
                content: Some("c".into()),
            })
            .unwrap();
        db.archive(id).unwrap();
        let input = || Input::parse("https://www.docs.invalid/page/?utm_source=x");
        let opts = |on_duplicate| AddOptions { on_duplicate, semantic: true };

        match add(&db, input(), opts(OnDuplicate::Report)).await.unwrap() {
            Added::Duplicate { duplicate, pending } => {
                assert_eq!((duplicate.item.id, duplicate.reason().as_str()), (id, "same URL"));
                assert!(pending.is_none());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(db.get(id).unwrap().status, "archived");

        match add(&db, input(), opts(OnDuplicate::Bump)).await.unwrap() {
            Added::Bumped { duplicate } => assert_eq!(duplicate.item.status, "active"),
            other => panic!("{other:?}"),
        }
        assert_eq!(db.due_count().unwrap(), 1);
        // `Save` skips the check, so it tries (and here fails) to fetch.
        assert!(add(&db, input(), opts(OnDuplicate::Save)).await.is_err());
    }

    #[tokio::test]
    async fn add_saves_text_and_serializes_with_status() {
        let db = Db::open_in_memory().unwrap();
        let opts = AddOptions { on_duplicate: OnDuplicate::Report, semantic: false };
        let added = add(&db, Input::parse("a note"), opts).await.unwrap();
        let json = serde_json::to_value(&added).unwrap();
        assert_eq!(json["status"], "saved");
        assert_eq!(json["item"]["title"], "a note");
    }

    #[tokio::test]
    async fn page_input_uses_given_text_without_fetching() {
        let n = prepare(Input::Page {
            url: "https://wiki.invalid/doc".into(),
            title: Some("  ".into()),
            text: "  Heading  \n\n\n\n body line\nnext\n".into(),
        })
        .await
        .unwrap();
        assert_eq!(n.kind, "url");
        assert_eq!(n.title, "Heading");
        assert_eq!(n.content.as_deref(), Some("Heading\n\nbody line\nnext"));
        assert_eq!(n.url.as_deref(), Some("https://wiki.invalid/doc"));
        // No text: falls back to fetching (which fails for .invalid).
        let empty = Input::Page {
            url: "https://wiki.invalid/doc".into(),
            title: None,
            text: " ".into(),
        };
        assert!(prepare(empty).await.is_err());
    }
}
