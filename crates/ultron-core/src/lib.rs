//! Shared types, command grammar and config for Ultron.

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-core";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-core");
    }
}
