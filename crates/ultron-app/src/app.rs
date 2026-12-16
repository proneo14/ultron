//! Startup shared by the `ultron` CLI and the `ultron-tray` app: finding the
//! config and model folder, logging, and building the pipeline.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use ultron_brain::{OllamaProvider, Planner};
use ultron_core::Config;
use ultron_safety::{ActionLog, KillSwitch};

use crate::pipeline::Pipeline;
use crate::ui::UserIo;
use crate::worker::{Worker, WorkerOptions};

/// Folders to look in for relative paths: the working directory, then the
/// executable's folder and its parents (so `target\release\ultron-tray.exe`
/// finds `ultron.toml` and `models\` at the repo root when double-clicked).
pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        dirs.extend(exe.ancestors().skip(1).take(4).map(Path::to_path_buf));
    }
    dirs
}

/// Resolve a relative path against [`search_dirs`]; the first that exists wins.
pub fn resolve(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    search_dirs().into_iter().map(|d| d.join(path)).find(|p| p.exists()).unwrap_or_else(|| path.to_path_buf())
}

/// Load the config (missing file = defaults) and resolve its relative paths.
pub fn load_config(path: &Path) -> anyhow::Result<Config> {
    let path = resolve(path);
    let mut cfg = Config::load(&path).with_context(|| format!("loading {}", path.display()))?;
    cfg.stt.model_dir = resolve(&cfg.stt.model_dir);
    tracing::info!(config = %path.display(), models = %cfg.stt.model_dir.display(), "config loaded");
    Ok(cfg)
}

/// `%LOCALAPPDATA%\ultron\logs\ultron.log`.
pub fn log_file_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("ultron").join("logs").join("ultron.log"))
}

const LOG_FILTER: &str = "warn,ultron_app=info,ultron_brain=info,ultron_stt=info,ultron_safety=info";

/// Log to `ultron.log` (for the tray app, which has no console). `RUST_LOG` overrides the filter.
pub fn init_file_logging() -> Option<PathBuf> {
    let path = log_file_path()?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok()?;
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(LOG_FILTER));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(file))
        .init();
    Some(path)
}

/// Log to stderr (CLI).
pub fn init_console_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
}

/// Build the pipeline: worker thread on the real desktop plus the Ollama planner.
pub fn build_pipeline(cfg: &Config, dry_run: bool, io: Arc<dyn UserIo>, kill: KillSwitch) -> anyhow::Result<Pipeline> {
    let opts = WorkerOptions {
        dry_run: dry_run || cfg.safety.dry_run,
        log: ActionLog::open_default().ok(),
        ..WorkerOptions::default()
    };
    let (max_nodes, max_width) = (cfg.limits.max_ui_nodes, cfg.limits.screenshot_max_width);
    #[cfg(windows)]
    let make = move || -> Result<Box<dyn crate::desktop::Desktop>, String> {
        Ok(Box::new(crate::win_desktop::WinDesktop::new(max_nodes, max_width)?))
    };
    #[cfg(not(windows))]
    let make = move || -> Result<Box<dyn crate::desktop::Desktop>, String> {
        let _ = (max_nodes, max_width);
        Err("Ultron only drives Windows desktops".into())
    };
    let worker = Worker::spawn(make, opts, io.clone(), kill.clone()).context("starting desktop worker")?;
    let planner = Planner::new(Arc::new(OllamaProvider::planner(&cfg.llm)?)).with_context_tokens(cfg.llm.num_ctx);
    Ok(Pipeline { worker, planner, io, kill, max_steps: cfg.limits.max_steps })
}

/// Run the tray app until Quit.
#[cfg(windows)]
pub fn run_tray(cfg: &Config, dry_run: bool) -> anyhow::Result<()> {
    let dry_run = dry_run || cfg.safety.dry_run;
    let kill = KillSwitch::new();
    let io: Arc<dyn UserIo> = Arc::new(crate::gui::GuiIo);
    let pipeline = build_pipeline(cfg, dry_run, io, kill.clone())?;
    let (model_dir, threads) = (cfg.stt.model_dir.clone(), cfg.stt.threads);
    let make_ears = move || -> Box<dyn crate::ears::Ears> {
        match crate::ears::SttEars::new(&model_dir, threads) {
            Ok(e) => Box::new(e),
            Err(e) => {
                tracing::error!("speech unavailable: {e}");
                Box::new(crate::ears::NoEars(e))
            }
        }
    };
    tracing::info!(dry_run, "tray app starting");
    crate::gui::run(pipeline, make_ears, kill, dry_run, cfg.hotkey.kill_double_press_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_paths_are_kept() {
        let p = std::env::temp_dir();
        assert_eq!(resolve(&p), p);
    }

    #[test]
    fn missing_relative_path_is_returned_unchanged() {
        let p = Path::new("definitely-not-here/ultron.toml");
        assert_eq!(resolve(p), p.to_path_buf());
    }

    #[test]
    fn existing_relative_path_resolves_against_a_search_dir() {
        // Cargo.toml exists next to this crate when tests run from the crate dir.
        let r = resolve(Path::new("Cargo.toml"));
        assert!(r.exists(), "{}", r.display());
    }
}
