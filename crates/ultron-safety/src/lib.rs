//! Risk rules, confirmations and the kill switch.

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-safety";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-safety");
    }
}
