//! Spotting things you've already saved: the same URL (after normalizing
//! away tracking junk), or content whose embedding is nearly identical.

use crate::db::{Db, Item, PREVIEW_CHARS};
use crate::enrich::Enricher;
use crate::ingest::Vault;
use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;

/// Query parameters that never change what a page is.
const TRACKING_PARAMS: &[&str] = &[
    "fbclid", "gclid", "dclid", "msclkid", "mc_cid", "mc_eid", "igshid", "ref_src", "ref_url",
    "si", "_hsenc", "_hsmi", "yclid",
];

/// A comparable form of a URL: no scheme, no `www.`, no fragment, no
/// tracking parameters, sorted query, no trailing slash. Not a valid URL —
/// only for comparing. Unparseable input is just trimmed and lowercased.
pub fn normalize_url(raw: &str) -> String {
    let Ok(url) = reqwest::Url::parse(raw.trim()) else {
        return raw.trim().to_lowercase();
    };
    let host = url.host_str().unwrap_or("").trim_start_matches("www.");
    let mut out = host.to_string();
    if let Some(port) = url.port() {
        out.push_str(&format!(":{port}"));
    }
    let path = url.path().trim_end_matches('/');
    out.push_str(path);
    let mut query: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| {
            let k = k.to_lowercase();
            !k.starts_with("utm_") && !TRACKING_PARAMS.contains(&k.as_str())
        })
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if !query.is_empty() {
        query.sort();
        let q: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        out.push('?');
        out.push_str(&q.join("&"));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    /// Same URL once normalized.
    Url,
    /// Embeddings at or above the dedupe threshold.
    Similar,
}

/// An existing item that a capture duplicates.
#[derive(Debug, Clone, Serialize)]
pub struct Duplicate {
    /// The existing item (content trimmed to a preview).
    pub item: Item,
    pub kind: MatchKind,
    /// Cosine similarity; 1.0 for URL matches.
    pub similarity: f64,
}

/// Two items in the vault that look like duplicates of each other.
#[derive(Debug, Clone, Serialize)]
pub struct Pair {
    /// The older item.
    pub a: Item,
    /// The newer item.
    pub b: Item,
    pub kind: MatchKind,
    pub similarity: f64,
}

/// An existing item with the same normalized URL, if any.
pub fn find_by_url(db: &Db, url: &str) -> Result<Option<Duplicate>> {
    let wanted = normalize_url(url);
    for (id, existing) in db.urls()? {
        if normalize_url(&existing) == wanted {
            return Ok(Some(Duplicate {
                item: preview(db.get(id)?),
                kind: MatchKind::Url,
                similarity: 1.0,
            }));
        }
    }
    Ok(None)
}

/// The most similar existing item at or above `threshold`, if any.
pub fn find_similar(db: &Db, embedding: &[f32], threshold: f64) -> Result<Option<Duplicate>> {
    let best = db
        .embeddings()?
        .into_iter()
        .map(|(id, e)| (id, cosine_similarity(embedding, &e)))
        .filter(|(_, sim)| *sim >= threshold)
        .max_by(|a, b| a.1.total_cmp(&b.1));
    match best {
        Some((id, similarity)) => Ok(Some(Duplicate {
            item: preview(db.get(id)?),
            kind: MatchKind::Similar,
            similarity,
        })),
        None => Ok(None),
    }
}

/// Every likely-duplicate pair of active items (archiving one side settles
/// a pair; so does dismissing it), most similar first. URL matches come
/// first at similarity 1.0.
pub fn pairs(db: &Db, threshold: f64) -> Result<Vec<Pair>> {
    let dismissed = db.dismissed_duplicates()?;
    let mut found: HashMap<(i64, i64), (MatchKind, f64)> = HashMap::new();

    let mut by_url: HashMap<String, Vec<i64>> = HashMap::new();
    for (id, url) in db.urls()? {
        by_url.entry(normalize_url(&url)).or_default().push(id);
    }
    for ids in by_url.values() {
        for (i, &a) in ids.iter().enumerate() {
            for &b in &ids[i + 1..] {
                found.insert(key(a, b), (MatchKind::Url, 1.0));
            }
        }
    }

    // Normalize once so each comparison is a plain dot product.
    let vectors: Vec<(i64, Vec<f32>)> = db
        .embeddings()?
        .into_iter()
        .filter_map(|(id, e)| unit(&e).map(|u| (id, u)))
        .collect();
    for (i, (a, ea)) in vectors.iter().enumerate() {
        for (b, eb) in &vectors[i + 1..] {
            if ea.len() != eb.len() {
                continue; // embedded by different models
            }
            let sim: f64 = ea.iter().zip(eb).map(|(x, y)| (*x as f64) * (*y as f64)).sum();
            if sim >= threshold {
                found.entry(key(*a, *b)).or_insert((MatchKind::Similar, sim));
            }
        }
    }

    let items: HashMap<i64, Item> = db
        .all_items()?
        .into_iter()
        .filter(|i| i.status == "active")
        .map(|i| (i.id, i))
        .collect();
    let mut pairs: Vec<Pair> = found
        .into_iter()
        .filter(|(k, _)| !dismissed.contains(k))
        .filter_map(|((a, b), (kind, similarity))| {
            Some(Pair {
                a: items.get(&a)?.clone(),
                b: items.get(&b)?.clone(),
                kind,
                similarity,
            })
        })
        .collect();
    pairs.sort_by(|x, y| {
        y.similarity
            .total_cmp(&x.similarity)
            .then(x.a.id.cmp(&y.a.id))
            .then(x.b.id.cmp(&y.b.id))
    });
    Ok(pairs)
}

