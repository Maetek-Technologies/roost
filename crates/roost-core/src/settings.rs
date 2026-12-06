use crate::db::Db;
use anyhow::Result;
use serde::{Deserialize, Serialize};

const KEY: &str = "settings";

/// Configuration shared by the app and the CLI, stored in the vault.
///
/// Precedence: built-in defaults < stored values < environment variables.
/// The settings screen edits the stored layer ([`Settings::stored`]); everything
/// that *uses* settings should call [`Settings::effective`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub ollama_host: String,
    pub chat_model: String,
    pub embed_model: String,
    /// Text shorter than this isn't summarized — the text *is* the summary.
    pub min_summary_chars: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ollama_host: "http://localhost:11434".into(),
            chat_model: "llama3.1:8b".into(),
            embed_model: "nomic-embed-text".into(),
            min_summary_chars: 280,
        }
    }
}

/// Env vars that override a stored setting: (variable, field).
pub const ENV_OVERRIDES: &[(&str, &str)] = &[
    ("OLLAMA_HOST", "ollama_host"),
    ("ROOST_CHAT_MODEL", "chat_model"),
    ("ROOST_EMBED_MODEL", "embed_model"),
];

impl Settings {
    /// Defaults overlaid with what's saved in the vault. No env overrides —
    /// this is what the settings screen shows and saves.
    pub fn stored(db: &Db) -> Result<Self> {
        Ok(match db.get_setting(KEY)? {
            // Unknown keys are ignored and missing ones take defaults, so the
            // stored blob survives fields being added or removed.
            Some(json) => serde_json::from_str(&json).unwrap_or_default(),
            None => Self::default(),
        })
    }

    /// What roost actually runs with: stored settings plus env overrides.
    pub fn effective(db: &Db) -> Result<Self> {
        Ok(Self::stored(db)?.with_env(|k| std::env::var(k).ok()))
    }

    fn with_env(mut self, var: impl Fn(&str) -> Option<String>) -> Self {
        let nonempty = |k: &str| var(k).filter(|v| !v.trim().is_empty());
        if let Some(v) = nonempty("OLLAMA_HOST") {
            self.ollama_host = v;
        }
        if let Some(v) = nonempty("ROOST_CHAT_MODEL") {
            self.chat_model = v;
        }
        if let Some(v) = nonempty("ROOST_EMBED_MODEL") {
            self.embed_model = v;
        }
        self
    }

    pub fn save(&self, db: &Db) -> Result<()> {
        db.set_setting(KEY, &serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_when_nothing_stored() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(Settings::stored(&db).unwrap(), Settings::default());
    }

    #[test]
    fn save_and_reload() {
        let db = Db::open_in_memory().unwrap();
        let s = Settings {
            chat_model: "qwen4:latest".into(),
            ..Default::default()
        };
        s.save(&db).unwrap();
        assert_eq!(Settings::stored(&db).unwrap(), s);
    }

    #[test]
    fn missing_fields_take_defaults() {
        let db = Db::open_in_memory().unwrap();
        db.set_setting(KEY, r#"{"chat_model":"x","retired_field":1}"#)
            .unwrap();
        let s = Settings::stored(&db).unwrap();
        assert_eq!(s.chat_model, "x");
        assert_eq!(s.ollama_host, Settings::default().ollama_host);
    }

    #[test]
    fn env_overrides_stored_but_blank_env_does_not() {
        let s = Settings {
            chat_model: "stored".into(),
            ..Default::default()
        }
        .with_env(|k| match k {
            "ROOST_CHAT_MODEL" => Some("from-env".into()),
            "OLLAMA_HOST" => Some("  ".into()),
            _ => None,
        });
        assert_eq!(s.chat_model, "from-env");
        assert_eq!(s.ollama_host, Settings::default().ollama_host);
    }
}
