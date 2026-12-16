//! The planner: ask the model for a plan, validate it, retry on bad output,
//! and drive a run of plan / execute / observe rounds.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use ultron_core::{parse_plan, Command, Plan};

use crate::error::{BrainError, PlanError};
use crate::prompt::{build_messages, retry_prompt, HistoryEntry, PlanContext, StepOutcome};
use crate::provider::{Image, LlmProvider, Message};

/// Default number of re-asks after an unusable reply.
pub const DEFAULT_RETRIES: u32 = 2;
/// A run stops after this many failed steps in a row.
pub const MAX_CONSECUTIVE_FAILURES: u32 = 3;

/// Shared stop flag. Set it to `true` to stop a run as soon as possible.
pub type CancelFlag = Arc<AtomicBool>;

/// Runs the plan / execute / observe loop for the app.
#[async_trait]
pub trait Executor: Send {
    /// Read the screen as it is now.
    async fn observe(&mut self) -> Result<PlanContext, BrainError>;
    /// Carry out one command (after the safety gate) and say how it went.
    async fn execute(&mut self, command: &Command) -> StepOutcome;
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    /// The model said `done`.
    Done,
    /// `max_steps` planner rounds passed without `done`.
    StepLimit,
    /// The user stopped it.
    Cancelled,
    /// A step was refused by the safety gate or the user.
    Refused(String),
    /// Too many steps failed in a row.
    Failed(String),
}

/// The result of [`Planner::run`].
#[derive(Debug, Clone, PartialEq)]
pub struct RunReport {
    pub status: RunStatus,
    pub history: Vec<HistoryEntry>,
    /// Planner rounds used.
    pub rounds: u32,
}

/// Turns requests into validated plans using an [`LlmProvider`].
pub struct Planner {
    provider: Arc<dyn LlmProvider>,
    retries: u32,
    cancel: CancelFlag,
    /// Most characters of screen description to send (fits the model's context).
    max_tree_chars: usize,
}

/// Characters of screen description that fit in a `num_ctx`-token window,
/// leaving room for the instructions, history, a screenshot and the reply.
/// UI tree text runs about 3 characters per token; 2.5 keeps a margin.
pub fn tree_budget(num_ctx: u32) -> usize {
    let tokens = (num_ctx as usize).saturating_sub(3_500);
    (tokens * 5 / 2).clamp(2_000, crate::prompt::MAX_TREE_CHARS * 4)
}

fn context_too_long(e: &BrainError) -> bool {
    matches!(e, BrainError::Server { status: 400, message } if message.contains("context length"))
}

impl Planner {
    pub fn new(provider: Arc<dyn LlmProvider>) -> Self {
        Self {
            provider,
            retries: DEFAULT_RETRIES,
            cancel: Arc::new(AtomicBool::new(false)),
            max_tree_chars: crate::prompt::MAX_TREE_CHARS,
        }
    }

    /// Size the screen description for a model context of `num_ctx` tokens.
    pub fn with_context_tokens(mut self, num_ctx: u32) -> Self {
        self.max_tree_chars = tree_budget(num_ctx);
        self
    }

    /// How many times to re-ask after a reply that doesn't parse or validate.
    pub fn with_retries(mut self, retries: u32) -> Self {
        self.retries = retries;
        self
    }

    /// Use a shared stop flag (e.g. the app's kill switch).
    pub fn with_cancel(mut self, cancel: CancelFlag) -> Self {
        self.cancel = cancel;
        self
    }

