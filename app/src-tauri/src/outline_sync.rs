//! Outline sync for the app: on demand and hourly in the background.

use crate::pipeline::{self, AppVault};
use crate::AppState;
use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Duration, Utc};
use roost_core::outline::{self, SyncReport};
use roost_core::Settings;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_SYNCED: &str = "outline-synced";
const AUTO_EVERY: i64 = 60; // minutes

/// Set while a sync runs, so the button and the timer can't overlap.
#[derive(Default)]
pub struct Syncing(pub AtomicBool);

pub fn is_syncing(app: &AppHandle) -> bool {
    app.state::<Syncing>().0.load(Ordering::SeqCst)
}

/// Sync now. Errors if Outline isn't set up or a sync is already running;
/// a sync that stops partway returns a report with `error` set.
pub async fn run(app: &AppHandle) -> Result<SyncReport> {
    let syncing = &app.state::<Syncing>().0;
    if syncing.swap(true, Ordering::SeqCst) {
        bail!("a sync is already running");
    }
    let result = run_inner(app).await;
    syncing.store(false, Ordering::SeqCst);
    let _ = app.emit(EVENT_SYNCED, ());
    result
}

async fn run_inner(app: &AppHandle) -> Result<SyncReport> {
    let settings = app
        .state::<AppState>()
        .with_db(Settings::effective)
        .map_err(|e| anyhow!(e))?;
    if settings.outline_url.trim().is_empty() {
        bail!("set your Outline URL first");
    }
    let key = outline::api_key()?.ok_or_else(|| anyhow!("save an Outline API key first"))?;
    let client = outline::Client::new(&settings.outline_url, &key)?;
    let report = outline::sync(&AppVault(app), &client, |_| {}).await?;
    if report.added + report.updated + report.linked > 0 {
        pipeline::vault_changed(app);
    }
    // Embeddings first (cheap; dedupe needs them), then re-enrich edits.
    if let Err(e) = pipeline::backfill_embeddings(app).await {
        eprintln!("roost: embedding after Outline sync failed: {e:#}");
    }
    for id in &report.reenrich {
        pipeline::spawn_enrich(app.clone(), *id);
    }
    eprintln!(
        "roost: outline sync: {} added, {} updated, {} linked, {} unchanged{}",
        report.added,
        report.updated,
        report.linked,
        report.unchanged,
        report.error.as_deref().map(|e| format!(", error: {e}")).unwrap_or_default()
    );
    Ok(report)
}

/// Called every background tick: syncs if auto-sync is on, Outline is set
/// up, and the last sync is over an hour old.
pub fn maybe_auto_sync(app: &AppHandle) {
    if is_syncing(app) {
        return;
    }
    let due = app.state::<AppState>().with_db(|db| {
        let s = Settings::effective(db)?;
        if !s.outline_auto_sync || s.outline_url.trim().is_empty() {
            return Ok(false);
        }
        let last = outline::last_sync(db)?
            .and_then(|r| DateTime::parse_from_rfc3339(&r.at).ok())
            .map(|d| d.with_timezone(&Utc));
        Ok(last.is_none_or(|t| Utc::now() - t >= Duration::minutes(AUTO_EVERY)))
    });
    // The Keychain check is last: it's the only one that can prompt.
    if !matches!(due, Ok(true)) || !matches!(outline::api_key(), Ok(Some(_))) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = run(&app).await {
            eprintln!("roost: outline auto-sync: {e:#}");
        }
    });
}
