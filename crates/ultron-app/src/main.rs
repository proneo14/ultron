//! `ultron` command line.
//!
//! ```text
//! ultron                                    tray app: hold Ctrl+Space and speak
//! ultron --text "open notepad and type hi"  one request from the terminal
//!        --dry-run                          print what would happen, do nothing
//!        --yes | --no                       answer confirmations automatically
//!        --delay 3                          wait N seconds first (switch to the target window)
//!        --config ultron.toml               config file (default: ./ultron.toml)
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{bail, Context};
use ultron_app::pipeline::Pipeline;
use ultron_app::ui::{ConsoleIo, UserIo};
use ultron_app::worker::{Worker, WorkerOptions};
use ultron_brain::{OllamaProvider, Planner};
use ultron_core::Config;
use ultron_safety::{ActionLog, KillSwitch};

struct Args {
    text: Option<String>,
    dry_run: bool,
    auto_answer: Option<bool>,
    delay: u64,
    config: PathBuf,
}

fn parse_args() -> anyhow::Result<Args> {
    let mut args = Args { text: None, dry_run: false, auto_answer: None, delay: 0, config: PathBuf::from("ultron.toml") };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--text" | "-t" => args.text = Some(it.next().context("--text needs a value")?),
            "--dry-run" | "-n" => args.dry_run = true,
            "--yes" | "-y" => args.auto_answer = Some(true),
            "--no" => args.auto_answer = Some(false),
            "--delay" => args.delay = it.next().context("--delay needs seconds")?.parse().context("--delay")?,
            "--config" | "-c" => args.config = PathBuf::from(it.next().context("--config needs a path")?),
            "--help" | "-h" => {
                println!("{}", include_str!("main.rs").lines().skip(3).take(8).filter(|l| !l.contains("```")).map(|l| l.trim_start_matches("//! ")).collect::<Vec<_>>().join("\n"));
                std::process::exit(0);
            }
            other => bail!("unknown argument {other:?} (try --help)"),
        }
    }
    Ok(args)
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
    let make = move || -> Result<Box<dyn ultron_app::desktop::Desktop>, String> {
        Ok(Box::new(ultron_app::win_desktop::WinDesktop::new(max_nodes, max_width)?))
    };
    #[cfg(not(windows))]
    let make = move || -> Result<Box<dyn ultron_app::desktop::Desktop>, String> {
        let _ = (max_nodes, max_width);
        Err("Ultron only drives Windows desktops".into())
    };
    let worker = Worker::spawn(make, opts, io.clone(), kill.clone()).context("starting desktop worker")?;
    let planner = Planner::new(Arc::new(OllamaProvider::planner(&cfg.llm)?));
    Ok(Pipeline { worker, planner, io, kill, max_steps: cfg.limits.max_steps })
}

#[cfg(windows)]
fn run_gui(cfg: &Config, dry_run: bool) -> anyhow::Result<()> {
    let kill = KillSwitch::new();
    let io: Arc<dyn UserIo> = Arc::new(ultron_app::gui::GuiIo);
    let pipeline = build_pipeline(cfg, dry_run, io, kill.clone())?;
    let (model_dir, threads) = (cfg.stt.model_dir.clone(), cfg.stt.threads);
    let make_ears = move || -> Box<dyn ultron_app::ears::Ears> {
        match ultron_app::ears::SttEars::new(&model_dir, threads) {
            Ok(e) => Box::new(e),
            Err(e) => Box::new(ultron_app::ears::NoEars(e)),
        }
    };
    ultron_app::gui::run(pipeline, make_ears, kill, dry_run || cfg.safety.dry_run, cfg.hotkey.kill_double_press_ms)
}

#[cfg(not(windows))]
fn run_gui(_cfg: &Config, _dry_run: bool) -> anyhow::Result<()> {
    bail!("the tray app only runs on Windows; use --text")
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    let args = parse_args()?;
    let cfg = Config::load(&args.config).with_context(|| format!("loading {}", args.config.display()))?;

    let Some(text) = args.text else {
        return run_gui(&cfg, args.dry_run);
    };
    if args.delay > 0 {
        eprintln!("switch to the target window; starting in {} s...", args.delay);
        std::thread::sleep(std::time::Duration::from_secs(args.delay));
    }
    let auto_answer = if args.dry_run { args.auto_answer.or(Some(true)) } else { args.auto_answer };
    let io: Arc<dyn UserIo> = Arc::new(ConsoleIo { auto_answer });
    let pipeline = build_pipeline(&cfg, args.dry_run, io.clone(), KillSwitch::new())?;
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let outcome = rt.block_on(pipeline.handle(&text));
    if let ultron_app::pipeline::Outcome::Planned(report) = &outcome {
        for (i, h) in report.history.iter().enumerate() {
            println!("{:>2}. {} -> {:?}", i + 1, serde_json::to_string(&h.command)?, h.outcome);
        }
    }
    io.say(&outcome.summary());
    Ok(())
}
