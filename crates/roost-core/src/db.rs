use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One captured thing living in the vault.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub url: Option<String>,
    /// Full text from [`Db::get`]; list queries truncate this to a preview
    /// (see [`PREVIEW_CHARS`]) to keep payloads small.
    pub content: Option<String>,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub status: String,
    pub created_at: String,
    pub due_at: String,
    /// When AI enrichment last succeeded. `None` = never enriched.
    pub enriched_at: Option<String>,
    pub interval_days: f64,
    pub ease: f64,
    pub repetitions: i64,
    /// Where an imported item came from, e.g. `outline:<doc id>`.
    pub source_id: Option<String>,
}

/// List queries return at most this many characters of `content`.
pub const PREVIEW_CHARS: usize = 500;

/// What you hand to [`Db::insert`].
#[derive(Debug, Clone)]
pub struct NewItem {
    pub kind: String,
    pub title: String,
    pub url: Option<String>,
    pub content: Option<String>,
}

pub struct Db {
    conn: Connection,
}

/// Each entry upgrades the schema by one version. Never edit a shipped entry;
/// append a new one. `PRAGMA user_version` records how many have run.
const MIGRATIONS: &[&str] = &[
    // v1: the original schema (IF NOT EXISTS so pre-versioning vaults adopt it).
    "CREATE TABLE IF NOT EXISTS items (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        kind TEXT NOT NULL,
        title TEXT NOT NULL,
        url TEXT,
        content TEXT,
        summary TEXT,
        tags TEXT NOT NULL DEFAULT '[]',
        embedding TEXT,
        status TEXT NOT NULL DEFAULT 'active',
        created_at TEXT NOT NULL,
        due_at TEXT NOT NULL,
        interval_days REAL NOT NULL DEFAULT 0.0,
        ease REAL NOT NULL DEFAULT 2.5,
        repetitions INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_items_due
        ON items(due_at) WHERE status = 'active';",
    // v2: shared settings + enrichment timestamp.
    "CREATE TABLE settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    ALTER TABLE items ADD COLUMN enriched_at TEXT;
    UPDATE items SET enriched_at = created_at WHERE summary IS NOT NULL;",
    // v3: pairs the user said aren't duplicates (a < b).
    "CREATE TABLE not_duplicates (
        a INTEGER NOT NULL,
        b INTEGER NOT NULL,
        PRIMARY KEY (a, b)
    );",
    // v4: items imported from elsewhere (Outline) remember where from.
    "ALTER TABLE items ADD COLUMN source_id TEXT;
    ALTER TABLE items ADD COLUMN source_updated_at TEXT;
    CREATE UNIQUE INDEX idx_items_source ON items(source_id) WHERE source_id IS NOT NULL;",
];

const ITEM_COLUMNS: &str = "id, kind, title, url, content, summary, tags, status,
    created_at, due_at, enriched_at, interval_days, ease, repetitions, source_id";

fn list_columns() -> String {
    ITEM_COLUMNS.replace(
        "content,",
        &format!("substr(content, 1, {PREVIEW_CHARS}) AS content,"),
    )
}

