//! Synthetic mouse and keyboard input, app launch, window focus.

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-input";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-input");
    }
}
