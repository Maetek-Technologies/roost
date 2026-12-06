//! The menu-bar icon: due count next to it, click to toggle the review
//! window, menu for login-item and quit.

use crate::{show_main, toggle_main, AppState};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;

const TRAY_ID: &str = "roost";

/// The tray's "Launch at login" check item, kept so the settings screen can
/// update it too.
struct LoginMenuItem(CheckMenuItem<tauri::Wry>);

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open roost", true, None::<&str>)?;
    let login = CheckMenuItem::with_id(
        app,
        "login",
        "Launch at login",
        true,
        app.autolaunch().is_enabled().unwrap_or(false),
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit roost", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &PredefinedMenuItem::separator(app)?,
            &login,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    app.manage(LoginMenuItem(login.clone()));
    let login_item = login.clone();
    TrayIconBuilder::with_id(TRAY_ID)
        // Template image: macOS recolors it for light/dark menu bars.
        .icon_templated(tauri::include_image!("icons/tray.png"))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "login" => set_login_item(app, &login_item),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main(tray.app_handle());
            }
        })
        .build(app)?;

    refresh(app);
    Ok(())
}

/// The check item has already flipped itself; make the OS match it, and
/// flip it back if that fails.
fn set_login_item(app: &AppHandle, item: &CheckMenuItem<tauri::Wry>) {
    let want = item.is_checked().unwrap_or(false);
    let manager = app.autolaunch();
    let result = if want { manager.enable() } else { manager.disable() };
    if let Err(e) = result {
        eprintln!("roost: couldn't change login item: {e}");
        let _ = item.set_checked(!want);
    }
}

/// Make the tray's check item match the OS login-item state.
pub fn sync_login_item(app: &AppHandle) {
    if let Some(item) = app.try_state::<LoginMenuItem>() {
        let _ = item
            .0
            .set_checked(app.autolaunch().is_enabled().unwrap_or(false));
    }
}

/// Re-read the due count and update the icon's title and tooltip.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let due = app
        .state::<AppState>()
        .with_db(|db| db.due_count())
        .unwrap_or(0);
    let _ = tray.set_title(title_for(due));
    let _ = tray.set_tooltip(Some(match due {
        0 => "roost — nothing due".to_string(),
        n => format!("roost — {n} due"),
    }));
}

/// Show the count only when there's something to do.
fn title_for(due: usize) -> Option<String> {
    (due > 0).then(|| due.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_hidden_when_nothing_due() {
        assert_eq!(title_for(0), None);
        assert_eq!(title_for(7).as_deref(), Some("7"));
    }
}
