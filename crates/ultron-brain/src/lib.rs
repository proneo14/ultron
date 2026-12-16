//! LLM providers, prompts and the planner loop.
//!
//! - [`LlmProvider`]: chat with a model ([`OllamaProvider`], or [`ScriptedProvider`] in tests).
//! - [`prompt`]: system and user prompts built from the request, the UI tree and history.
//! - [`parse_instant`]: model-free handling of "open X", "volume up", "stop" and the like.
//! - [`Planner`]: validated plans with retries, and the plan / execute / observe loop.

pub mod error;
pub mod instant;
pub mod ollama;
pub mod planner;
pub mod prompt;
pub mod provider;

pub use error::{BrainError, PlanError};
pub use instant::{parse_instant, InstantAction, MediaKey, VolumeChange};
pub use ollama::OllamaProvider;
pub use planner::{validate_plan, CancelFlag, Executor, Planner, RunReport, RunStatus};
pub use prompt::{build_messages, HistoryEntry, PlanContext, StepOutcome};
pub use provider::{Image, LlmProvider, Message, RecordedCall, Role, ScriptedProvider};

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-brain";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-brain");
    }
}
