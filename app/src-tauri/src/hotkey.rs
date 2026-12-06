//! The global capture hotkey: press it anywhere and the clipboard is saved.

use crate::pipeline;
use roost_core::dedupe::MatchKind;
use roost_core::ingest::{Added, OnDuplicate};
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

/// There's no one to ask from a hotkey, so: a URL you already have is
/// bumped back into review; merely similar content is saved anyway (losing
/// the clipboard would be worse than a duplicate), with a heads-up.
async fn capture(app: &AppHandle, text: &str) -> anyhow::Result<String> {
    Ok(match pipeline::add(app, text, None, OnDuplicate::Report).await? {
        Added::Saved { item } => format!("Saved: {}", item.title),
        Added::Bumped { duplicate } => format!("Already saved: {}", duplicate.item.title),
        Added::Duplicate { duplicate, pending } => match (duplicate.kind, pending) {
            (MatchKind::Similar, Some(p)) => {
                let item = pipeline::save_pending(app, p)?;
                format!(
                    "Saved: {} ({} to “{}”)",
                    item.title,
                    duplicate.reason(),
                    duplicate.item.title
                )
            }
            _ => {
                pipeline::bump(app, duplicate.item.id)?;
                format!(
                    "Already saved: {} — it's back in today's review.",
                    duplicate.item.title
                )
            }
        },
    })
}
