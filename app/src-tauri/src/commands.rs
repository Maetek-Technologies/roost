//! Every command the frontend can invoke. Keep in sync with app/src/api.ts.

use crate::{hotkey, outline_sync, pipeline, server, tray, AppState};
use roost_core::dedupe::{self, Duplicate, Pair};
use roost_core::enrich::{Enricher, ModelReport};
use roost_core::ingest::{Added, Input, OnDuplicate};
use roost_core::outline::{self, SyncReport, Whoami};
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
    pipeline::add(&app, Input::parse_titled(&value, title), on_duplicate.unwrap_or_default())
        .await
        .map_err(|e| format!("{e:#}"))
}

/// An existing item with the same URL as `value` (if it's a URL). Instant —
/// no fetch — so the add box can warn while you type.
#[tauri::command]
pub fn check_url(state: State<AppState>, value: String) -> CmdResult<Option<Duplicate>> {
    match Input::parse(&value).url() {
        Some(url) => state.with_db(|db| dedupe::find_by_url(db, url)),
        None => Ok(None),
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
    let item = state.with_db(|db| {
        db.restore(id)?;
        db.get(id)
    })?;
    // Reference items (Outline imports) are only embedded; enrich on restore.
    if item.enriched_at.is_none() {
        pipeline::spawn_enrich(app.clone(), id);
    }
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
    enrich_items(app, state, vec![id])
}

// ---- bulk (the vault's multi-select)

/// Queue items for enrichment (one runs at a time); `item-enriched` fires
/// for each, with how many are still pending.
#[tauri::command]
pub fn enrich_items(app: AppHandle, state: State<AppState>, ids: Vec<i64>) -> CmdResult<()> {
    state.with_db(|db| ids.iter().try_for_each(|id| db.get(*id).map(drop)))?; // fail fast
    for id in ids {
        pipeline::spawn_enrich(app.clone(), id);
    }
    Ok(())
}

/// How many items are waiting to be enriched.
#[tauri::command]
pub fn enrich_pending() -> usize {
    pipeline::enrich_pending()
}

/// Make items active again; never-enriched ones (Outline imports) are
/// queued for enrichment.
#[tauri::command]
pub fn restore_items(app: AppHandle, state: State<AppState>, ids: Vec<i64>) -> CmdResult<()> {
    let unenriched = state.with_db(|db| {
        let mut todo = Vec::new();
        for id in &ids {
            db.restore(*id)?;
            if db.get(*id)?.enriched_at.is_none() {
                todo.push(*id);
            }
        }
        Ok(todo)
    })?;
    for id in unenriched {
        pipeline::spawn_enrich(app.clone(), id);
    }
    pipeline::vault_changed(&app);
    Ok(())
}

#[tauri::command]
pub fn archive_items(app: AppHandle, state: State<AppState>, ids: Vec<i64>) -> CmdResult<()> {
    state.with_db(|db| ids.iter().try_for_each(|id| db.archive(*id)))?;
    pipeline::vault_changed(&app);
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

// ---- browser extension

#[derive(Serialize)]
pub struct ExtensionInfo {
    port: u16,
    /// `None` while the local server is listening.
    server_error: Option<String>,
    token: String,
    /// Where the unpacked extension lives (for "Load unpacked").
    folder: String,
}

fn extension_info_for(app: &AppHandle, token: String) -> ExtensionInfo {
    // The extension ships in the repo next to the app (personal build).
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../extension");
    let folder = folder.canonicalize().unwrap_or(folder);
    ExtensionInfo {
        port: server::PORT,
        server_error: app.state::<server::ServerStatus>().error(),
        token,
        folder: folder.display().to_string(),
    }
}

#[tauri::command]
pub fn extension_info(app: AppHandle, state: State<AppState>) -> CmdResult<ExtensionInfo> {
    let token = state.with_db(settings::extension_token)?;
    Ok(extension_info_for(&app, token))
}

/// New pairing token; the extension must be paired again.
#[tauri::command]
pub fn regenerate_extension_token(
    app: AppHandle,
    state: State<AppState>,
) -> CmdResult<ExtensionInfo> {
    let token = state.with_db(settings::regenerate_extension_token)?;
    Ok(extension_info_for(&app, token))
}

/// Put text on the clipboard (the webview's clipboard API is unreliable).
#[tauri::command]
pub fn copy_text(app: AppHandle, text: String) -> CmdResult<()> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

// ---- Outline

#[derive(Serialize)]
pub struct OutlineStatus {
    has_key: bool,
    syncing: bool,
    last_sync: Option<SyncReport>,
}

#[tauri::command]
pub fn outline_status(app: AppHandle, state: State<AppState>) -> CmdResult<OutlineStatus> {
    Ok(OutlineStatus {
        has_key: outline::api_key().map_err(|e| format!("{e:#}"))?.is_some(),
        syncing: outline_sync::is_syncing(&app),
        last_sync: state.with_db(outline::last_sync)?,
    })
}

/// Check the key against `url` (the form's value, saved or not), then keep
/// it in the Keychain. Returns who it signs in as.
#[tauri::command]
pub async fn save_outline_key(url: String, key: String) -> CmdResult<Whoami> {
    let who = outline::Client::new(&url, &key)
        .map_err(|e| format!("{e:#}"))?
        .whoami()
        .await
        .map_err(|e| format!("{e:#}"))?;
    outline::set_api_key(&key).map_err(|e| format!("{e:#}"))?;
    Ok(who)
}

#[tauri::command]
pub fn forget_outline_key() -> CmdResult<()> {
    outline::forget_api_key().map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn sync_outline(app: AppHandle) -> CmdResult<SyncReport> {
    outline_sync::run(&app).await.map_err(|e| format!("{e:#}"))
}

// ---- export

/// Export everything to ~/Downloads (a .json file or a folder of .md files)
/// and show it in Finder. Returns the path.
#[tauri::command]
pub fn export_vault(app: AppHandle, state: State<AppState>, format: String) -> CmdResult<String> {
    use tauri_plugin_opener::OpenerExt;
    let downloads = app.path().download_dir().map_err(|e| e.to_string())?;
    let stamp = chrono::Local::now().format("%Y-%m-%d-%H%M%S");
    let path = match format.as_str() {
        "json" => {
            let path = downloads.join(format!("roost-export-{stamp}.json"));
            let json = state.with_db(roost_core::export::to_json)?;
            std::fs::write(&path, json).map_err(|e| e.to_string())?;
            path
        }
        "markdown" => {
            let path = downloads.join(format!("roost-export-{stamp}"));
            state.with_db(|db| roost_core::export::to_markdown(db, &path))?;
            path
        }
        other => return Err(format!("unknown export format: {other}")),
    };
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}
