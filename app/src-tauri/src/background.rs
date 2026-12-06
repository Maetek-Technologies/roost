//! A once-a-minute tick: items fall due with no write to the vault, so the
//! tray count and the daily notification have to be polled.

use crate::{tray, AppState};
use chrono::{Local, NaiveDateTime, NaiveTime};
use roost_core::Settings;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

const TICK: Duration = Duration::from_secs(60);
/// Internal state, stored next to the settings blob.
const LAST_NOTIFIED_KEY: &str = "last_notified_date";

pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || loop {
        tray::refresh(&app);
        if let Err(e) = maybe_notify(&app) {
            eprintln!("roost: notification check failed: {e}");
        }
        crate::outline_sync::maybe_auto_sync(&app);
        std::thread::sleep(TICK);
    });
}

/// Send the daily "N due" notification if it's time and hasn't gone out today.
fn maybe_notify(app: &AppHandle) -> Result<(), String> {
    let now = Local::now().naive_local();
    let due = app.state::<AppState>().with_db(|db| {
        let settings = Settings::effective(db)?;
        let last = db.get_setting(LAST_NOTIFIED_KEY)?;
        let due = db.due_count()?;
        let send = settings.notify_enabled
            && settings
                .notify_at()
                .is_some_and(|at| should_notify(now, at, last.as_deref(), due));
        if send {
            // Record first so a failing notifier can't spam every minute.
            db.set_setting(LAST_NOTIFIED_KEY, &now.date().to_string())?;
        }
        Ok(send.then_some(due))
    })?;
    if let Some(n) = due {
        app.notification()
            .builder()
            .title("roost")
            .body(match n {
                1 => "1 item is due for review.".to_string(),
                n => format!("{n} items are due for review."),
            })
            .show()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Once per day, at or after `at`, and only if something is due. If nothing
/// is due at `at`, the first tick after something falls due sends it.
fn should_notify(now: NaiveDateTime, at: NaiveTime, last: Option<&str>, due: usize) -> bool {
    due > 0 && now.time() >= at && last != Some(now.date().to_string().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }
    fn nine() -> NaiveTime {
        NaiveTime::from_hms_opt(9, 0, 0).unwrap()
    }

    #[test]
    fn waits_for_the_time_of_day() {
        assert!(!should_notify(dt("2026-12-06 08:59"), nine(), None, 3));
        assert!(should_notify(dt("2026-12-06 09:00"), nine(), None, 3));
    }

    #[test]
    fn once_per_day() {
        assert!(!should_notify(dt("2026-12-06 15:00"), nine(), Some("2026-12-06"), 3));
        assert!(should_notify(dt("2026-12-07 09:01"), nine(), Some("2026-12-06"), 3));
    }

    #[test]
    fn silent_when_nothing_due_then_catches_up() {
        assert!(!should_notify(dt("2026-12-06 09:00"), nine(), None, 0));
        assert!(should_notify(dt("2026-12-06 14:00"), nine(), None, 2));
    }
}
