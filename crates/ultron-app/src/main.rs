//! Ultron entry point. The app shell arrives in M11; for now this only
//! confirms that every crate links.

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let crates = [
        ultron_core::CRATE,
        ultron_stt::CRATE,
        ultron_ui::CRATE,
        ultron_input::CRATE,
        ultron_capture::CRATE,
        ultron_brain::CRATE,
        ultron_safety::CRATE,
    ];
    tracing::info!(?crates, "ultron {} (app shell not built yet)", env!("CARGO_PKG_VERSION"));
    Ok(())
}
