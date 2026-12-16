//! One spoken (or typed) request, end to end: instant command or planner run.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ultron_brain::{parse_instant, Planner, RunReport, RunStatus, StepOutcome};
use ultron_core::Command;
use ultron_safety::KillSwitch;

use crate::instant::{steps, Step};
use crate::ui::UserIo;
use crate::worker::{Worker, WorkerExecutor};

/// How a request ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Handled without the model; one line per step.
    Instant(Vec<String>),
    /// Handled by the planner.
    Planned(RunReport),
    /// The request was empty or the planner failed outright.
    Error(String),
}

impl Outcome {
    /// One line for the overlay or terminal.
    pub fn summary(&self) -> String {
        match self {
            Outcome::Instant(lines) => lines.join("; "),
            Outcome::Planned(r) => match &r.status {
                RunStatus::Done => format!("done in {} round(s), {} step(s)", r.rounds, r.history.len()),
                RunStatus::StepLimit => format!("stopped after {} rounds without finishing", r.rounds),
                RunStatus::Cancelled => "stopped".into(),
                RunStatus::Refused(why) => format!("refused: {why}"),
                RunStatus::Failed(why) => format!("failed: {why}"),
            },
            Outcome::Error(e) => format!("error: {e}"),
        }
    }
}

/// Everything needed to handle requests.
pub struct Pipeline {
    pub worker: Worker,
    pub planner: Planner,
    pub io: Arc<dyn UserIo>,
    pub kill: KillSwitch,
    pub max_steps: u32,
}

impl Pipeline {
    /// Handle one request. Resets the kill switch first.
    pub async fn handle(&self, text: &str) -> Outcome {
        let text = text.trim();
        if text.is_empty() {
            return Outcome::Error("I didn't catch that".into());
        }
        self.kill.reset();
        if let Some(action) = parse_instant(text) {
            self.io.status(&action.describe());
            return Outcome::Instant(self.run_instant(text, &steps(&action)).await);
        }
        self.io.status("Planning…");
        let cancel = self.planner.cancel_flag();
        cancel.store(false, Ordering::SeqCst);
        let bridge = bridge_kill(self.kill.clone(), cancel.clone());
        let mut executor = WorkerExecutor { worker: self.worker.clone(), request: text.to_owned() };
        let result = self.planner.run(text, &mut executor, self.max_steps).await;
        match &result {
            Ok(r) => tracing::info!(status = ?r.status, rounds = r.rounds, steps = r.history.len(), "planner run"),
            Err(e) => tracing::warn!("planner error: {e}"),
        }
        bridge.store(true, Ordering::SeqCst);
        match result {
            Ok(report) => Outcome::Planned(report),
            Err(e) => Outcome::Error(e.to_string()),
        }
    }

    async fn run_instant(&self, request: &str, steps: &[Step]) -> Vec<String> {
        let mut lines = Vec::new();
        // Read the window first so key presses are checked against it, not a stale one.
        if steps.iter().any(|s| matches!(s, Step::Press(_))) {
            if let Err(e) = self.worker.observe().await {
                tracing::warn!("observe before instant command: {e}");
            }
        }
        let mut focused: Option<(String, String)> = None; // (spoken app, process name)
        for step in steps {
            if self.kill.is_triggered() {
                lines.push("stopped".into());
                break;
            }
            let line = match step {
                Step::Launch(app) => self.worker.launch(app).await.unwrap_or_else(|e| format!("couldn't open {app}: {e}")),
                Step::Focus(app) => match self.worker.focus_app(app).await {
                    Ok(s) => {
                        // The foreground window changed; re-read it for the presses that follow.
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        let process = match self.worker.observe().await {
                            Ok(ctx) => ctx.process_name.unwrap_or_default(),
                            Err(_) => String::new(),
                        };
                        focused = Some((app.clone(), process));
                        s
                    }
                    Err(e) => {
                        lines.push(format!("couldn't switch to {app}: {e}"));
                        break;
                    }
                },
                Step::Press(keys) => {
                    // "close gmail" matched a browser by its active tab: close the tab only.
                    let keys = match (&focused, keys.as_str()) {
                        (Some((app, process)), "alt+f4") => crate::instant::close_keys(app, process).to_owned(),
                        _ => keys.clone(),
                    };
                    match self.worker.execute(request, &Command::Press { keys: keys.clone() }).await {
                        StepOutcome::Ok(note) if note.starts_with("dry run") => format!("would press {keys}"),
                        StepOutcome::Ok(_) => format!("pressed {keys}"),
                        StepOutcome::Failed(e) => format!("{keys} failed: {e}"),
                        StepOutcome::Refused(e) => {
                            lines.push(format!("{keys} refused: {e}"));
                            break;
                        }
                    }
                }
                Step::Kill => {
                    self.kill.trigger();
                    "stopped".into()
                }
            };
            lines.push(line);
        }
        // Collapse runs of identical lines ("pressed volumeup" x5).
        let mut out: Vec<(String, usize)> = Vec::new();
        for l in lines {
            match out.last_mut() {
                Some((last, n)) if *last == l => *n += 1,
                _ => out.push((l, 1)),
            }
        }
        out.into_iter().map(|(l, n)| if n > 1 { format!("{l} x{n}") } else { l }).collect()
    }
}

/// Copy the kill switch into the planner's cancel flag until the returned flag is set.
fn bridge_kill(kill: KillSwitch, cancel: Arc<AtomicBool>) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    std::thread::spawn(move || {
        while !stop2.load(Ordering::SeqCst) {
            if kill.is_triggered() {
                cancel.store(true, Ordering::SeqCst);
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    });
    stop
}