/// Embed every item that lacks an embedding. Stops early (returning what
/// it managed) if Ollama is unreachable or has no embedding model.
/// `progress(done, total)` is called after each item.
pub async fn backfill_embeddings(
    vault: &impl Vault,
    enricher: &Enricher,
    mut progress: impl FnMut(usize, usize),
) -> Result<usize> {
    let todo = vault.with(|db| db.items_missing_embedding())?;
    let total = todo.len();
    let mut done = 0;
    for item in todo {
        let Some(text) = item.content.as_deref() else {
            continue;
        };
        let Some(e) = enricher.embed(text).await else {
            break;
        };
        vault.with(|db| db.set_embedding(item.id, &e))?;
        done += 1;
        progress(done, total);
    }
    Ok(done)
}

/// Cosine similarity; 0 for mismatched or empty vectors.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f64 = a.iter().zip(b).map(|(x, y)| (*x as f64) * (*y as f64)).sum();
    let na: f64 = a.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|y| (*y as f64).powi(2)).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

fn unit(v: &[f32]) -> Option<Vec<f32>> {
    let norm = v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    (norm > 0.0).then(|| v.iter().map(|x| (*x as f64 / norm) as f32).collect())
}

fn key(a: i64, b: i64) -> (i64, i64) {
    (a.min(b), a.max(b))
}

/// Trim content to a preview, like list queries do.
fn preview(mut item: Item) -> Item {
    if let Some(c) = &item.content {
        if c.chars().count() > PREVIEW_CHARS {
            item.content = Some(c.chars().take(PREVIEW_CHARS).collect());
        }
    }
    item
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewItem;

    #[test]
    fn normalize_url_ignores_noise() {
        let n = normalize_url;
        assert_eq!(n("https://www.Example.com/a/b/"), "example.com/a/b");
        assert_eq!(n("http://example.com/a/b#section"), "example.com/a/b");
        assert_eq!(
            n("https://example.com/a?utm_source=x&b=2&a=1&fbclid=z"),
            "example.com/a?a=1&b=2"
        );
        assert_eq!(n("https://example.com"), n("https://example.com/"));
        assert_ne!(n("https://example.com/a?id=1"), n("https://example.com/a?id=2"));
        assert_eq!(n("https://example.com:8080/x"), "example.com:8080/x");
        assert_eq!(n("  not a url "), "not a url");
    }

    #[test]
    fn cosine_handles_edge_cases() {
        assert!((cosine_similarity(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-9);
        assert_eq!(cosine_similarity(&[1.0, 0.0], &[0.0, 1.0]), 0.0);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), 0.0);
        assert_eq!(cosine_similarity(&[0.0, 0.0], &[1.0, 1.0]), 0.0);
    }

    fn add(db: &Db, url: Option<&str>, emb: Option<&[f32]>) -> i64 {
        let id = db
            .insert(&NewItem {
                kind: if url.is_some() { "url" } else { "text" }.into(),
                title: "t".into(),
                url: url.map(Into::into),
                content: Some("c".into()),
            })
            .unwrap();
        if let Some(e) = emb {
            db.set_embedding(id, e).unwrap();
        }
        id
    }

    #[test]
    fn finds_url_and_similar_duplicates() {
        let db = Db::open_in_memory().unwrap();
        let a = add(&db, Some("https://x.dev/doc/"), Some(&[1.0, 0.0, 0.0]));
        let b = add(&db, None, Some(&[0.0, 1.0, 0.0]));

        let d = find_by_url(&db, "http://www.x.dev/doc?utm_medium=y").unwrap().unwrap();
        assert_eq!((d.item.id, d.kind), (a, MatchKind::Url));
        assert!(find_by_url(&db, "https://x.dev/other").unwrap().is_none());

        let d = find_similar(&db, &[0.1, 1.0, 0.0], 0.9).unwrap().unwrap();
        assert_eq!((d.item.id, d.kind), (b, MatchKind::Similar));
        assert!(find_similar(&db, &[0.7, 0.7, 0.0], 0.9).unwrap().is_none());
    }

    #[test]
    fn pairs_combine_url_and_similarity_and_respect_dismissals() {
        let db = Db::open_in_memory().unwrap();
        let a = add(&db, Some("https://x.dev/doc"), Some(&[1.0, 0.0]));
        let b = add(&db, Some("https://x.dev/doc/#top"), Some(&[0.0, 1.0]));
        let c = add(&db, None, Some(&[0.05, 1.0]));
        let _unrelated = add(&db, None, Some(&[1.0, -1.0]));

        let p = pairs(&db, 0.9).unwrap();
        let got: Vec<_> = p.iter().map(|p| (p.a.id, p.b.id, p.kind)).collect();
        assert_eq!(got, vec![(a, b, MatchKind::Url), (b, c, MatchKind::Similar)]);

        db.dismiss_duplicate(c, b).unwrap();
        assert_eq!(pairs(&db, 0.9).unwrap().len(), 1);
        db.archive(a).unwrap();
        assert!(pairs(&db, 0.9).unwrap().is_empty());
        // Deleting an item forgets its dismissals.
        db.delete(c).unwrap();
        assert!(db.dismissed_duplicates().unwrap().is_empty());
    }

    #[test]
    fn bump_restores_and_makes_due() {
        let db = Db::open_in_memory().unwrap();
        let id = add(&db, None, None);
        db.archive(id).unwrap();
        db.bump(id).unwrap();
        assert_eq!(db.get(id).unwrap().status, "active");
        assert_eq!(db.due_count().unwrap(), 1);
    }
}