    pub fn cancel_flag(&self) -> CancelFlag {
        self.cancel.clone()
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Ask for the next plan. Unusable replies are fed back to the model with
    /// the error, up to the retry limit.
    pub async fn next_plan(
        &self,
        request: &str,
        ctx: &PlanContext,
        history: &[HistoryEntry],
    ) -> Result<Plan, BrainError> {
        let mut budget = self.max_tree_chars;
        loop {
            match self.next_plan_within(request, ctx, history, budget).await {
                // The screen didn't fit after all: halve it and try again.
                Err(e) if context_too_long(&e) && budget > 2_000 => {
                    budget /= 2;
                    tracing::warn!(budget, "screen description too long for the model; shrinking it");
                }
                other => return other,
            }
        }
    }

    async fn next_plan_within(
        &self,
        request: &str,
        ctx: &PlanContext,
        history: &[HistoryEntry],
        budget: usize,
    ) -> Result<Plan, BrainError> {
        let shown;
        let ctx_for_prompt = if ctx.tree_text.chars().count() > budget {
            shown = PlanContext { tree_text: crate::prompt::truncate(&ctx.tree_text, budget), ..ctx.clone() };
            &shown
        } else {
            ctx
        };
        let mut messages = build_messages(request, ctx_for_prompt, history);
        let images: Vec<Image> = ctx.screenshot.iter().cloned().collect();
        let attempts = self.retries + 1;
        let mut last = String::new();
        let mut last_raw = String::new();

        for attempt in 1..=attempts {
            if self.cancelled() {
                return Err(BrainError::Cancelled);
            }
            let raw = cancellable(&self.cancel, self.provider.chat(&messages, &images, true)).await?;
            match validate_plan(&raw, ctx) {
                Ok(plan) => {
                    tracing::debug!(attempt, steps = plan.steps.len(), "plan accepted");
                    return Ok(plan);
                }
                Err(e) => {
                    tracing::warn!(attempt, error = %e, "unusable plan from model");
                    last = e.to_string();
                    if attempt < attempts {
                        messages.push(Message::assistant(raw.clone()));
                        messages.push(Message::user(retry_prompt(&last)));
                    }
                    last_raw = raw;
                }
            }
        }
        Err(BrainError::InvalidPlan { attempts, last, raw: last_raw })
    }

    /// Plan, execute and observe until `done`, `max_steps` rounds, a refusal,
    /// repeated failures, or cancellation.
    pub async fn run(
        &self,
        request: &str,
        executor: &mut dyn Executor,
        max_steps: u32,
    ) -> Result<RunReport, BrainError> {
        let mut history: Vec<HistoryEntry> = Vec::new();
        let mut failures = 0u32;
        let report = |status, history, rounds| Ok(RunReport { status, history, rounds });

        for round in 1..=max_steps {
            if self.cancelled() {
                return report(RunStatus::Cancelled, history, round - 1);
            }
            let ctx = cancellable(&self.cancel, executor.observe()).await;
            let ctx = match ctx {
                Err(BrainError::Cancelled) => return report(RunStatus::Cancelled, history, round - 1),
                other => other?,
            };
            let plan = match self.next_plan(request, &ctx, &history).await {
                Err(BrainError::Cancelled) => return report(RunStatus::Cancelled, history, round),
                other => other?,
            };

            for command in plan.steps {
                if command == Command::Done {
                    return report(RunStatus::Done, history, round);
                }
                if self.cancelled() {
                    return report(RunStatus::Cancelled, history, round);
                }
                let outcome = executor.execute(&command).await;
                let entry = HistoryEntry { command, outcome: outcome.clone() };
                history.push(entry);
                match outcome {
                    StepOutcome::Ok(_) => {
                        failures = 0;
                        // A new window is likely in front now: re-read the screen
                        // instead of typing blind into whatever the old plan assumed.
                        if matches!(history.last().map(|h| &h.command), Some(Command::Open { .. })) {
                            break;
                        }
                    }
                    StepOutcome::Refused(why) => return report(RunStatus::Refused(why), history, round),
                    StepOutcome::Failed(why) => {
                        failures += 1;
                        if failures >= MAX_CONSECUTIVE_FAILURES {
                            return report(RunStatus::Failed(why), history, round);
                        }
                        // Drop the rest of this plan; replan from the new screen.
                        break;
                    }
                }
            }
        }
        if self.cancelled() {
            return report(RunStatus::Cancelled, history, max_steps);
        }
        report(RunStatus::StepLimit, history, max_steps)
    }
}

/// Parse model output and check it against what is on screen.
pub fn validate_plan(raw: &str, ctx: &PlanContext) -> Result<Plan, PlanError> {
    let plan = parse_plan(raw)?;
    for (index, cmd) in plan.steps.iter().enumerate() {
        if let Some(id) = cmd.target() {
            if !ctx.element_ids.is_empty() && !ctx.element_ids.iter().any(|e| e == id) {
                return Err(PlanError::UnknownElement { index, id: id.to_owned() });
            }
        }
        if matches!(cmd, Command::ClickXy { .. }) && ctx.screenshot.is_none() {
            return Err(PlanError::NoScreenshot { index });
        }
    }
    Ok(plan)
}

/// Await `fut`, giving up with [`BrainError::Cancelled`] once `flag` is set.
async fn cancellable<T>(
    flag: &AtomicBool,
    fut: impl Future<Output = Result<T, BrainError>>,
) -> Result<T, BrainError> {
    tokio::select! {
        r = fut => r,
        _ = wait_for(flag) => Err(BrainError::Cancelled),
    }
}

async fn wait_for(flag: &AtomicBool) {
    while !flag.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ScriptedProvider;

    fn ctx() -> PlanContext {
        PlanContext {
            window_title: "Untitled - Notepad".into(),
            tree_text: "e0 window\n  e1 edit\n".into(),
            element_ids: vec!["e0".into(), "e1".into()],
            ..Default::default()
        }
    }

    struct FakeExec {
        executed: Vec<Command>,
        fail: Vec<Command>,
        refuse: Vec<Command>,
        observed: u32,
        cancel_after: Option<(usize, CancelFlag)>,
    }

    impl FakeExec {
        fn new() -> Self {
            Self { executed: vec![], fail: vec![], refuse: vec![], observed: 0, cancel_after: None }
        }
    }

    #[async_trait]
    impl Executor for FakeExec {
        async fn observe(&mut self) -> Result<PlanContext, BrainError> {
            self.observed += 1;
            Ok(ctx())
        }
        async fn execute(&mut self, command: &Command) -> StepOutcome {
            self.executed.push(command.clone());
            if let Some((n, flag)) = &self.cancel_after {
                if self.executed.len() >= *n {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            if self.refuse.contains(command) {
                StepOutcome::Refused("needs confirmation".into())
            } else if self.fail.contains(command) {
                StepOutcome::Failed("element gone".into())
            } else {
                StepOutcome::Ok(String::new())
            }
        }
    }

    fn planner(replies: &[&str]) -> (Planner, Arc<ScriptedProvider>) {
        let p = Arc::new(ScriptedProvider::new(replies.iter().copied()));
        (Planner::new(p.clone()), p)
    }

    #[tokio::test]
    async fn next_plan_accepts_valid_plan() {
        let (pl, prov) = planner(&[r#"{"steps":[{"cmd":"click","target":"e1"},{"cmd":"done"}]}"#]);
        let plan = pl.next_plan("x", &ctx(), &[]).await.expect("plan");
        assert_eq!(plan.steps.len(), 2);
        let calls = prov.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].json);
    }

    #[tokio::test]
    async fn unknown_element_is_retried_with_error() {
        let (pl, prov) = planner(&[
            r#"{"steps":[{"cmd":"click","target":"e99"}]}"#,
            r#"{"steps":[{"cmd":"click","target":"e1"}]}"#,
        ]);
        let plan = pl.next_plan("x", &ctx(), &[]).await.expect("plan");
        assert_eq!(plan.steps, vec![Command::Click { target: "e1".into() }]);
        let calls = prov.calls();
        assert_eq!(calls.len(), 2);
        let retry = &calls[1].messages;
        assert_eq!(retry.len(), 4);
        assert!(retry[3].content.contains("e99"), "{}", retry[3].content);
    }

    #[tokio::test]
    async fn click_xy_without_screenshot_is_rejected() {
        let (pl, _) = planner(&[r#"[{"cmd":"click_xy","x":1,"y":2}]"#]);
        let err = pl.with_retries(0).next_plan("x", &ctx(), &[]).await;
        assert!(matches!(err, Err(BrainError::InvalidPlan { attempts: 1, .. })), "{err:?}");
    }

    #[tokio::test]
    async fn click_xy_with_screenshot_is_allowed_and_image_sent() {
        let (pl, prov) = planner(&[r#"[{"cmd":"click_xy","x":1,"y":2}]"#]);
        let c = ctx().with_screenshot(Image::new(vec![1, 2, 3]));
        pl.next_plan("x", &c, &[]).await.expect("plan");
        assert_eq!(prov.calls()[0].image_count, 1);
    }

    #[tokio::test]
    async fn provider_errors_are_not_retried() {
        let prov = Arc::new(ScriptedProvider::with_results([Err(BrainError::Timeout { secs: 1 })]));
        let pl = Planner::new(prov.clone());
        assert!(matches!(pl.next_plan("x", &ctx(), &[]).await, Err(BrainError::Timeout { .. })));
        assert_eq!(prov.calls().len(), 1);
    }

    #[tokio::test]
    async fn run_executes_until_done() {
        let (pl, _) = planner(&[
            r#"{"steps":[{"cmd":"click","target":"e1"}]}"#,
            r#"{"steps":[{"cmd":"type","target":"e1","text":"hi"},{"cmd":"done"}]}"#,
        ]);
        let mut ex = FakeExec::new();
        let r = pl.run("type hi", &mut ex, 15).await.expect("run");
        assert_eq!(r.status, RunStatus::Done);
        assert_eq!(r.rounds, 2);
        assert_eq!(r.history.len(), 2);
        assert_eq!(ex.observed, 2);
    }

    #[tokio::test]
    async fn run_stops_at_step_limit() {
        let step = r#"{"steps":[{"cmd":"wait","ms":1}]}"#;
        let (pl, _) = planner(&[step; 5]);
        let mut ex = FakeExec::new();
        let r = pl.run("x", &mut ex, 3).await.expect("run");
        assert_eq!(r.status, RunStatus::StepLimit);
        assert_eq!(r.rounds, 3);
        assert_eq!(ex.executed.len(), 3);
    }

    #[tokio::test]
    async fn run_passes_history_to_later_prompts() {
        let (pl, prov) = planner(&[
            r#"{"steps":[{"cmd":"press","keys":"ctrl+s"}]}"#,
            r#"{"steps":[{"cmd":"done"}]}"#,
        ]);
        let mut ex = FakeExec::new();
        pl.run("save", &mut ex, 5).await.expect("run");
        let second = &prov.calls()[1].messages[1].content;
        assert!(second.contains("1. {\"cmd\":\"press\",\"keys\":\"ctrl+s\"} -> ok"), "{second}");
    }

    #[tokio::test]
    async fn failed_step_drops_rest_of_plan_and_replans() {
        let (pl, _) = planner(&[
            r#"{"steps":[{"cmd":"click","target":"e0"},{"cmd":"click","target":"e1"}]}"#,
            r#"{"steps":[{"cmd":"done"}]}"#,
        ]);
        let mut ex = FakeExec::new();
        ex.fail.push(Command::Click { target: "e0".into() });
        let r = pl.run("x", &mut ex, 5).await.expect("run");
        assert_eq!(r.status, RunStatus::Done);
        assert_eq!(ex.executed, vec![Command::Click { target: "e0".into() }]);
    }

    #[tokio::test]
    async fn open_rereads_the_screen_before_typing() {
        let (pl, _) = planner(&[
            r#"{"steps":[{"cmd":"open","app":"chrome"},{"cmd":"type","text":"mail.google.com"}]}"#,
            r#"{"steps":[{"cmd":"type","target":"e1","text":"hi"},{"cmd":"done"}]}"#,
        ]);
        let mut ex = FakeExec::new();
        let r = pl.run("x", &mut ex, 5).await.expect("run");
        assert_eq!(r.status, RunStatus::Done);
        assert_eq!(ex.observed, 2, "screen must be read again after opening an app");
        assert_eq!(
            ex.executed,
            vec![
                Command::Open { app: "chrome".into() },
                Command::Type { target: Some("e1".into()), text: "hi".into() },
            ]
        );
    }

    #[tokio::test]
    async fn repeated_failures_stop_the_run() {
        let step = r#"{"steps":[{"cmd":"click","target":"e0"}]}"#;
        let (pl, _) = planner(&[step; 5]);
        let mut ex = FakeExec::new();
        ex.fail.push(Command::Click { target: "e0".into() });
        let r = pl.run("x", &mut ex, 10).await.expect("run");
        assert_eq!(r.status, RunStatus::Failed("element gone".into()));
        assert_eq!(r.history.len(), MAX_CONSECUTIVE_FAILURES as usize);
    }

    #[tokio::test]
    async fn refusal_stops_the_run() {
        let (pl, _) = planner(&[r#"{"steps":[{"cmd":"press","keys":"enter"},{"cmd":"done"}]}"#]);
        let mut ex = FakeExec::new();
        ex.refuse.push(Command::Press { keys: "enter".into() });
        let r = pl.run("send it", &mut ex, 5).await.expect("run");
        assert_eq!(r.status, RunStatus::Refused("needs confirmation".into()));
    }

    #[tokio::test]
    async fn cancel_before_start() {
        let (pl, prov) = planner(&[r#"[{"cmd":"done"}]"#]);
        pl.cancel_flag().store(true, Ordering::SeqCst);
        let mut ex = FakeExec::new();
        let r = pl.run("x", &mut ex, 5).await.expect("run");
        assert_eq!(r.status, RunStatus::Cancelled);
        assert!(prov.calls().is_empty());
        assert!(matches!(pl.next_plan("x", &ctx(), &[]).await, Err(BrainError::Cancelled)));
    }

    #[tokio::test]
    async fn cancel_mid_plan_stops_remaining_steps() {
        let (pl, _) = planner(&[
            r#"{"steps":[{"cmd":"wait","ms":1},{"cmd":"wait","ms":2},{"cmd":"wait","ms":3}]}"#,
        ]);
        let mut ex = FakeExec::new();
        ex.cancel_after = Some((1, pl.cancel_flag()));
        let r = pl.run("x", &mut ex, 5).await.expect("run");
        assert_eq!(r.status, RunStatus::Cancelled);
        assert_eq!(ex.executed.len(), 1);
    }

    struct SlowProvider;

    #[async_trait]
    impl LlmProvider for SlowProvider {
        fn name(&self) -> String {
            "slow".into()
        }
        async fn chat(&self, _: &[Message], _: &[Image], _: bool) -> Result<String, BrainError> {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok(r#"[{"cmd":"done"}]"#.into())
        }
    }

    #[tokio::test]
    async fn cancel_interrupts_a_slow_model_call() {
        let pl = Planner::new(Arc::new(SlowProvider));
        let flag = pl.cancel_flag();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            flag.store(true, Ordering::SeqCst);
        });
        let started = std::time::Instant::now();
        let r = pl.next_plan("x", &ctx(), &[]).await;
        assert!(matches!(r, Err(BrainError::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn validate_skips_id_check_without_ids() {
        let c = PlanContext::default();
        assert!(validate_plan(r#"[{"cmd":"click","target":"e42"}]"#, &c).is_ok());
    }

    #[test]
    fn tree_budget_scales_with_context() {
        assert!(tree_budget(8192) < tree_budget(16384));
        assert_eq!(tree_budget(1024), 2_000);
        assert!(tree_budget(16384) > 30_000);
    }

    struct TooLongOnce {
        calls: std::sync::Mutex<Vec<usize>>,
    }

    #[async_trait]
    impl LlmProvider for TooLongOnce {
        fn name(&self) -> String {
            "too-long-once".into()
        }
        async fn chat(&self, m: &[Message], _: &[Image], _: bool) -> Result<String, BrainError> {
            let len = m.iter().map(|x| x.content.len()).sum::<usize>();
            let mut calls = self.calls.lock().expect("lock");
            calls.push(len);
            if calls.len() == 1 {
                return Err(BrainError::Server {
                    status: 400,
                    message: "the prompt is longer than the context length currently available".into(),
                });
            }
            Ok(r#"{"steps":[{"cmd":"done"}]}"#.into())
        }
    }

    #[tokio::test]
    async fn too_long_prompt_is_retried_with_a_smaller_screen() {
        let provider = Arc::new(TooLongOnce { calls: Default::default() });
        let pl = Planner::new(provider.clone()).with_context_tokens(16384);
        let big = PlanContext { tree_text: "e1 button \"x\"\n".repeat(5_000), ..ctx() };
        let plan = pl.next_plan("x", &big, &[]).await.expect("plan");
        assert_eq!(plan.steps, vec![Command::Done]);
        let calls = provider.calls.lock().expect("lock");
        assert_eq!(calls.len(), 2);
        assert!(calls[1] < calls[0], "second prompt must be smaller: {calls:?}");
        assert!(calls[0] < tree_budget(16384) + 10_000);
    }

}
