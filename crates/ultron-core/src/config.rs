//! `ultron.toml` loading. Every field has a default, so a missing file or a
//! partial file is fine.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ConfigError;

/// Top-level config.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub hotkey: HotkeyConfig,
    pub llm: LlmConfig,
    pub limits: LimitsConfig,
    pub stt: SttConfig,
    pub safety: SafetyConfig,
}

/// Push-to-talk and kill-switch keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HotkeyConfig {
    /// Hold to talk, e.g. `ctrl+space`.
    pub push_to_talk: String,
    /// Press twice quickly to stop a run.
    pub kill: String,
    /// Window for the double press, in ms.
    pub kill_double_press_ms: u64,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self { push_to_talk: "ctrl+space".into(), kill: "esc".into(), kill_double_press_ms: 500 }
    }
}

/// Which LLM provider and models to use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LlmConfig {
    /// `ollama` for now; other providers come later.
    pub provider: String,
    pub base_url: String,
    /// Vision model that writes plans.
    pub planner_model: String,
    /// Small text model for quick choices.
    pub decider_model: String,
    /// Ollama keep_alive; `-1` keeps the model loaded.
    pub keep_alive: String,
    pub num_ctx: u32,
    pub temperature: f32,
    pub timeout_secs: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: "ollama".into(),
            base_url: "http://127.0.0.1:11434".into(),
            planner_model: "gemma4:12b".into(),
            decider_model: "gemma4:e4b".into(),
            keep_alive: "-1".into(),
            num_ctx: 16384,
            temperature: 0.0,
            timeout_secs: 60,
        }
    }
}

/// Bounds on a single run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LimitsConfig {
    /// Most planner round trips per request.
    pub max_steps: u32,
    /// Most UI Automation nodes sent to the model.
    pub max_ui_nodes: usize,
    /// Screenshots are downscaled to at most this width.
    pub screenshot_max_width: u32,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self { max_steps: 15, max_ui_nodes: 300, screenshot_max_width: 1280 }
    }
}

/// Speech-to-text settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SttConfig {
    /// Folder holding the ONNX model files.
    pub model_dir: PathBuf,
    pub sample_rate: u32,
    pub threads: u32,
}

impl Default for SttConfig {
    fn default() -> Self {
        Self { model_dir: PathBuf::from("models"), sample_rate: 16_000, threads: 4 }
    }
}

/// Safety gate settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SafetyConfig {
    /// Ask before sends, deletes, payments and similar.
    pub confirm_risky: bool,
    /// Print plans instead of executing them.
    pub dry_run: bool,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self { confirm_risky: true, dry_run: false }
    }
}

impl Config {
    /// Parse config from TOML text.
    pub fn from_toml(text: &str, origin: &str) -> Result<Self, ConfigError> {
        let cfg: Config = toml::from_str(text)
            .map_err(|e| ConfigError::Parse { path: origin.to_owned(), message: e.to_string() })?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Load from `path`; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_toml(&text, &path.display().to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ConfigError::Read { path: path.display().to_string(), source }),
        }
    }

    /// Reject values that would make Ultron misbehave.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let bad = |m: &str| Err(ConfigError::Invalid(m.to_owned()));
        if self.llm.provider != "ollama" {
            return bad("llm.provider: only \"ollama\" is supported so far");
        }
        if !(self.llm.base_url.starts_with("http://") || self.llm.base_url.starts_with("https://")) {
            return bad("llm.base_url must start with http:// or https://");
        }
        if self.llm.planner_model.trim().is_empty() {
            return bad("llm.planner_model is empty");
        }
        if !(0.0..=2.0).contains(&self.llm.temperature) {
            return bad("llm.temperature must be between 0 and 2");
        }
        if self.llm.num_ctx < 1024 {
            return bad("llm.num_ctx must be at least 1024");
        }
        if self.limits.max_steps == 0 || self.limits.max_steps > 100 {
            return bad("limits.max_steps must be 1..=100");
        }
        if self.limits.max_ui_nodes == 0 {
            return bad("limits.max_ui_nodes must be > 0");
        }
        if self.limits.screenshot_max_width < 320 {
            return bad("limits.screenshot_max_width must be at least 320");
        }
        if self.hotkey.push_to_talk.trim().is_empty() {
            return bad("hotkey.push_to_talk is empty");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        assert_eq!(Config::from_toml("", "test").expect("parse"), Config::default());
    }

    #[test]
    fn defaults_are_valid() {
        Config::default().validate().expect("defaults valid");
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let cfg = Config::from_toml("[llm]\nplanner_model = \"gemma4:12b\"\n", "test").expect("parse");
        assert_eq!(cfg.llm.planner_model, "gemma4:12b");
        assert_eq!(cfg.llm.num_ctx, 16384);
        assert_eq!(cfg.limits, LimitsConfig::default());
    }

    #[test]
    fn unknown_keys_are_errors() {
        let err = Config::from_toml("[llm]\nplaner_model = \"x\"\n", "test");
        assert!(matches!(err, Err(ConfigError::Parse { .. })));
    }

    #[test]
    fn invalid_values_are_errors() {
        for text in [
            "[llm]\nprovider = \"openai\"",
            "[llm]\nbase_url = \"127.0.0.1:11434\"",
            "[llm]\ntemperature = 5.0",
            "[limits]\nmax_steps = 0",
            "[limits]\nscreenshot_max_width = 10",
        ] {
            assert!(matches!(Config::from_toml(text, "test"), Err(ConfigError::Invalid(_))), "{text}");
        }
    }

    #[test]
    fn missing_file_gives_defaults() {
        let cfg = Config::load(Path::new("definitely/not/here/ultron.toml")).expect("load");
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn round_trips_through_toml() {
        let mut cfg = Config::default();
        cfg.safety.dry_run = true;
        cfg.stt.threads = 2;
        let text = toml::to_string(&cfg).expect("serialize");
        assert_eq!(Config::from_toml(&text, "test").expect("parse"), cfg);
    }
}
