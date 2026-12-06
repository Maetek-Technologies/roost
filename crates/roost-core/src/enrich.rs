use serde::{Deserialize, Serialize};

/// Talks to a local Ollama instance. Everything degrades gracefully:
/// if Ollama is unreachable, enrichment silently returns `None`.
///
/// Model resolution: the configured models are preferred, but if they aren't
/// present we fall back to whatever the local Ollama actually has — the first
/// non-embedding model for chat, and any model with "embed" in its name for
/// embeddings.
pub struct Enricher {
    client: reqwest::Client,
    base_url: String,
    chat_model: String,
    embed_model: String,
    min_summary_chars: usize,
}

/// Installed models and the ones enrichment resolves to.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModelReport {
    pub installed: Vec<String>,
    /// Model used for summaries/tags (`None`: nothing suitable installed).
    pub chat: Option<String>,
    /// Model used for embeddings (`None`: no embedding model installed).
    pub embed: Option<String>,
}

/// What enrichment produced for one piece of text.
#[derive(Debug, Clone, Default)]
pub struct Enrichment {
    /// `None` for short text (it speaks for itself) or if the model failed.
    pub summary: Option<String>,
    pub tags: Vec<String>,
    /// `None` when no embedding model is installed.
    pub embedding: Option<Vec<f32>>,
}

impl Enricher {
    pub fn new(settings: &crate::settings::Settings) -> Self {
        Self {
            // Fail fast if Ollama isn't listening, but give a local model
            // room to generate.
            client: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(3))
                .timeout(std::time::Duration::from_secs(120))
                .build()
                .unwrap_or_default(),
            base_url: settings.ollama_host.trim_end_matches('/').to_string(),
            chat_model: settings.chat_model.clone(),
            embed_model: settings.embed_model.clone(),
            min_summary_chars: settings.min_summary_chars,
        }
    }

    /// Summary + tags + embedding in one go. Returns `None` only when Ollama
    /// is unreachable (or has no models), so callers can tell "failed" from
    /// "enriched, but nothing to summarize".
    pub async fn enrich(&self, text: &str) -> Option<Enrichment> {
        let models = self.models().await?;
        let chat = self.pick_chat(&models)?;
        let summary = if text.chars().count() < self.min_summary_chars {
            None
        } else {
            self.summarize_with(&chat, text).await
        };
        let tags = self.tags_with(&chat, text).await;
        if summary.is_none() && tags.is_none() {
            // Every chat call failed (or was skipped and the one that ran
            // failed): treat as unreachable rather than marking the item
            // enriched with nothing.
            return None;
        }
        let embedding = match self.pick_embed(&models) {
            Some(m) => self.embed_with(&m, text).await,
            None => None,
        };
        Some(Enrichment {
            summary,
            tags: tags.unwrap_or_default(),
            embedding,
        })
    }

    /// What's installed and which models enrichment would actually use, or
    /// `None` if Ollama isn't reachable. Uses the same picking rules as
    /// [`Enricher::enrich`], so the settings screen can't disagree with it.
    pub async fn model_report(&self) -> Option<ModelReport> {
        let installed = self.models().await?;
        Some(ModelReport {
            chat: self.pick_chat(&installed),
            embed: self.pick_embed(&installed),
            installed,
        })
    }

    /// A two-sentence summary of the given text.
    async fn summarize_with(&self, model: &str, text: &str) -> Option<String> {
        let prompt = format!(
            "Summarize the following in at most two sentences. \
             Be concrete; no preamble.\n\n{}\n",
            truncate(text, 6000)
        );
        self.chat(model, &prompt).await
    }

    /// 3-6 short tags as a JSON array, e.g. ["rust", "sqlite", "srs"].
    async fn tags_with(&self, model: &str, text: &str) -> Option<Vec<String>> {
        let prompt = format!(
            "Give 3 to 6 short lowercase tags for the following text, \
             as a bare JSON array of strings. No commentary.\n\n{}\n",
            truncate(text, 4000)
        );
        let raw = self.chat(model, &prompt).await?;
        // Models love code fences; strip them.
        let cleaned = raw
            .trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        serde_json::from_str(cleaned).ok()
    }

    /// An embedding vector for dedupe / similarity. `None` when no embedding
    /// model is available locally.
    async fn embed_with(&self, model: &str, text: &str) -> Option<Vec<f32>> {
        #[derive(Serialize)]
        struct Req<'a> {
            model: &'a str,
            input: &'a str,
        }
        #[derive(Deserialize)]
        struct Res {
            embeddings: Vec<Vec<f32>>,
        }
        let req = Req {
            model,
            input: truncate(text, 8000),
        };
        let res: Res = self
            .client
            .post(format!("{}/api/embed", self.base_url))
            .json(&req)
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        res.embeddings.into_iter().next()
    }

    /// Cosine similarity between two embeddings (for dedupe at capture time).
    pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
        if a.len() != b.len() || a.is_empty() {
            return 0.0;
        }
        let dot: f64 = a
            .iter()
            .zip(b)
            .map(|(x, y)| (*x as f64) * (*y as f64))
            .sum();
        let na: f64 = a
            .iter()
            .map(|x| (*x as f64) * (*x as f64))
            .sum::<f64>()
            .sqrt();
        let nb: f64 = b
            .iter()
            .map(|y| (*y as f64) * (*y as f64))
            .sum::<f64>()
            .sqrt();
        if na == 0.0 || nb == 0.0 {
            0.0
        } else {
            dot / (na * nb)
        }
    }

    /// Models installed on the local Ollama, if reachable.
    async fn models(&self) -> Option<Vec<String>> {
        #[derive(Deserialize)]
        struct Model {
            name: String,
        }
        #[derive(Deserialize)]
        struct Res {
            models: Vec<Model>,
        }
        let res: Res = self
            .client
            .get(format!("{}/api/tags", self.base_url))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        Some(res.models.into_iter().map(|m| m.name).collect())
    }

    /// Preferred chat model if installed; otherwise one from the same family;
    /// otherwise the first installed model that isn't an embedder.
    fn pick_chat(&self, models: &[String]) -> Option<String> {
        let family = self.chat_model.split(':').next().unwrap_or("");
        models
            .iter()
            .find(|m| **m == self.chat_model)
            .or_else(|| {
                models
                    .iter()
                    .find(|m| !family.is_empty() && m.starts_with(family))
            })
            .or_else(|| models.iter().find(|m| !is_embedder(m)))
            .cloned()
    }

    /// The configured embedder if installed, else any model that looks like one.
    fn pick_embed(&self, models: &[String]) -> Option<String> {
        models
            .iter()
            .find(|m| **m == self.embed_model || m.split(':').next() == Some(&self.embed_model))
            .or_else(|| models.iter().find(|m| is_embedder(m)))
            .cloned()
    }

    async fn chat(&self, model: &str, prompt: &str) -> Option<String> {
        #[derive(Serialize)]
        struct Msg<'a> {
            role: &'a str,
            content: &'a str,
        }
        #[derive(Serialize)]
        struct Req<'a> {
            model: &'a str,
            messages: Vec<Msg<'a>>,
            stream: bool,
        }
        #[derive(Deserialize)]
        struct ResMsg {
            content: String,
        }
        #[derive(Deserialize)]
        struct Res {
            message: ResMsg,
        }
        let req = Req {
            model,
            messages: vec![Msg {
                role: "user",
                content: prompt,
            }],
            stream: false,
        };
        let res: Res = self
            .client
            .post(format!("{}/api/chat", self.base_url))
            .json(&req)
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        let content = res.message.content.trim();
        if content.is_empty() {
            None
        } else {
            Some(content.to_string())
        }
    }
}

