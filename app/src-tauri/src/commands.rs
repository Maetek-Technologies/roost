//! Every command the frontend can invoke. Keep in sync with app/src/api.ts.

use crate::{hotkey, pipeline, tray, AppState};
use roost_core::dedupe::{self, Duplicate, Pair};
use roost_core::enrich::{Enricher, ModelReport};
use roost_core::ingest::{Added, Input, OnDuplicate};
use roost_core::scheduler::{self, Outcome};
use roost_core::settings::{self, Settings};
use roost_core::Item;
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_autostart::ManagerExt;

type CmdResult<T> = Result<T, String>;

// ---- items

#[tauri::command]
pub fn list_due(state: State<AppState>) -> CmdResult<Vec<Item>> {
    state.with_db(|db| db.due_items())
}

#[tauri::command]
pub fn list_all(state: State<AppState>) -> CmdResult<Vec<Item>> {
    state.with_db(|db| db.all_items())
}

#[tauri::command]
pub fn get_item(state: State<AppState>, id: i64) -> CmdResult<Item> {
    state.with_db(|db| db.get(id))
}

#[tauri::command]
pub fn review_item(
    app: AppHandle,
    state: State<AppState>,
    id: i64,
    outcome: String,
) -> CmdResult<()> {
    let outcome =
        Outcome::parse(&outcome).ok_or_else(|| format!("unknown outcome: {outcome}"))?;
    state.with_db(|db| {
        if outcome == Outcome::Dead {
            return db.archive(id);
        }
        let item = db.get(id)?;
        let sched =
            scheduler::next_state(item.ease, item.interval_days, item.repetitions, outcome);
        db.apply_schedule(id, &sched)
    })?;
    tray::refresh(&app);
    Ok(())
}

/// Capture a URL or text. `on_duplicate` defaults to `report`, which saves
/// nothing and returns the match so the UI can ask.
#[tauri::command]
pub async fn add_item(
    app: AppHandle,
    value: String,
    title: Option<String>,
    on_duplicate: Option<OnDuplicate>,
) -> CmdResult<Added> {
    pipeline::add(&app, &value, title, on_duplicate.unwrap_or_default())
        .await
        .map_err(|e| format!("{e:#}"))
}

/// An existing item with the same URL as `value` (if it's a URL). Instant —
/// no fetch — so the add box can warn while you type.
#[tauri::command]
pub fn check_url(state: State<AppState>, value: String) -> CmdResult<Option<Duplicate>> {
    match Input::parse(&value) {
        Input::Url { url, .. } => state.with_db(|db| dedupe::find_by_url(db, &url)),
        Input::Text { .. } => Ok(None),
    }
}

/// Bring an item back: active and due now.
#[tauri::command]
pub fn bump_item(app: AppHandle, id: i64) -> CmdResult<Item> {
    pipeline::bump(&app, id).map_err(|e| format!("{e:#}"))
}

/// Likely duplicates in the vault, embedding anything not yet embedded first.
#[tauri::command]
pub async fn find_duplicates(app: AppHandle) -> CmdResult<Vec<Pair>> {
    pipeline::backfill_embeddings(&app)
        .await
        .map_err(|e| format!("{e:#}"))?;
    let state = app.state::<AppState>();
    state.with_db(|db| dedupe::pairs(db, Settings::effective(db)?.dedupe_threshold))
}

#[tauri::command]
pub fn dismiss_duplicate(state: State<AppState>, a: i64, b: i64) -> CmdResult<()> {
    state.with_db(|db| db.dismiss_duplicate(a, b))
}

#[tauri::command]
pub fn update_item(
    state: State<AppState>,
    id: i64,
    title: String,
    tags: Vec<String>,
) -> CmdResult<Item> {
    state.with_db(|db| {
        db.update_item(id, &title, &tags)?;
        db.get(id)
    })
}

#[tauri::command]
pub fn archive_item(app: AppHandle, state: State<AppState>, id: i64) -> CmdResult<()> {
    state.with_db(|db| db.archive(id))?;
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub fn restore_item(app: AppHandle, state: State<AppState>, id: i64) -> CmdResult<()> {
    state.with_db(|db| db.restore(id))?;
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub fn delete_item(app: AppHandle, state: State<AppState>, id: i64) -> CmdResult<()> {
    state.with_db(|db| db.delete(id))?;
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub fn enrich_item(app: AppHandle, state: State<AppState>, id: i64) -> CmdResult<()> {
    state.with_db(|db| db.get(id).map(drop))?; // fail fast on a bad id
    pipeline::spawn_enrich(app, id);
    Ok(())
}

// ---- settings

#[derive(Serialize)]
pub struct EnvOverride {
    field: &'static str,
    var: &'static str,
}

#[derive(Serialize)]
pub struct SettingsReport {
    stored: Settings,
    effective: Settings,
    env_overrides: Vec<EnvOverride>,
    login_item: bool,
}

fn report(app: &AppHandle, state: &AppState) -> CmdResult<SettingsReport> {
    let (stored, effective) =
        state.with_db(|db| Ok((Settings::stored(db)?, Settings::effective(db)?)))?;
    let env_overrides = settings::ENV_OVERRIDES
        .iter()
        .filter(|(var, _)| std::env::var(var).is_ok_and(|v| !v.trim().is_empty()))
        .map(|(var, field)| EnvOverride { field, var })
        .collect();
    Ok(SettingsReport {
        stored,
        effective,
        env_overrides,
        login_item: app.autolaunch().is_enabled().unwrap_or(false),
    })
}

#[tauri::command]
pub fn get_settings(app: AppHandle, state: State<AppState>) -> CmdResult<SettingsReport> {
    report(&app, &state)
}

/// Validate, apply side effects (hotkey), then save. A hotkey that can't be
/// registered is rejected and the previous one restored.
#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<AppState>,
    settings: Settings,
) -> CmdResult<SettingsReport> {
    settings.validate().map_err(|e| e.to_string())?;
    let previous = state.with_db(Settings::stored)?;
    if settings.hotkey != previous.hotkey {
        if let Err(e) = hotkey::apply(&app, &settings.hotkey) {
            let _ = hotkey::apply(&app, &previous.hotkey);
            return Err(e);
        }
    }
    state.with_db(|db| settings.save(db))?;
    report(&app, &state)
}

#[tauri::command]
pub fn set_login_item(app: AppHandle, enabled: bool) -> CmdResult<()> {
    let manager = app.autolaunch();
    let result = if enabled { manager.enable() } else { manager.disable() };
    result.map_err(|e| e.to_string())?;
    tray::sync_login_item(&app);
    Ok(())
}

/// Installed models and which ones roost would use, given the effective
/// settings with any of `host`/`chat_model`/`embed_model` swapped in (so the
/// settings form can preview unsaved choices). `None` if unreachable.
#[tauri::command]
pub async fn model_report(
    state: State<'_, AppState>,
    host: Option<String>,
    chat_model: Option<String>,
    embed_model: Option<String>,
) -> CmdResult<Option<ModelReport>> {
    let mut settings = state.with_db(Settings::effective)?;
    let given = |v: Option<String>| v.filter(|v| !v.trim().is_empty());
    if let Some(h) = given(host) {
        settings.ollama_host = h;
    }
    if let Some(m) = given(chat_model) {
        settings.chat_model = m;
    }
    if let Some(m) = given(embed_model) {
        settings.embed_model = m;
    }
    Ok(Enricher::new(&settings).model_report().await)
}
