//! `ultron-tray`: the tray app with no console window. Double-click it, pin it,
//! or put a shortcut in the Startup folder. Logs go to
//! `%LOCALAPPDATA%\ultron\logs\ultron.log` (tray menu: Open log).
//!
//! Optional arguments: `--dry-run`, `--config <path>`.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    let log = ultron_app::app::init_file_logging();
    let mut dry_run = false;
    let mut config = std::path::PathBuf::from("ultron.toml");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dry-run" | "-n" => dry_run = true,
            "--config" | "-c" => {
                if let Some(p) = args.next() {
                    config = p.into();
                }
            }
            other => tracing::warn!("ignoring unknown argument {other:?}"),
        }
    }
    let result = ultron_app::app::load_config(&config).and_then(|cfg| ultron_app::app::run_tray(&cfg, dry_run));
    if let Err(e) = result {
        tracing::error!("ultron-tray failed: {e:#}");
        let where_ = log.map(|p| format!("\n\nDetails: {}", p.display())).unwrap_or_default();
        ultron_app::gui::error_box(&format!("Ultron couldn't start: {e:#}{where_}"));
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ultron-tray only runs on Windows");
}
