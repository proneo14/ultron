//! Screen capture, downscaling and change detection.

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-capture";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-capture");
    }
}
