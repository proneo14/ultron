//! LLM providers, prompts and the planner loop.
//!
//! - [`LlmProvider`]: chat with a model ([`OllamaProvider`], or [`ScriptedProvider`] in tests).
//! - [`prompt`]: system and user prompts built from the request, the UI tree and history.
//! - [`Planner`]: validated plans with retries, and the plan / execute / observe loop.

pub mod error;
pub mod ollama;
pub mod planner;
pub mod prompt;
pub mod provider;

pub use error::{BrainError, PlanError};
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
