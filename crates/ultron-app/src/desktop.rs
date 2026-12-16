//! The desktop as the pipeline sees it.
//!
//! [`Desktop`] is implemented by the real Windows desktop (`win_desktop`) and
//! by [`FakeDesktop`] for tests. It is driven from one worker thread only, so
//! it doesn't need to be `Send` (UI Automation objects aren't).

use ultron_brain::PlanContext;
use ultron_core::Command;
use ultron_ui::UiNode;

/// What the safety gate needs to know about the window being acted on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub title: String,
    pub process_name: String,
    pub elevated: bool,
}

/// The operations the pipeline needs. Errors are short human-readable strings.
pub trait Desktop {
    /// Read the foreground window. `screenshot` asks for an image too.
    fn observe(&mut self, screenshot: bool) -> Result<PlanContext, String>;
    /// The element an action would hit: `id` if given, else the focused element,
    /// from the last observation.
    fn target_node(&self, id: Option<&str>) -> Option<UiNode>;
    /// The window the last observation came from.
    fn window_info(&self) -> WindowInfo;
    /// Carry out a command that already passed the safety gate.
    fn act(&mut self, cmd: &Command) -> Result<String, String>;
    /// Launch an app by spoken name.
    fn launch(&mut self, app: &str) -> Result<String, String>;
    /// Bring a running app's window to the front.
    fn focus_app(&mut self, app: &str) -> Result<String, String>;
}

/// A scripted desktop for tests: a fixed tree, and a log of everything done.
pub struct FakeDesktop {
    pub tree: ultron_ui::UiTree,
    pub info: WindowInfo,
    /// Shared so tests can read it after the desktop moved into the worker.
    pub done: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// Ids whose actions fail.
    pub failing: Vec<String>,
}

impl FakeDesktop {
    pub fn new(tree: ultron_ui::UiTree, info: WindowInfo) -> Self {
        Self { tree, info, done: Default::default(), failing: Vec::new() }
    }
}

impl FakeDesktop {
    fn record(&self, line: String) {
        if let Ok(mut d) = self.done.lock() {
            d.push(line);
        }
    }
}

impl Desktop for FakeDesktop {
    fn observe(&mut self, _screenshot: bool) -> Result<PlanContext, String> {
        Ok(PlanContext::from_tree(&self.tree).with_process(self.info.process_name.clone()))
    }

    fn target_node(&self, id: Option<&str>) -> Option<UiNode> {
        match id {
            Some(id) => self.tree.find(id).cloned(),
            None => self.tree.iter().into_iter().find(|n| n.focused).cloned(),
        }
    }

    fn window_info(&self) -> WindowInfo {
        self.info.clone()
    }

    fn act(&mut self, cmd: &Command) -> Result<String, String> {
        if let Some(t) = cmd.target() {
            if self.failing.iter().any(|f| f == t) {
                self.record(format!("FAILED {}", serde_json::to_string(cmd).unwrap_or_default()));
                return Err(format!("{t} did not respond"));
            }
        }
        if let Command::Wait { ms } = cmd {
            std::thread::sleep(std::time::Duration::from_millis(*ms));
        }
        self.record(serde_json::to_string(cmd).unwrap_or_default());
        Ok(String::new())
    }

    fn launch(&mut self, app: &str) -> Result<String, String> {
        self.record(format!("launch {app}"));
        Ok(format!("launched {app}"))
    }

    fn focus_app(&mut self, app: &str) -> Result<String, String> {
        self.record(format!("focus {app}"));
        Ok(format!("focused {app}"))
    }
}
