//! Microphone capture and on-device speech-to-text.

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-stt";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-stt");
    }
}
