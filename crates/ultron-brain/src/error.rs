//! Errors from LLM providers and the planner.

use thiserror::Error;
use ultron_core::ParseError;

/// Why a model call or a planning run failed.
#[derive(Debug, Error)]
pub enum BrainError {
    /// Nothing is listening at the provider URL (Ollama not running?).
    #[error("cannot reach the LLM server at {url}: {message} (is Ollama running?)")]
    Connection { url: String, message: String },
    /// The provider does not have the requested model.
    #[error("model {model:?} not found on the LLM server ({message}); pull it with `ollama pull {model}`")]
    ModelNotFound { model: String, message: String },
    /// The request took longer than the configured timeout.
    #[error("the LLM did not answer within {secs} s")]
    Timeout { secs: u64 },
    /// The server answered with an error status or an error body.
    #[error("LLM server error (HTTP {status}): {message}")]
    Server { status: u16, message: String },
    /// The response could not be understood at all.
    #[error("unexpected LLM response: {0}")]
    BadResponse(String),
    /// The model never produced a usable plan, even after retries.
    #[error("no valid plan after {attempts} attempts: {last}")]
    InvalidPlan { attempts: u32, last: String, raw: String },
    /// The user stopped the run.
    #[error("cancelled")]
    Cancelled,
    /// A scripted test provider ran out of answers.
    #[error("scripted provider has no more responses")]
    ScriptExhausted,
    /// The executor could not read the screen.
    #[error("observing the screen failed: {0}")]
    Observe(String),
}

/// Why a plan was rejected before it reached the executor.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PlanError {
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error("step {index}: element id {id:?} is not in the UI tree")]
    UnknownElement { index: usize, id: String },
    #[error("step {index}: click_xy is only allowed when a screenshot is attached")]
    NoScreenshot { index: usize },
}
