//! Errors for input, launch and focus.

use thiserror::Error;

/// Anything that can go wrong in this crate.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum InputError {
    /// A key name in a chord was not recognised.
    #[error("unknown key {0:?}")]
    UnknownKey(String),
    /// The key string was empty or only separators.
    #[error("empty key chord")]
    EmptyChord,
    /// The chord was malformed, e.g. `ctrl++s` or `ctrl+`.
    #[error("malformed key chord {0:?}")]
    BadChord(String),
    /// More keys than a chord or sequence may hold.
    #[error("too many keys: {0}")]
    TooManyKeys(String),
    /// A coordinate or size argument was invalid.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// A Win32 call failed.
    #[error("win32 error in {call}: {message}")]
    Win32 { call: &'static str, message: String },
    /// SendInput injected fewer events than asked (blocked by UIPI or the desktop is locked).
    #[error(
        "SendInput injected {sent} of {expected} events (blocked by UIPI or a locked desktop?)"
    )]
    InputBlocked { sent: u32, expected: u32 },
    /// The window could not be brought to the foreground.
    #[error("could not bring window to the foreground")]
    FocusFailed,
    /// The window handle does not refer to a window.
    #[error("not a window")]
    InvalidWindow,
    /// No app matched the name.
    #[error("no app found matching {0:?}")]
    AppNotFound(String),
    /// The app was found but could not be started.
    #[error("failed to launch {name:?}: {message}")]
    LaunchFailed { name: String, message: String },
    /// This operation needs Windows.
    #[error("not supported on this platform")]
    Unsupported,
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, InputError>;
