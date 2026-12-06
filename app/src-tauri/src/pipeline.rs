//! Capture and enrichment for the app (the add box, the hotkey). Wraps
//! `roost_core::ingest` so the vault lock is never held across an await.

use crate::{tray, AppState};
use anyhow::{anyhow, Result};
use roost_core::enrich::Enricher;
use roost_core::ingest::{self, Input};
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

/// Save a URL or text now (fetching the page for URLs) and enrich it in the
/// background. Returns the saved, not-yet-enriched item.
pub async fn add(app: &AppHandle, value: &str, title: Option<String>) -> Result<Item> {
    let new = ingest::prepare(Input::parse_titled(value, title)).await?;
    let item = db(app, |db| db.get(db.insert(&new)?))?;
    spawn_enrich(app.clone(), item.id);
    vault_changed(app);
    Ok(item)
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
