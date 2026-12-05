use serde::{Deserialize, Serialize};

/// Talks to a local Ollama instance. Everything degrades gracefully:
/// if Ollama is unreachable, enrichment silently returns `None`.
///
/// Model resolution: the configured models are preferred, but if they aren't
/// present we fall back to whatever the local Ollama actually has — the first
/// model for chat, and any model with "embed" in its name for embeddings.
pub struct Enricher {
    client: reqwest::Client,
    base_url: String,
    chat_model: String,
    embed_model: String,
}

impl Default for Enricher {
    fn default() -> Self {
        Self::new()
    }
}

impl Enricher {
    pub fn new() -> Self {
        Self {
            // Fail fast if Ollama isn't listening, but give a local 8B model
            // room to generate.
            client: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(3))
                .timeout(std::time::Duration::from_secs(120))
                .build()
                .unwrap_or_default(),
            base_url: std::env::var("OLLAMA_HOST")
                .unwrap_or_else(|_| "http://localhost:11434".to_string()),
            chat_model: std::env::var("ROOST_CHAT_MODEL")
                .unwrap_or_else(|_| "llama3.1:8b".to_string()),
            embed_model: std::env::var("ROOST_EMBED_MODEL")
                .unwrap_or_else(|_| "nomic-embed-text".to_string()),
        }
    }

    /// A two-sentence summary of the given text.
    pub async fn summarize(&self, text: &str) -> Option<String> {
        let model = self.resolve_chat().await?;
        let prompt = format!(
            "Summarize the following in at most two sentences. \
             Be concrete; no preamble.\n\n{}\n",
            truncate(text, 6000)
        );
        self.chat(&model, &prompt).await
    }

    /// 3-6 short tags as a JSON array, e.g. ["rust", "sqlite", "srs"].
    pub async fn tags(&self, text: &str) -> Option<Vec<String>> {
        let model = self.resolve_chat().await?;
        let prompt = format!(
            "Give 3 to 6 short lowercase tags for the following text, \
             as a bare JSON array of strings. No commentary.\n\n{}\n",
            truncate(text, 4000)
        );
        let raw = self.chat(&model, &prompt).await?;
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
    pub async fn embed(&self, text: &str) -> Option<Vec<f32>> {
        let model = self.resolve_embed().await?;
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
            model: &model,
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

    /// Preferred chat model if installed; otherwise the family prefix;
    /// otherwise whatever is installed first.
    async fn resolve_chat(&self) -> Option<String> {
        let models = self.models().await?;
        let family = self.chat_model.split(':').next().unwrap_or("");
        models
            .iter()
            .find(|m| **m == self.chat_model)
            .or_else(|| models.iter().find(|m| m.starts_with(family)))
            .or_else(|| models.first())
            .cloned()
    }

    /// Any locally installed model that looks like an embedder.
    async fn resolve_embed(&self) -> Option<String> {
        let models = self.models().await?;
        models
            .iter()
            .find(|m| **m == self.embed_model)
            .or_else(|| {
                models
                    .iter()
                    .find(|m| m.to_lowercase().contains("embed"))
            })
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