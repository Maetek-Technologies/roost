//! Capture and enrichment for the app (the add box, the hotkey). Wraps
//! `roost_core::ingest` so the vault lock is never held across an await.

use crate::{tray, AppState};
use anyhow::{anyhow, Result};
use roost_core::dedupe::{self, Duplicate, MatchKind};
use roost_core::enrich::Enricher;
use roost_core::ingest::{self, AddOptions, Added, Input, OnDuplicate, Pending, Vault};
use roost_core::{Item, Settings};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use tokio::sync::Semaphore;
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_ENRICHED: &str = "item-enriched";
pub const EVENT_VAULT_CHANGED: &str = "vault-changed";

#[derive(Clone, Serialize)]
struct Enriched {
    id: i64,
    ok: bool,
    /// Items still queued after this one.
    pending: usize,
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
pub async fn add(app: &AppHandle, input: Input, on_duplicate: OnDuplicate) -> Result<Added> {
    let opts = AddOptions {
        on_duplicate,
        semantic: true,
    };
    let added = ingest::add(&AppVault(app), input, opts).await?;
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

/// The result of a capture with no one to ask (hotkey, context menu).
pub enum Unattended {
    Saved(Item),
    /// Similar to `like`, but saved anyway: losing the capture would be
    /// worse than a duplicate.
    SavedAnyway { item: Item, like: Box<Duplicate> },
    /// A URL already saved; that item was brought back into review.
    Bumped(Duplicate),
}

/// Capture without asking: known URLs are bumped, similar content is saved.
pub async fn add_unattended(app: &AppHandle, input: Input) -> Result<Unattended> {
    Ok(match add(app, input, OnDuplicate::Report).await? {
        Added::Saved { item } => Unattended::Saved(item),
        Added::Bumped { duplicate } => Unattended::Bumped(duplicate),
        Added::Duplicate { duplicate, pending } => match (duplicate.kind, pending) {
            (MatchKind::Similar, Some(p)) => Unattended::SavedAnyway {
                item: save_pending(app, p)?,
                like: Box::new(duplicate),
            },
            _ => {
                bump(app, duplicate.item.id)?;
                Unattended::Bumped(duplicate)
            }
        },
    })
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
    if item.enriched_at.is_none() {
        spawn_enrich(app.clone(), id);
    }
    vault_changed(app);
    Ok(item)
}

/// Embed items that are missing an embedding (e.g. enriched before an
/// embedding model was installed). Quietly does nothing if Ollama can't.
pub async fn backfill_embeddings(app: &AppHandle) -> Result<usize> {
    let settings = db(app, Settings::effective)?;
    dedupe::backfill_embeddings(&AppVault(app), &Enricher::new(&settings), |_, _| {}).await
}

/// Items waiting for or undergoing enrichment. Ollama runs one at a time
/// (a big local model can't usefully do more), so bulk enrich queues up.
static QUEUED: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(Default::default);
static ONE_AT_A_TIME: Semaphore = Semaphore::const_new(1);

/// How many items are queued for enrichment.
pub fn enrich_pending() -> usize {
    QUEUED.lock().map(|q| q.len()).unwrap_or(0)
}

/// Enrich an item off the UI path; emits `item-enriched` when done. An item
/// already queued isn't queued twice.
pub fn spawn_enrich(app: AppHandle, id: i64) {
    if !QUEUED.lock().map(|mut q| q.insert(id)).unwrap_or(false) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let ok = {
            let _turn = ONE_AT_A_TIME.acquire().await;
            match enrich(&app, id).await {
                Ok(ok) => ok,
                Err(e) => {
                    eprintln!("roost: enriching #{id} failed: {e:#}");
                    false
                }
            }
        };
        if let Ok(mut q) = QUEUED.lock() {
            q.remove(&id);
        }
        let pending = enrich_pending();
        let _ = app.emit(EVENT_ENRICHED, Enriched { id, ok, pending });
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