impl Db {
    /// Where the vault lives: `$ROOST_DB`, or `~/.roost/roost.db`.
    pub fn default_path() -> PathBuf {
        if let Ok(path) = std::env::var("ROOST_DB") {
            return PathBuf::from(path);
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".roost").join("roost.db")
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating vault dir {}", parent.display()))?;
        }
        let conn =
            Connection::open(path).with_context(|| format!("opening vault {}", path.display()))?;
        Self::init(conn)
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&Self::default_path())
    }

    /// A throwaway in-memory vault, for tests.
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        // The CLI and the app both write: WAL lets readers and a writer
        // coexist, and busy_timeout waits out the other writer's lock.
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mut db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&mut self) -> Result<()> {
        let version: usize = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > MIGRATIONS.len() {
            anyhow::bail!(
                "vault schema v{version} is newer than this roost (v{}) — upgrade roost",
                MIGRATIONS.len()
            );
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)
                .with_context(|| format!("migrating vault to v{}", i + 1))?;
            tx.pragma_update(None, "user_version", i + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    pub fn schema_version(&self) -> Result<usize> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    pub fn insert(&self, item: &NewItem) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO items (kind, title, url, content, tags, status, created_at, due_at)
             VALUES (?1, ?2, ?3, ?4, '[]', 'active', ?5, ?5)",
            params![item.kind, item.title, item.url, item.content, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// One item, with full content.
    pub fn get(&self, id: i64) -> Result<Item> {
        self.conn
            .query_row(
                &format!("SELECT {ITEM_COLUMNS} FROM items WHERE id = ?1"),
                params![id],
                row_to_item,
            )
            .optional()?
            .with_context(|| format!("no item #{id}"))
    }

    /// Active items whose review is due, oldest first. Content is a preview.
    pub fn due_items(&self) -> Result<Vec<Item>> {
        let now = Utc::now().to_rfc3339();
        self.query_items(
            &format!(
                "SELECT {} FROM items
                 WHERE status = 'active' AND due_at <= ?1
                 ORDER BY due_at ASC",
                list_columns()
            ),
            params![now],
        )
    }

    /// How many active items are due now.
    pub fn due_count(&self) -> Result<usize> {
        let now = Utc::now().to_rfc3339();
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM items WHERE status = 'active' AND due_at <= ?1",
            params![now],
            |r| r.get(0),
        )?)
    }

    /// Everything in the vault, newest first. Content is a preview.
    pub fn all_items(&self) -> Result<Vec<Item>> {
        self.query_items(
            &format!(
                "SELECT {} FROM items ORDER BY created_at DESC",
                list_columns()
            ),
            [],
        )
    }

    /// Every item with full content, oldest first (for export).
    pub fn export_items(&self) -> Result<Vec<Item>> {
        self.query_items(&format!("SELECT {ITEM_COLUMNS} FROM items ORDER BY id ASC"), [])
    }

    /// Active items that have never been enriched (full content).
    pub fn unenriched_items(&self) -> Result<Vec<Item>> {
        self.query_items(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM items
                 WHERE status = 'active' AND enriched_at IS NULL
                 ORDER BY created_at ASC"
            ),
            [],
        )
    }

    fn query_items(&self, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Item>> {
        let mut stmt = self.conn.prepare(sql)?;
        let items = stmt
            .query_map(params, row_to_item)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(items)
    }

    /// Store AI enrichment produced after capture.
    pub fn set_enrichment(
        &self,
        id: i64,
        summary: Option<&str>,
        tags: &[String],
        embedding: Option<&[f32]>,
    ) -> Result<()> {
        let tags_json = serde_json::to_string(tags)?;
        let embedding_json = embedding.map(serde_json::to_string).transpose()?;
        let now = Utc::now().to_rfc3339();
        self.expect_one(
            id,
            self.conn.execute(
                "UPDATE items SET summary = ?1, tags = ?2, embedding = ?3, enriched_at = ?4
                 WHERE id = ?5",
                params![summary, tags_json, embedding_json, now, id],
            )?,
        )
    }

    pub fn apply_schedule(&self, id: i64, sched: &crate::scheduler::Schedule) -> Result<()> {
        self.expect_one(
            id,
            self.conn.execute(
                "UPDATE items SET ease = ?1, interval_days = ?2, repetitions = ?3, due_at = ?4
                 WHERE id = ?5",
                params![
                    sched.ease,
                    sched.interval_days,
                    sched.repetitions,
                    sched.due_at.to_rfc3339(),
                    id
                ],
            )?,
        )
    }

    /// "It's dead" — keep the record, stop scheduling it.
    pub fn archive(&self, id: i64) -> Result<()> {
        self.expect_one(
            id,
            self.conn.execute(
                "UPDATE items SET status = 'archived' WHERE id = ?1",
                params![id],
            )?,
        )
    }

    /// Back from the dead: active again, keeping its schedule (so it's due
    /// right away if its old due date has passed).
    pub fn restore(&self, id: i64) -> Result<()> {
        self.expect_one(
            id,
            self.conn.execute(
                "UPDATE items SET status = 'active' WHERE id = ?1",
                params![id],
            )?,
        )
    }

    /// Permanently remove an item. Prefer [`Db::archive`].
    pub fn delete(&self, id: i64) -> Result<()> {
        self.expect_one(
            id,
            self.conn
                .execute("DELETE FROM items WHERE id = ?1", params![id])?,
        )?;
        self.conn.execute(
            "DELETE FROM not_duplicates WHERE a = ?1 OR b = ?1",
            params![id],
        )?;
        Ok(())
    }

    /// "Bring it back": active and due now, schedule otherwise kept. Used
    /// when something you already have is captured again.
    pub fn bump(&self, id: i64) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.expect_one(
            id,
            self.conn.execute(
                "UPDATE items SET status = 'active', due_at = ?1 WHERE id = ?2",
                params![now, id],
            )?,
        )
    }

    // ---- imported items

    /// The item imported from `source_id`, with when the source last changed.
    pub fn find_by_source(&self, source_id: &str) -> Result<Option<(Item, Option<String>)>> {
        let id: Option<(i64, Option<String>)> = self
            .conn
            .query_row(
                "SELECT id, source_updated_at FROM items WHERE source_id = ?1",
                params![source_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match id {
            Some((id, updated)) => Ok(Some((self.get(id)?, updated))),
            None => Ok(None),
        }
    }

    /// Insert an imported item as archived reference material (searchable
    /// and used for dedupe, but not scheduled until restored).
    pub fn insert_reference(
        &self,
        item: &NewItem,
        source_id: &str,
        source_updated_at: &str,
    ) -> Result<i64> {
        let id = self.insert(item)?;
        self.conn.execute(
            "UPDATE items SET status = 'archived', source_id = ?1, source_updated_at = ?2
             WHERE id = ?3",
            params![source_id, source_updated_at, id],
        )?;
        Ok(id)
    }

    /// Replace an item's title and text with its source's latest version
    /// and attach the source. The embedding is cleared (to be recomputed);
    /// status, schedule, summary and tags are kept.
    pub fn update_from_source(
        &self,
        id: i64,
        title: &str,
        content: &str,
        source_id: &str,
        source_updated_at: &str,
    ) -> Result<()> {
        self.expect_one(
            id,
            self.conn.execute(
                "UPDATE items SET title = ?1, content = ?2, embedding = NULL,
                     source_id = ?3, source_updated_at = ?4
                 WHERE id = ?5",
                params![title, content, source_id, source_updated_at, id],
            )?,
        )
    }

    // ---- dedupe support

    /// Every stored embedding, any status.
    pub fn embeddings(&self) -> Result<Vec<(i64, Vec<f32>)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, embedding FROM items WHERE embedding IS NOT NULL")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // A corrupt embedding is skipped, not fatal: it just won't dedupe.
        Ok(rows
            .into_iter()
            .filter_map(|(id, json)| serde_json::from_str(&json).ok().map(|e| (id, e)))
            .collect())
    }

    /// Items with content but no embedding (e.g. enriched before an
    /// embedding model was installed), any status, oldest first.
    pub fn items_missing_embedding(&self) -> Result<Vec<Item>> {
        self.query_items(
            &format!(
                "SELECT {ITEM_COLUMNS} FROM items
                 WHERE embedding IS NULL AND content IS NOT NULL AND content != ''
                 ORDER BY created_at ASC"
            ),
            [],
        )
    }

    pub fn set_embedding(&self, id: i64, embedding: &[f32]) -> Result<()> {
        self.expect_one(
            id,
            self.conn.execute(
                "UPDATE items SET embedding = ?1 WHERE id = ?2",
                params![serde_json::to_string(embedding)?, id],
            )?,
        )
    }

    /// (id, url) for every item that has a URL, any status.
    pub fn urls(&self) -> Result<Vec<(i64, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, url FROM items WHERE url IS NOT NULL ORDER BY id")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Remember that two items are not duplicates.
    pub fn dismiss_duplicate(&self, a: i64, b: i64) -> Result<()> {
        let (a, b) = (a.min(b), a.max(b));
        self.conn.execute(
            "INSERT OR IGNORE INTO not_duplicates (a, b) VALUES (?1, ?2)",
            params![a, b],
        )?;
        Ok(())
    }

    /// Pairs marked "not duplicates", as (smaller id, larger id).
    pub fn dismissed_duplicates(&self) -> Result<std::collections::HashSet<(i64, i64)>> {
        let mut stmt = self.conn.prepare("SELECT a, b FROM not_duplicates")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// User edits: new title and tags. Tags are normalized (trimmed,
    /// lowercased, deduped, empties dropped); the title can't be blank.
    pub fn update_item(&self, id: i64, title: &str, tags: &[String]) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            anyhow::bail!("title can't be empty");
        }
        let tags_json = serde_json::to_string(&normalize_tags(tags))?;
        self.expect_one(
            id,
            self.conn.execute(
                "UPDATE items SET title = ?1, tags = ?2 WHERE id = ?3",
                params![title, tags_json, id],
            )?,
        )
    }

    fn expect_one(&self, id: i64, changed: usize) -> Result<()> {
        if changed == 0 {
            anyhow::bail!("no item #{id}");
        }
        Ok(())
    }

    /// A raw setting value. See [`crate::settings::Settings`] for the typed view.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

/// Trimmed, lowercased, deduped (first occurrence wins), no empties.
pub fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t = t.trim().to_lowercase();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

fn row_to_item(row: &rusqlite::Row) -> rusqlite::Result<Item> {
    let tags: String = row.get("tags")?;
    Ok(Item {
        id: row.get("id")?,
        kind: row.get("kind")?,
        title: row.get("title")?,
        url: row.get("url")?,
        content: row.get("content")?,
        summary: row.get("summary")?,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        status: row.get("status")?,
        created_at: row.get("created_at")?,
        due_at: row.get("due_at")?,
        enriched_at: row.get("enriched_at")?,
        interval_days: row.get("interval_days")?,
        ease: row.get("ease")?,
        repetitions: row.get("repetitions")?,
        source_id: row.get("source_id")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_item(content: &str) -> NewItem {
        NewItem {
            kind: "text".into(),
            title: "t".into(),
            url: None,
            content: Some(content.into()),
        }
    }

    #[test]
    fn migrates_to_latest_and_is_idempotent() {
        let mut db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len());
        db.migrate().unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len());
    }

    #[test]
    fn upgrades_a_v0_vault_and_backfills_enriched_at() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap(); // pre-versioning vault: user_version = 0
        conn.execute(
            "INSERT INTO items (kind, title, summary, created_at, due_at)
             VALUES ('text', 'old', 'a summary', '2026-01-01T00:00:00+00:00', '2026-01-01T00:00:00+00:00')",
            [],
        )
        .unwrap();
        let db = Db::init(conn).unwrap();
        let item = db.get(1).unwrap();
        assert_eq!(item.enriched_at.as_deref(), Some("2026-01-01T00:00:00+00:00"));
    }

    #[test]
    fn refuses_a_newer_vault() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        assert!(Db::init(conn).is_err());
    }

    #[test]
    fn lists_truncate_content_but_get_does_not() {
        let db = Db::open_in_memory().unwrap();
        let long = "x".repeat(PREVIEW_CHARS * 2);
        let id = db.insert(&text_item(&long)).unwrap();
        assert_eq!(db.all_items().unwrap()[0].content.as_ref().unwrap().len(), PREVIEW_CHARS);
        assert_eq!(db.due_items().unwrap()[0].content.as_ref().unwrap().len(), PREVIEW_CHARS);
        assert_eq!(db.get(id).unwrap().content.unwrap().len(), PREVIEW_CHARS * 2);
    }

    #[test]
    fn due_count_ignores_archived_and_future() {
        let db = Db::open_in_memory().unwrap();
        let a = db.insert(&text_item("a")).unwrap();
        let b = db.insert(&text_item("b")).unwrap();
        db.insert(&text_item("c")).unwrap();
        db.archive(a).unwrap();
        let later = crate::scheduler::next_state(2.5, 0.0, 0, crate::scheduler::Outcome::Useful);
        db.apply_schedule(b, &later).unwrap();
        assert_eq!(db.due_count().unwrap(), 1);
        assert_eq!(db.due_items().unwrap().len(), 1);
    }

    #[test]
    fn archive_restore_delete() {
        let db = Db::open_in_memory().unwrap();
        let id = db.insert(&text_item("a")).unwrap();
        db.archive(id).unwrap();
        assert_eq!(db.get(id).unwrap().status, "archived");
        db.restore(id).unwrap();
        assert_eq!(db.get(id).unwrap().status, "active");
        db.delete(id).unwrap();
        assert!(db.get(id).is_err());
        assert!(db.delete(id).is_err());
        assert!(db.restore(id).is_err());
    }

    #[test]
    fn update_item_normalizes_and_validates() {
        let db = Db::open_in_memory().unwrap();
        let id = db.insert(&text_item("a")).unwrap();
        let tags: Vec<String> = [" Rust", "rust", "", "SQL "].map(String::from).to_vec();
        db.update_item(id, "  New title ", &tags).unwrap();
        let item = db.get(id).unwrap();
        assert_eq!(item.title, "New title");
        assert_eq!(item.tags, vec!["rust", "sql"]);
        assert!(db.update_item(id, "   ", &[]).is_err());
        assert!(db.update_item(999, "x", &[]).is_err());
    }

    #[test]
    fn missing_ids_are_errors() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.get(42).is_err());
        assert!(db.archive(42).is_err());
        assert!(db.set_enrichment(42, None, &[], None).is_err());
    }

    #[test]
    fn enrichment_marks_item_enriched() {
        let db = Db::open_in_memory().unwrap();
        let id = db.insert(&text_item("hello")).unwrap();
        assert_eq!(db.unenriched_items().unwrap().len(), 1);
        db.set_enrichment(id, None, &["a".into()], None).unwrap();
        assert!(db.unenriched_items().unwrap().is_empty());
        assert!(db.get(id).unwrap().enriched_at.is_some());
    }

    #[test]
    fn settings_round_trip() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.get_setting("k").unwrap(), None);
        db.set_setting("k", "1").unwrap();
        db.set_setting("k", "2").unwrap();
        assert_eq!(db.get_setting("k").unwrap().as_deref(), Some("2"));
    }
}
