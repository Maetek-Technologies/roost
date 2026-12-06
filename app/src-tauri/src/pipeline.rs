//! Capture and enrichment for the app (the add box, the hotkey). Wraps
//! `roost_core::ingest` so the vault lock is never held across an await.

use crate::{tray, AppState};
use anyhow::{anyhow, Result};
use roost_core::dedupe;
use roost_core::enrich::Enricher;
use roost_core::ingest::{self, AddOptions, Added, Input, OnDuplicate, Pending, Vault};
use roost_core::{Item, Settings};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_ENRICHED: &str = "item-enriched";
pub const EVENT_VAULT_CHANGED: &str = "vault-changed";

#[derive(Clone, Serialize)]
struct Enriched {
    id: i64,
    ok: bool,
}

/// `with_db`, but with anyhow errors for use inside async pipelines.
fn db<T>(app: &AppHandle, f: impl FnOnce(&roost_core::Db) -> Result<T>) -> Result<T> {
    app.state::<AppState>().with_db(f).map_err(|e| anyhow!(e))
}

/// The app's vault: one short mutex lock per access.
pub struct AppVault<'a>(pub &'a AppHandle);

impl Vault for AppVault<'_> {
    fn with<T>(&self, f: impl FnOnce(&roost_core::Db) -> Result<T>) -> Result<T> {
        db(self.0, f)
    }
}

/// Capture a URL or text (fetching the page for URLs), checking for
/// duplicates first. A saved item is enriched in the background.
pub async fn add(
    app: &AppHandle,
    value: &str,
    title: Option<String>,
    on_duplicate: OnDuplicate,
) -> Result<Added> {
    let opts = AddOptions {
        on_duplicate,
        semantic: true,
    };
    let added = ingest::add(&AppVault(app), Input::parse_titled(value, title), opts).await?;
    match &added {
        Added::Saved { item } => eprintln!("roost: saved #{}", item.id),
        Added::Bumped { duplicate: d } | Added::Duplicate { duplicate: d, .. } => {
            eprintln!("roost: {on_duplicate:?}: duplicate of #{} ({})", d.item.id, d.reason())
        }
    }
    match &added {
        Added::Saved { item } => {
            spawn_enrich(app.clone(), item.id);
            vault_changed(app);
        }
        Added::Bumped { .. } => vault_changed(app),
        Added::Duplicate { .. } => {}
    }
    Ok(added)
}

/// Save a capture that `add` held back as a duplicate, and enrich it.
pub fn save_pending(app: &AppHandle, pending: Pending) -> Result<Item> {
    let item = ingest::save_pending(&AppVault(app), pending)?;
    spawn_enrich(app.clone(), item.id);
    vault_changed(app);
    Ok(item)
}

/// Bring an item back: active and due now.
pub fn bump(app: &AppHandle, id: i64) -> Result<Item> {
    let item = db(app, |db| {
        db.bump(id)?;
        db.get(id)
    })?;
    vault_changed(app);
    Ok(item)
}

/// Embed items that are missing an embedding (e.g. enriched before an
/// embedding model was installed). Quietly does nothing if Ollama can't.
pub async fn backfill_embeddings(app: &AppHandle) -> Result<usize> {
    let settings = db(app, Settings::effective)?;
    dedupe::backfill_embeddings(&AppVault(app), &Enricher::new(&settings), |_, _| {}).await
}

/// Enrich an item off the UI path; emits `item-enriched` when done.
pub fn spawn_enrich(app: AppHandle, id: i64) {
    tauri::async_runtime::spawn(async move {
        let ok = match enrich(&app, id).await {
            Ok(ok) => ok,
            Err(e) => {
                eprintln!("roost: enriching #{id} failed: {e:#}");
                false
            }
        };
        let _ = app.emit(EVENT_ENRICHED, Enriched { id, ok });
    });
}

/// Returns whether anything was stored (false = Ollama unreachable).
async fn enrich(app: &AppHandle, id: i64) -> Result<bool> {
    let (text, settings) = db(app, |db| Ok((db.get(id)?.content, Settings::effective(db)?)))?;
    let Some(text) = text else {
        return Ok(false);
    };
    let enrichment = Enricher::new(&settings).enrich(&text).await;
    db(app, |db| ingest::store_enrichment(db, id, enrichment.as_ref()))
}

/// Tell the UI and the tray that the vault changed underneath them.
pub fn vault_changed(app: &AppHandle) {
    tray::refresh(app);
    let _ = app.emit(EVENT_VAULT_CHANGED, ());
}
