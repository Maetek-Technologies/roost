use crate::db::Db;
use anyhow::{bail, Result};
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

const KEY: &str = "settings";
const TOKEN_KEY: &str = "extension_token";

/// The secret the browser extension sends to the app's local server.
/// Created on first use; kept out of [`Settings`] so it's never echoed in
/// settings output.
pub fn extension_token(db: &Db) -> Result<String> {
    match db.get_setting(TOKEN_KEY)? {
        Some(t) if !t.is_empty() => Ok(t),
        _ => regenerate_extension_token(db),
    }
}

/// Replace the token; paired extensions must be re-paired.
pub fn regenerate_extension_token(db: &Db) -> Result<String> {
    let mut bytes = [0u8; 20];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    db.set_setting(TOKEN_KEY, &token)?;
    Ok(token)
}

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
    /// Send a daily "N items due" notification.
    pub notify_enabled: bool,
    /// Local time of day for that notification, "HH:MM" (24h).
    pub notify_time: String,
    /// Global shortcut that saves the clipboard, e.g. "Control+Alt+R".
    /// Empty disables it.
    pub hotkey: String,
    /// Cosine similarity (0–1) at which a new capture counts as a duplicate
    /// of something already saved. Related docs score ~0.6–0.75 with
    /// nomic-embed-text; copies of the same page score 0.85+.
    pub dedupe_threshold: f64,
    /// Self-hosted Outline to import from, e.g. "https://outline.example.com".
    /// Empty = not set up. The API key lives in the macOS Keychain.
    pub outline_url: String,
    /// Sync Outline hourly in the background while the app runs.
    pub outline_auto_sync: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ollama_host: "http://localhost:11434".into(),
            chat_model: "llama3.1:8b".into(),
            embed_model: "nomic-embed-text".into(),
            min_summary_chars: 280,
            notify_enabled: true,
            notify_time: "09:00".into(),
            hotkey: "Control+Alt+R".into(),
            dedupe_threshold: 0.85,
            outline_url: String::new(),
            outline_auto_sync: true,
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

    /// Reject values that would break roost. Called by [`Settings::save`].
    pub fn validate(&self) -> Result<()> {
        let host = self.ollama_host.trim();
        if !(host.starts_with("http://") || host.starts_with("https://")) {
            bail!("ollama_host must start with http:// or https://");
        }
        if self.chat_model.trim().is_empty() || self.embed_model.trim().is_empty() {
            bail!("model names can't be empty");
        }
        if self.notify_at().is_none() {
            bail!("notify_time must be HH:MM (24-hour), e.g. 09:00");
        }
        let outline = self.outline_url.trim();
        if !outline.is_empty() && !(outline.starts_with("https://") || outline.starts_with("http://")) {
            bail!("outline_url must start with https://");
        }
        if !(0.5..=1.0).contains(&self.dedupe_threshold) {
            bail!("dedupe_threshold must be between 0.5 and 1.0");
        }
        Ok(())
    }

    /// [`Settings::notify_time`] parsed, if valid.
    pub fn notify_at(&self) -> Option<NaiveTime> {
        NaiveTime::parse_from_str(self.notify_time.trim(), "%H:%M").ok()
    }

    pub fn save(&self, db: &Db) -> Result<()> {
        self.validate()?;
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
    fn validate_rejects_bad_values() {
        let ok = Settings::default();
        assert!(ok.validate().is_ok());
        for bad in [
            Settings { ollama_host: "localhost:11434".into(), ..ok.clone() },
            Settings { chat_model: " ".into(), ..ok.clone() },
            Settings { notify_time: "9am".into(), ..ok.clone() },
            Settings { notify_time: "25:00".into(), ..ok.clone() },
            Settings { dedupe_threshold: 0.2, ..ok.clone() },
            Settings { dedupe_threshold: 1.5, ..ok.clone() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        let db = Db::open_in_memory().unwrap();
        assert!(Settings { notify_time: "x".into(), ..ok.clone() }.save(&db).is_err());
    }

    #[test]
    fn extension_token_is_stable_until_regenerated() {
        let db = Db::open_in_memory().unwrap();
        let t = extension_token(&db).unwrap();
        assert_eq!(t.len(), 40);
        assert_eq!(extension_token(&db).unwrap(), t);
        let t2 = regenerate_extension_token(&db).unwrap();
        assert_ne!(t2, t);
        assert_eq!(extension_token(&db).unwrap(), t2);
    }

    #[test]
    fn notify_at_parses_hh_mm() {
        let s = Settings { notify_time: " 18:30 ".into(), ..Default::default() };
        assert_eq!(s.notify_at(), NaiveTime::from_hms_opt(18, 30, 0));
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
