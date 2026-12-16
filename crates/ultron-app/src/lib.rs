//! Ultron desktop app: the request pipeline and its Windows front end.
//!
//! - [`pipeline`]: one request end to end (instant command or planner run).
//! - [`worker`]: the desktop thread; safety gate, confirmation, action, log.
//! - [`desktop`]: the [`desktop::Desktop`] trait and a fake for tests.
//! - `win_desktop`: the real desktop (Windows only).

pub mod app;
pub mod desktop;
pub mod ears;
#[cfg(windows)]
pub mod gui;
pub mod hotkeys;
pub mod instant;
pub mod pipeline;
pub mod ui;
#[cfg(windows)]
pub mod win_desktop;
pub mod worker;

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-app";
