use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// One captured thing living in the vault.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub url: Option<String>,
    pub content: Option<String>,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub status: String,
    pub created_at: String,
    pub due_at: String,
    pub interval_days: f64,
    pub ease: f64,
    pub repetitions: i64,
}

/// What you hand to [`Db::insert`].
pub struct NewItem {
    pub kind: String,
    pub title: String,
    pub url: Option<String>,
    pub content: Option<String>,
}

pub struct Db {
    conn: Connection,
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

    pub fn open(path: &PathBuf) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating vault dir {}", parent.display()))?;
        }
        let conn =
            Connection::open(path).with_context(|| format!("opening vault {}", path.display()))?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&Self::default_path())
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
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
        )?;
        Ok(())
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

    pub fn get(&self, id: i64) -> Result<Item> {
        self.conn.query_row(
            "SELECT id, kind, title, url, content, summary, tags, status,
                    created_at, due_at, interval_days, ease, repetitions
             FROM items WHERE id = ?1",
            params![id],
            row_to_item,
        )
        .with_context(|| format!("item #{}", id))
    }

    /// Active items whose review is due, oldest first.
    pub fn due_items(&self) -> Result<Vec<Item>> {
        let now = Utc::now().to_rfc3339();
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, title, url, content, summary, tags, status,
                    created_at, due_at, interval_days, ease, repetitions
             FROM items
             WHERE status = 'active' AND due_at <= ?1
             ORDER BY due_at ASC",
        )?;
        let items = stmt
            .query_map(params![now], row_to_item)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(items)
    }

    /// Everything in the vault, newest first.
    pub fn all_items(&self) -> Result<Vec<Item>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, title, url, content, summary, tags, status,
                    created_at, due_at, interval_days, ease, repetitions
             FROM items
             ORDER BY created_at DESC",
        )?;
        let items = stmt
            .query_map([], row_to_item)?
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
        let embedding_json =
            embedding.map(|e| serde_json::to_string(e).unwrap_or_else(|_| "[]".into()));
        self.conn.execute(
            "UPDATE items SET summary = ?1, tags = ?2, embedding = ?3 WHERE id = ?4",
            params![summary, tags_json, embedding_json, id],
        )?;
        Ok(())
    }

    pub fn apply_schedule(&self, id: i64, sched: &crate::scheduler::Schedule) -> Result<()> {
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
        )?;
        Ok(())
    }

    /// "It's dead" — keep the record, stop scheduling it.
    pub fn archive(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE items SET status = 'archived' WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }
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
        interval_days: row.get("interval_days")?,
        ease: row.get("ease")?,
        repetitions: row.get("repetitions")?,
    })
}