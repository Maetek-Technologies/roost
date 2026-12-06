mod background;
mod commands;
mod hotkey;
mod outline_sync;
mod pipeline;
mod server;
mod tray;

use roost_core::{Db, Settings};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};

/// Passed by the login item so roost starts quietly in the menu bar.
const HIDDEN_FLAG: &str = "--hidden";

pub struct AppState {
    db: Mutex<Db>,
    /// When the review window last lost focus (see [`toggle_main`]).
    blurred_at: Mutex<Option<Instant>>,
}

impl AppState {
    /// Run `f` with the vault locked. A poisoned lock (an earlier command
    /// panicked mid-write) becomes an error instead of panicking every call.
    pub(crate) fn with_db<T>(
        &self,
        f: impl FnOnce(&Db) -> anyhow::Result<T>,
    ) -> Result<T, String> {
        let db = self
            .db
            .lock()
            .map_err(|_| "vault lock poisoned; restart roost".to_string())?;
        f(&db).map_err(|e| format!("{e:#}"))
    }
}

/// Bring the review window to the front.
pub(crate) fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        activate_app();
        let _ = w.set_focus();
    }
}

/// A menu-bar (accessory) app isn't activated by showing a window, so the
/// window would open behind whatever app is in front. Must run on the main
/// thread (tray/menu handlers and setup do); elsewhere it's a no-op.
#[cfg(target_os = "macos")]
fn activate_app() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    if let Some(mtm) = MainThreadMarker::new() {
        #[allow(deprecated)] // `activate()` ignores focus-stealing for accessory apps
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }
}

#[cfg(not(target_os = "macos"))]
fn activate_app() {}

/// Clicking the tray icon steals focus from the window *before* the click
/// handler runs, so "lost focus just now" still counts as "was in front".
const BLUR_GRACE: Duration = Duration::from_millis(500);

/// Tray click: show the window, or hide it if it's already in front.
pub(crate) fn toggle_main(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    let just_blurred = app
        .state::<AppState>()
        .blurred_at
        .lock()
        .ok()
        .and_then(|t| *t)
        .is_some_and(|t| t.elapsed() < BLUR_GRACE);
    let in_front =
        w.is_visible().unwrap_or(false) && (w.is_focused().unwrap_or(false) || just_blurred);
    if in_front {
        let _ = w.hide();
    } else {
        show_main(app);
    }
}

pub fn run() {
    let start_hidden = std::env::args().any(|a| a == HIDDEN_FLAG);
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(hotkey::plugin())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args([HIDDEN_FLAG])
                .build(),
        )
        .setup(move |app| {
            // Menu-bar app: no Dock icon, no Cmd-Tab entry.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            app.manage(outline_sync::Syncing::default());
            app.manage(AppState {
                db: Mutex::new(Db::open_default()?),
                blurred_at: Mutex::new(None),
            });
            tray::create(app.handle())?;
            background::spawn(app.handle().clone());
            server::spawn(app.handle().clone());
            // Catch up on embeddings (e.g. after installing an embedding
            // model) so duplicate checks cover the whole vault.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                match pipeline::backfill_embeddings(&handle).await {
                    Ok(0) => {}
                    Ok(n) => eprintln!("roost: embedded {n} item(s) for dedupe"),
                    Err(e) => eprintln!("roost: embedding backfill failed: {e:#}"),
                }
            });

            // A bad or taken hotkey shouldn't stop roost from starting; the
            // settings screen reports it when you try to change it.
            let hotkey = app
                .state::<AppState>()
                .with_db(|db| Ok(Settings::effective(db)?.hotkey))?;
            if let Err(e) = hotkey::apply(app.handle(), &hotkey) {
                eprintln!("roost: {e}");
            }
            if !start_hidden {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // Closing the window just tucks roost back into the menu bar.
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            WindowEvent::Focused(focused) => {
                if let Ok(mut t) = window.state::<AppState>().blurred_at.lock() {
                    *t = (!focused).then(Instant::now);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_due,
            commands::list_all,
            commands::get_item,
            commands::review_item,
            commands::add_item,
            commands::bump_item,
            commands::check_url,
            commands::extension_info,
            commands::regenerate_extension_token,
            commands::copy_text,
            commands::outline_status,
            commands::save_outline_key,
            commands::forget_outline_key,
            commands::sync_outline,
            commands::export_vault,
            commands::find_duplicates,
            commands::dismiss_duplicate,
            commands::update_item,
            commands::archive_item,
            commands::restore_item,
            commands::delete_item,
            commands::enrich_item,
            commands::enrich_items,
            commands::enrich_pending,
            commands::restore_items,
            commands::archive_items,
            commands::get_settings,
            commands::save_settings,
            commands::set_login_item,
            commands::model_report,
        ])
        .build(tauri::generate_context!())
        .expect("error while building roost")
        .run(|_app, event| {
            // Stay alive with no windows open; only an explicit quit
            // (tray menu, which passes an exit code) ends the app.
            if let RunEvent::ExitRequested { api, code, .. } = event {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}