fn is_embedder(model: &str) -> bool {
    model.to_lowercase().contains("embed")
}

fn truncate(text: &str, max_chars: usize) -> &str {
    if text.chars().count() <= max_chars {
        return text;
    }
    let byte_idx = text
        .char_indices()
        .nth(max_chars)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    &text[..byte_idx]
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn enricher(chat: &str, embed: &str) -> Enricher {
        Enricher::new(&Settings {
            chat_model: chat.into(),
            embed_model: embed.into(),
            ..Default::default()
        })
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn chat_prefers_exact_then_family_then_non_embedder() {
        let m = names(&["nomic-embed-text:latest", "qwen4:latest", "llama3.1:70b"]);
        assert_eq!(enricher("qwen4:latest", "").pick_chat(&m).unwrap(), "qwen4:latest");
        assert_eq!(enricher("llama3.1:8b", "").pick_chat(&m).unwrap(), "llama3.1:70b");
        // Never falls back to an embedding model for chat.
        assert_eq!(enricher("mistral", "").pick_chat(&m).unwrap(), "qwen4:latest");
        assert_eq!(enricher("x", "").pick_chat(&names(&["nomic-embed-text"])), None);
    }

    #[test]
    fn embed_matches_untagged_name_or_any_embedder() {
        let m = names(&["qwen4:latest", "nomic-embed-text:latest"]);
        assert_eq!(
            enricher("", "nomic-embed-text").pick_embed(&m).unwrap(),
            "nomic-embed-text:latest"
        );
        assert_eq!(
            enricher("", "other").pick_embed(&m).unwrap(),
            "nomic-embed-text:latest"
        );
        assert_eq!(enricher("", "x").pick_embed(&names(&["qwen4:latest"])), None);
    }

    #[test]
    fn host_trailing_slash_is_trimmed() {
        let e = Enricher::new(&Settings {
            ollama_host: "http://h:1/".into(),
            ..Default::default()
        });
        assert_eq!(e.base_url, "http://h:1");
    }
}
