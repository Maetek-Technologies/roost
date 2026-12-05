use roost_core::db::{Db, Item};
use roost_core::scheduler::{self, Outcome};
use std::sync::Mutex;
use tauri::{Manager, State};

pub struct AppState {
    db: Mutex<Db>,
}

#[tauri::command]
fn list_due(state: State<AppState>) -> Result<Vec<Item>, String> {
    state
        .db
        .lock()
        .expect("db lock")
        .due_items()
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_all(state: State<AppState>) -> Result<Vec<Item>, String> {
    state
        .db
        .lock()
        .expect("db lock")
        .all_items()
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn review_item(state: State<AppState>, id: i64, outcome: String) -> Result<(), String> {
    let outcome =
        Outcome::parse(&outcome).ok_or_else(|| format!("unknown outcome: {outcome}"))?;
    let db = state.db.lock().expect("db lock");
    if outcome == Outcome::Dead {
        return db.archive(id).map_err(|e| e.to_string());
    }
    let item = db.get(id).map_err(|e| e.to_string())?;
    let sched = scheduler::next_state(item.ease, item.interval_days, item.repetitions, outcome);
    db.apply_schedule(id, &sched).map_err(|e| e.to_string())
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let db = Db::open_default().map_err(|e| e.to_string())?;
            app.manage(AppState {
                db: Mutex::new(db),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![list_due, list_all, review_item])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}