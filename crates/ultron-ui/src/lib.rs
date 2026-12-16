//! Windows UI Automation: read and act on element trees.

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-ui";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-ui");
    }
}
