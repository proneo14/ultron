//! LLM providers, prompts and the planner loop.

/// Crate name, used in logs and diagnostics.
pub const CRATE: &str = "ultron-brain";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name() {
        assert_eq!(super::CRATE, "ultron-brain");
    }
}
