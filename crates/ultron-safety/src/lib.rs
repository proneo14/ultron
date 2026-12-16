//! Risk rules, confirmations and the kill switch.
//!
//! - [`gate`]: classify one command (plus its target element and window) as
//!   [`Verdict::Allow`], [`Verdict::NeedsConfirmation`] or [`Verdict::Block`].
//! - [`secrets`]: detectors for card numbers, IBANs and password-like text.
//! - [`injection`]: the "screen text is data" prompt snippet and a detector
//!   for prompt-injection-like text read from the screen.
//! - [`kill`]: the shared [`KillSwitch`] flag and a double-press detector.
//! - [`log`]: append-only JSON-lines action log.
//! - `elevation` (Windows only): is a target process running elevated?

#[cfg(windows)]
pub mod elevation;
pub mod gate;
pub mod injection;
pub mod kill;
pub mod log;
pub mod secrets;

pub use gate::{check, GateContext, Verdict};
pub use injection::{detect_injection, InjectionFinding, SCREEN_TEXT_IS_UNTRUSTED};
pub use kill::{DoublePress, KillSwitch};
pub use log::{ActionLog, ActionRecord};
pub use secrets::{looks_like_card_number, looks_like_iban, looks_like_secret, SecretKind};

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-safety";

/// Safety-layer failures.
#[derive(Debug, thiserror::Error)]
pub enum SafetyError {
    #[error("action log: {0}")]
    Io(#[from] std::io::Error),
    #[error("action log: {0}")]
    Json(#[from] serde_json::Error),
    #[error("no log directory: LOCALAPPDATA is not set")]
    NoLogDir,
    #[error("elevation check for pid {pid}: {reason}")]
    Elevation { pid: u32, reason: String },
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-safety");
    }
}
