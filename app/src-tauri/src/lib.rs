use roost_core::db::{Db, Item};
use roost_core::scheduler::{self, Outcome};
use std::sync::Mutex;
use tauri::{Manager, State};

pub struct AppState {
    db: Mutex<Db>,
}

impl AppState {
    /// Run `f` with the vault locked. A poisoned lock (an earlier command
    /// panicked mid-write) becomes an error instead of panicking every call.
    fn with_db<T>(&self, f: impl FnOnce(&Db) -> anyhow::Result<T>) -> Result<T, String> {
        let db = self.db.lock().map_err(|_| "vault lock poisoned; restart roost".to_string())?;
        f(&db).map_err(|e| format!("{e:#}"))
    }
}

#[tauri::command]
fn list_due(state: State<AppState>) -> Result<Vec<Item>, String> {
    state.with_db(|db| db.due_items())
}

#[tauri::command]
fn list_all(state: State<AppState>) -> Result<Vec<Item>, String> {
    state.with_db(|db| db.all_items())
}

#[tauri::command]
fn review_item(state: State<AppState>, id: i64, outcome: String) -> Result<(), String> {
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
    })
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let db = Db::open_default()?;
            app.manage(AppState { db: Mutex::new(db) });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![list_due, list_all, review_item])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
