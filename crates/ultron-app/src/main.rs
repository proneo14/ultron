//! `ultron` command line.
//!
//! ```text
//! ultron                                    tray app in this terminal (ultron-tray.exe runs it without one)
//! ultron --text "open notepad and type hi"  one request from the terminal
//!        --dry-run                          print what would happen, do nothing
//!        --yes | --no                       answer confirmations automatically
//!        --delay 3                          wait N seconds first (switch to the target window)
//!        --config ultron.toml               config file (default: ./ultron.toml)
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{bail, Context};
use ultron_app::app::{build_pipeline, load_config};
use ultron_app::ui::{ConsoleIo, UserIo};
use ultron_safety::KillSwitch;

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

fn main() -> anyhow::Result<()> {
    ultron_app::app::init_console_logging();
    let args = parse_args()?;
    let cfg = load_config(&args.config)?;

    let Some(text) = args.text else {
        #[cfg(windows)]
        return ultron_app::app::run_tray(&cfg, args.dry_run);
        #[cfg(not(windows))]
        bail!("the tray app only runs on Windows; use --text");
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
