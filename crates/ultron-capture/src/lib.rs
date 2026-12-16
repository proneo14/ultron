//! Screen capture, downscaling and change detection.
//!
//! - [`capture`] grabs the primary monitor, a given monitor or one window
//!   (Windows.Graphics.Capture, with a GDI fallback) as an RGBA [`Frame`] in
//!   physical pixels, with its screen origin and DPI scale.
//! - [`Frame::downscale`] shrinks it to at most `max_width` pixels wide and
//!   returns a [`Screenshot`] whose [`Mapping`] converts screenshot pixel
//!   coordinates back to screen coordinates (and the other way round).
//! - [`Screenshot::to_jpeg`], [`Screenshot::to_png`] and [`to_base64`] encode
//!   it for the LLM.
//! - [`ChangeDetector`] / [`Signature`] give a cheap tile-based frame diff.
//!
//! Everything except [`capture`] and [`monitors`] is pure and works on any
//! platform.

mod diff;
mod encode;
mod frame;
#[cfg(windows)]
mod win;

pub use diff::{ChangeDetector, ChangeReport, DiffConfig, Signature};
pub use encode::{encode_jpeg, encode_png, to_base64, DEFAULT_JPEG_QUALITY};
pub use frame::{Backend, Frame, Mapping, MonitorInfo, Screenshot, Target, DEFAULT_MAX_WIDTH};

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-capture";

/// Errors from capturing, scaling or encoding.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    /// Screen capture is only implemented on Windows.
    #[error("screen capture is not supported on this platform")]
    Unsupported,
    /// The requested monitor index does not exist.
    #[error("no monitor with index {0}")]
    NoSuchMonitor(usize),
    /// The window handle is not a valid window.
    #[error("invalid window handle {0:#x}")]
    InvalidWindow(isize),
    /// The target has an empty area (e.g. a minimised window).
    #[error("capture target has an empty area ({0}x{1})")]
    EmptyArea(i32, i32),
    /// Windows.Graphics.Capture did not deliver a frame in time.
    #[error("timed out waiting for a capture frame")]
    Timeout,
    /// A Win32 / WinRT call failed.
    #[error("{context}: {message}")]
    Os {
        /// What we were doing.
        context: &'static str,
        /// The OS error text.
        message: String,
    },
    /// Image encoding failed.
    #[error("image encoding failed: {0}")]
    Encode(#[from] image::ImageError),
    /// Invalid argument (e.g. zero-sized mapping).
    #[error("invalid argument: {0}")]
    InvalidArgument(&'static str),
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, CaptureError>;

/// Capture `target` with the chosen `backend`.
///
/// With [`Backend::Auto`] Windows.Graphics.Capture is tried first and GDI is
/// used if it fails. The first call makes the process per-monitor DPI aware
/// (v2) so that all coordinates are physical pixels.
pub fn capture(target: Target, backend: Backend) -> Result<Frame> {
    #[cfg(windows)]
    {
        win::capture(target, backend)
    }
    #[cfg(not(windows))]
    {
        let _ = (target, backend);
        Err(CaptureError::Unsupported)
    }
}

/// List the monitors, in enumeration order (the index used by
/// [`Target::Monitor`]).
pub fn monitors() -> Result<Vec<MonitorInfo>> {
    #[cfg(windows)]
    {
        win::monitors()
    }
    #[cfg(not(windows))]
    {
        Err(CaptureError::Unsupported)
    }
}

/// Make the process per-monitor DPI aware (v2), once. Called automatically by
/// [`capture`] and [`monitors`]; harmless if awareness was already set.
pub fn enable_dpi_awareness() {
    #[cfg(windows)]
    win::enable_dpi_awareness();
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-capture");
    }
}
