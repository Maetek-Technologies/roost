//! Getting everything out: one JSON file, or one Markdown file per item.

use crate::db::{Db, Item};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde_json::json;
use std::path::Path;

/// The whole vault as pretty JSON (embeddings left out).
pub fn to_json(db: &Db) -> Result<String> {
    let items = db.export_items()?;
    Ok(serde_json::to_string_pretty(&json!({
        "exported_at": Utc::now().to_rfc3339(),
        "schema_version": db.schema_version()?,
        "count": items.len(),
        "items": items,
    }))?)
}

/// One `NNNN-title.md` per item, with YAML front matter, into `dir` (which
/// must not exist yet or be empty). Returns how many files were written.
pub fn to_markdown(db: &Db, dir: &Path) -> Result<usize> {
    if dir.exists() && dir.read_dir()?.next().is_some() {
        bail!("{} isn't empty", dir.display());
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let items = db.export_items()?;
    for item in &items {
        let path = dir.join(format!("{:04}-{}.md", item.id, slug(&item.title)));
        std::fs::write(&path, markdown(item)).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(items.len())
}

fn markdown(item: &Item) -> String {
    // JSON strings are valid YAML scalars, so quoting is just to_string.
    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let mut out = String::from("---\n");
    out += &format!("id: {}\n", item.id);
    out += &format!("title: {}\n", q(&item.title));
    out += &format!("kind: {}\n", item.kind);
    out += &format!("status: {}\n", item.status);
    if let Some(u) = &item.url {
        out += &format!("url: {}\n", q(u));
    }
    out += &format!("tags: [{}]\n", item.tags.iter().map(|t| q(t)).collect::<Vec<_>>().join(", "));
    out += &format!("created: {}\n", item.created_at);
    out += &format!("due: {}\n", item.due_at);
    out += &format!("reviews: {}\n", item.repetitions);
    if let Some(s) = &item.source_id {
        out += &format!("source: {}\n", q(s));
    }
    out += "---\n\n";
    out += &format!("# {}\n\n", item.title);
    if let Some(s) = &item.summary {
        out += &format!("> {}\n\n", s.replace('\n', "\n> "));
    }
    if let Some(c) = &item.content {
        out += c.trim();
        out.push('\n');
    }
    out
}

/// Filesystem-safe, lowercase, at most 60 chars.
fn slug(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    let s: String = s.chars().take(60).collect();
    if s.is_empty() { "untitled".into() } else { s.trim_end_matches('-').to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewItem;

    #[test]
    fn exports_json_and_markdown() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .insert(&NewItem {
                kind: "url".into(),
                title: "Partial: Indexes / \"SQLite\"".into(),
                url: Some("https://sqlite.org/partialindex.html".into()),
                content: Some("Body text".into()),
            })
            .unwrap();
        db.set_enrichment(id, Some("Two lines\nof summary"), &["sqlite".into()], Some(&[0.1])).unwrap();

        let j: serde_json::Value = serde_json::from_str(&to_json(&db).unwrap()).unwrap();
        assert_eq!(j["count"], 1);
        assert_eq!(j["items"][0]["content"], "Body text");
        assert!(j["items"][0].get("embedding").is_none());

        let dir = std::env::temp_dir().join(format!("roost-export-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(to_markdown(&db, &dir).unwrap(), 1);
        let md = std::fs::read_to_string(dir.join("0001-partial-indexes-sqlite.md")).unwrap();
        assert!(md.contains("title: \"Partial: Indexes / \\\"SQLite\\\"\""));
        assert!(md.contains("tags: [\"sqlite\"]"));
        assert!(md.contains("> Two lines\n> of summary"));
        assert!(md.ends_with("Body text\n"));
        assert!(to_markdown(&db, &dir).is_err()); // not empty any more
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn slug_is_safe() {
        assert_eq!(slug("Hello, World! ünï"), "hello-world-ünï");
        assert_eq!(slug("///"), "untitled");
    }
}
