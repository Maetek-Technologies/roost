//! The one capture pipeline every entry point uses (CLI, app, hotkey,
//! extension, Outline sync).
//!
//! It's split into network steps and DB steps because the app holds the vault
//! behind a mutex and must not keep it locked across an `await`:
//!
//! ```text
//! let new = ingest::prepare(input).await?;          // network: fetch page
//! let id  = db.insert(&new)?;                       // db
//! let e   = enricher.enrich(&text).await;           // network: Ollama
//! ingest::store_enrichment(&db, id, e.as_ref())?;   // db
//! ```
//!
//! Dedupe (phase 3) slots in between `prepare` and `insert`.

use crate::capture;
use crate::db::{Db, NewItem};
use crate::enrich::Enrichment;
use anyhow::Result;

/// Something to capture. `title`, when given, wins over the page title or
/// the text's first line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Url { url: String, title: Option<String> },
    Text { text: String, title: Option<String> },
}

impl Input {
    /// A URL if it looks like one, otherwise text.
    pub fn parse(value: &str) -> Input {
        Self::parse_titled(value, None)
    }

    /// [`Input::parse`] with a user-supplied title (blank = none).
    pub fn parse_titled(value: &str, title: Option<String>) -> Input {
        let title = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let v = value.trim();
        if (v.starts_with("http://") || v.starts_with("https://")) && !v.contains(char::is_whitespace)
        {
            Input::Url {
                url: v.to_string(),
                title,
            }
        } else {
            Input::Text {
                text: value.to_string(),
                title,
            }
        }
    }
}

/// Turn input into a ready-to-insert item. Fetches the page for URLs.
pub async fn prepare(input: Input) -> Result<NewItem> {
    match input {
        Input::Url { url, title } => {
            let cap = capture::fetch_url(&url).await?;
            Ok(NewItem {
                kind: "url".into(),
                title: title.unwrap_or(cap.title),
                url: Some(url),
                content: Some(cap.text),
            })
        }
        Input::Text { text, title } => {
            if text.trim().is_empty() {
                anyhow::bail!("nothing to save: text is empty");
            }
            let title = title.unwrap_or_else(|| title_from_text(&text));
            Ok(NewItem {
                kind: "text".into(),
                title,
                url: None,
                content: Some(text),
            })
        }
    }
}

/// First non-blank line, whitespace-collapsed, at most 80 chars.
pub fn title_from_text(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("untitled");
    line.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect()
}

/// Save enrichment if there is any. Returns whether the item was enriched.
pub fn store_enrichment(db: &Db, id: i64, enrichment: Option<&Enrichment>) -> Result<bool> {
    let Some(e) = enrichment else {
        return Ok(false);
    };
    db.set_enrichment(id, e.summary.as_deref(), &e.tags, e.embedding.as_deref())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_distinguishes_urls_from_text() {
        assert_eq!(
            Input::parse("  https://a.b/c "),
            Input::Url {
                url: "https://a.b/c".into(),
                title: None
            }
        );
        assert_eq!(
            Input::parse_titled("https://a.b/c", Some("  ".into())),
            Input::parse("https://a.b/c")
        );
        assert!(matches!(Input::parse("http is a protocol"), Input::Text { .. }));
        assert!(matches!(
            Input::parse("https://a.b see this"),
            Input::Text { .. }
        ));
    }

    #[test]
    fn title_from_text_skips_blank_lines_and_collapses() {
        assert_eq!(title_from_text("\n\n  hello    world \nmore"), "hello world");
        assert_eq!(title_from_text("   "), "untitled");
        assert_eq!(title_from_text(&"y".repeat(200)).len(), 80);
    }

    #[tokio::test]
    async fn prepare_text_uses_given_title_or_derives_one() {
        let n = prepare(Input::parse_titled("body", Some(" Mine ".into())))
            .await
            .unwrap();
        assert_eq!((n.kind.as_str(), n.title.as_str()), ("text", "Mine"));
        let n = prepare(Input::Text {
            text: "first line\nsecond".into(),
            title: None,
        })
        .await
        .unwrap();
        assert_eq!(n.title, "first line");
        assert!(prepare(Input::Text {
            text: "  ".into(),
            title: None
        })
        .await
        .is_err());
    }

    #[test]
    fn store_enrichment_none_is_a_noop() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .insert(&NewItem {
                kind: "text".into(),
                title: "t".into(),
                url: None,
                content: Some("c".into()),
            })
            .unwrap();
        assert!(!store_enrichment(&db, id, None).unwrap());
        assert!(db.get(id).unwrap().enriched_at.is_none());
        let e = Enrichment {
            tags: vec!["x".into()],
            ..Default::default()
        };
        assert!(store_enrichment(&db, id, Some(&e)).unwrap());
        assert_eq!(db.get(id).unwrap().tags, vec!["x"]);
    }
}
