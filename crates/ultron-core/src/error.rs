//! Error types shared across Ultron crates.

use thiserror::Error;

/// Why model output could not be turned into a plan.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseError {
    #[error("no JSON object or array found in model output")]
    NoJson,
    #[error("invalid JSON: {0}")]
    InvalidJson(String),
    #[error("unexpected plan shape: {0}")]
    Shape(String),
    #[error("plan has no steps")]
    Empty,
    #[error("step {index}: unknown command {name:?}")]
    UnknownCommand { index: usize, name: String },
    #[error("step {index}: {reason}")]
    Step { index: usize, reason: String },
}

/// Why the config file could not be loaded.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("reading {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("parsing {path}: {message}")]
    Parse { path: String, message: String },
    #[error("invalid config: {0}")]
    Invalid(String),
}
