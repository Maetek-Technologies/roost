use anyhow::{Context, Result};
use scraper::{Html, Selector};
use std::time::Duration;

/// What a captured page gives us.
pub struct Captured {
    pub title: String,
    pub text: String,
}

/// Pages bigger than this are refused rather than buffered.
const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;

/// Fetch a URL and pull out a readable title + body text.
///
/// Only HTML and plain-text responses are accepted; anything else (PDFs,
/// images, archives) is rejected instead of being stored as garbage.
pub async fn fetch_url(url: &str) -> Result<Captured> {
    let client = reqwest::Client::builder()
        .user_agent("roost/0.1")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .context("building http client")?;
    let mut resp = client.get(url).send().await.context("fetching page")?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("HTTP {} for {}", status, url);
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let kind = classify(&content_type)
        .with_context(|| format!("unsupported content type '{content_type}' for {url}"))?;

    if resp.content_length().is_some_and(|n| n as usize > MAX_BODY_BYTES) {
        anyhow::bail!("page too large (> {} MB): {}", MAX_BODY_BYTES / 1024 / 1024, url);
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.context("reading page body")? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            anyhow::bail!("page too large (> {} MB): {}", MAX_BODY_BYTES / 1024 / 1024, url);
        }
        body.extend_from_slice(&chunk);
    }
    let body = String::from_utf8_lossy(&body);

    Ok(match kind {
        Kind::Html => parse_html(&body, url),
        Kind::Text => Captured {
            title: body
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| {
                    let words = l.split_whitespace().collect::<Vec<_>>().join(" ");
                    words.chars().take(80).collect()
                })
                .unwrap_or_else(|| url.to_string()),
            text: body.trim().to_string(),
        },
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Html,
    Text,
}

/// Which content types we know how to read. A missing header is treated as
/// HTML, since plenty of servers omit it for ordinary pages.
fn classify(content_type: &str) -> Option<Kind> {
    let mime = content_type.split(';').next().unwrap_or("").trim();
    match mime {
        "" | "text/html" | "application/xhtml+xml" => Some(Kind::Html),
        "text/plain" | "text/markdown" | "text/x-markdown" => Some(Kind::Text),
        _ => None,
    }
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
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_content_types() {
        assert_eq!(classify("text/html; charset=utf-8"), Some(Kind::Html));
        assert_eq!(classify(""), Some(Kind::Html));
        assert_eq!(classify("text/plain"), Some(Kind::Text));
        assert_eq!(classify("application/pdf"), None);
        assert_eq!(classify("image/png"), None);
    }

    #[test]
    fn parse_html_skips_scripts_and_collapses_whitespace() {
        let html = "<html><head><title> Hi </title></head><body>\
                    <p>one\n\n two</p><script>evil()</script><style>x{}</style>\
                    <p>three</p></body></html>";
        let c = parse_html(html, "https://x");
        assert_eq!(c.title, "Hi");
        assert_eq!(c.text, "one two three");
    }

    #[test]
    fn parse_html_falls_back_to_url_for_title() {
        let c = parse_html("<html><body>x</body></html>", "https://x");
        assert_eq!(c.title, "https://x");
    }
}
