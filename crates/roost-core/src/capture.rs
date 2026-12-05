use anyhow::{Context, Result};
use scraper::{Html, Selector};

/// What a captured page gives us.
pub struct Captured {
    pub title: String,
    pub text: String,
}

/// Fetch a URL and pull out a readable title + body text.
pub async fn fetch_url(url: &str) -> Result<Captured> {
    let client = reqwest::Client::builder()
        .user_agent("roost/0.1")
        .build()
        .context("building http client")?;
    let resp = client.get(url).send().await.context("fetching page")?;
    let status = resp.status();
    let body = resp.text().await.context("reading page body")?;
    if !status.is_success() {
        anyhow::bail!("HTTP {} for {}", status, url);
    }
    Ok(parse_html(&body, url))
}

fn parse_html(html: &str, url: &str) -> Captured {
    let doc = Html::parse_document(html);

    let title = Selector::parse("title")
        .ok()
        .and_then(|sel| doc.select(&sel).next())
        .map(|el| el.text().collect::<String>())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| url.to_string());

    let mut parts = Vec::new();
    if let Ok(sel) = Selector::parse("body") {
        if let Some(body) = doc.select(&sel).next() {
            for node in body.descendants() {
                let Some(text) = node.value().as_text() else {
                    continue;
                };
                let skipped = node.ancestors().any(|a| {
                    matches!(
                        a.value().as_element().map(|e| e.name()),
                        Some("script") | Some("style") | Some("noscript") | Some("svg")
                    )
                });
                if !skipped {
                    let trimmed = text.text.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_string());
                    }
                }
            }
        }
    }

    // Collapse runs of whitespace.
    let raw = parts.join(" ");
    let mut out = String::with_capacity(raw.len());
    let mut last_space = true;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }

    Captured {
        title,
        text: out.trim().to_string(),
    }
}