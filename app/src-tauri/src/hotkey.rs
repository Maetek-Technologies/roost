//! The global capture hotkey: press it anywhere and the clipboard is saved.

use crate::pipeline::{self, Unattended};
use roost_core::ingest::Input;
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_notification::NotificationExt;

/// The plugin, with one handler for whatever shortcut is registered (there
/// is only ever the capture hotkey).
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                eprintln!("roost: capture hotkey pressed");
                capture_clipboard(app.clone());
            }
        })
        .build()
}

/// Replace the registered hotkey. Empty disables it. On a bad or taken
/// shortcut, returns an error and leaves nothing registered.
pub fn apply(app: &AppHandle, hotkey: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    gs.unregister_all().map_err(|e| e.to_string())?;
    let hotkey = hotkey.trim();
    if hotkey.is_empty() {
        return Ok(());
    }
    let shortcut: Shortcut = hotkey
        .parse()
        .map_err(|e| format!("invalid hotkey '{hotkey}': {e}"))?;
    gs.register(shortcut)
        .map_err(|e| format!("couldn't register hotkey '{hotkey}' (in use by another app?): {e}"))?;
    eprintln!("roost: capture hotkey registered: {hotkey}");
    Ok(())
}

fn capture_clipboard(app: AppHandle) {
    // Off the main thread: clipboard reads can deadlock there.
    tauri::async_runtime::spawn(async move {
        let text = app.clipboard().read_text().unwrap_or_default();
        let message = if text.trim().is_empty() {
            "Clipboard is empty — nothing saved.".to_string()
        } else {
            match capture(&app, &text).await {
                Ok(m) => m,
                Err(e) => format!("Couldn't save: {e:#}"),
            }
        };
        let _ = app
            .notification()
            .builder()
            .title("roost")
            .body(message)
            .show();
    });
}

/// No one to ask from a hotkey: see [`pipeline::add_unattended`].
async fn capture(app: &AppHandle, text: &str) -> anyhow::Result<String> {
    Ok(match pipeline::add_unattended(app, Input::parse(text)).await? {
        Unattended::Saved(item) => format!("Saved: {}", item.title),
        Unattended::SavedAnyway { item, like } => format!(
            "Saved: {} ({} to “{}”)",
            item.title,
            like.reason(),
            like.item.title
        ),
        Unattended::Bumped(d) => {
            format!("Already saved: {} — it's back in today's review.", d.item.title)
        }
    })
}
