//! Windows UI Automation: read and act on element trees.
//!
//! [`tree`] is the platform-independent model (pruning, ids, JSON and prompt
//! text). The Windows reader lives in `win` and only builds on Windows.

pub mod act;
pub mod tree;
#[cfg(windows)]
pub mod win;

pub use act::{scroll_steps, Activation, Step};
pub use tree::{prune, Bounds, RawNode, UiNode, UiTree};
#[cfg(windows)]
pub use win::{Snapshot, UiReader};

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-ui";

/// UI Automation failures.
#[derive(Debug, thiserror::Error)]
pub enum UiError {
    #[error("UI Automation: {0}")]
    Automation(String),
    #[error("window not found: {0}")]
    NoWindow(String),
    #[error("element not found: {0}")]
    NoElement(String),
    #[error("not supported: {0}")]
    Unsupported(String),
    #[error("refused: {0}")]
    Refused(String),
}
