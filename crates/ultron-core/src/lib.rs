//! Shared types, command grammar and config for Ultron.

pub mod command;
pub mod config;
pub mod error;

pub use command::{parse_plan, Command, Plan, ScrollDir};
pub use config::Config;
pub use error::{ConfigError, ParseError};

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-core";
