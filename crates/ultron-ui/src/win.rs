//! Windows UI Automation reader.
//!
//! Walks the control view of one top-level window into a [`RawNode`] tree,
//! keeping the live `UIElement`s so later milestones can act on them by id.

use std::time::{Duration, Instant};

use uiautomation::types::{ControlType, Handle};
use uiautomation::patterns::UIValuePattern;
use uiautomation::{UIAutomation, UIElement, UITreeWalker};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::tree::{prune, Bounds, RawNode, UiTree};
use crate::UiError;

/// Deepest level walked below the window.
const MAX_DEPTH: usize = 40;
/// Most raw elements read from one window before giving up on the rest.
const MAX_RAW_NODES: usize = 5_000;

/// A pruned tree plus the live elements behind its ids.
pub struct Snapshot {
    pub tree: UiTree,
    elements: Vec<UIElement>,
}

impl Snapshot {
    /// Live element for an id like `e12`.
    pub fn element(&self, id: &str) -> Option<&UIElement> {
        self.elements.get(self.tree.handle_of(id)?)
    }
}

/// Reads windows through UI Automation. Create one per thread (COM apartment).
pub struct UiReader {
    automation: UIAutomation,
    walker: UITreeWalker,
}

impl UiReader {
    pub fn new() -> Result<Self, UiError> {
        let automation = UIAutomation::new().map_err(err)?;
        let walker = automation.get_control_view_walker().map_err(err)?;
        Ok(Self { automation, walker })
    }

    /// The underlying automation object, for the action layer.
    pub fn automation(&self) -> &UIAutomation {
        &self.automation
    }

    /// Snapshot the window that currently has the keyboard focus.
    pub fn foreground(&self, max_nodes: usize) -> Result<Snapshot, UiError> {
        // SAFETY: GetForegroundWindow has no preconditions; a null result is handled below.
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_invalid() {
            return Err(UiError::NoWindow("no foreground window".into()));
        }
        let element = self.automation.element_from_handle(Handle::from(hwnd)).map_err(err)?;
        self.snapshot(element, max_nodes)
    }

    /// Find a top-level window owned by `pid`, waiting up to `timeout` for it to appear.
    pub fn window_of_process(&self, pid: u32, timeout: Duration) -> Result<UIElement, UiError> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(w) = self.find_top_level(pid)? {
                return Ok(w);
            }
            if Instant::now() >= deadline {
                return Err(UiError::NoWindow(format!("no window for process {pid}")));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn find_top_level(&self, pid: u32) -> Result<Option<UIElement>, UiError> {
        let root = self.automation.get_root_element().map_err(err)?;
        let mut next = self.walker.get_first_child(&root).ok();
        while let Some(w) = next {
            if w.get_process_id().ok() == Some(pid) {
                let has_area = w.get_bounding_rectangle().map(|r| r.get_width() > 0).unwrap_or(false);
                if has_area {
                    return Ok(Some(w));
                }
            }
            next = self.walker.get_next_sibling(&w).ok();
        }
        Ok(None)
    }

    /// Visible top-level windows: (title, process id, native handle).
    pub fn top_level_windows(&self) -> Result<Vec<(String, u32, isize)>, UiError> {
        let root = self.automation.get_root_element().map_err(err)?;
        let mut out = Vec::new();
        let mut next = self.walker.get_first_child(&root).ok();
        while let Some(w) = next {
            let visible = w.get_bounding_rectangle().map(|r| r.get_width() > 0).unwrap_or(false)
                && !w.is_offscreen().unwrap_or(true);
            if visible {
                if let Ok(h) = w.get_native_window_handle() {
                    let hwnd: windows::Win32::Foundation::HWND = h.into();
                    out.push((w.get_name().unwrap_or_default(), w.get_process_id().unwrap_or(0), hwnd.0 as isize));
                }
            }
            next = self.walker.get_next_sibling(&w).ok();
        }
        Ok(out)
    }

    /// Snapshot the window owned by `pid`.
    pub fn process(&self, pid: u32, timeout: Duration, max_nodes: usize) -> Result<Snapshot, UiError> {
        let w = self.window_of_process(pid, timeout)?;
        self.snapshot(w, max_nodes)
    }

    /// Walk `window` and prune it.
    pub fn snapshot(&self, window: UIElement, max_nodes: usize) -> Result<Snapshot, UiError> {
        let title = window.get_name().unwrap_or_default();
        let pid = window.get_process_id().unwrap_or(0);
        let mut elements = Vec::new();
        let raw = self.walk(window, 0, &mut elements);
        let tree = prune(raw, &title, pid, max_nodes);
        Ok(Snapshot { tree, elements })
    }

    fn walk(&self, element: UIElement, depth: usize, elements: &mut Vec<UIElement>) -> RawNode {
        let mut node = read_node(&element);
        node.handle = elements.len();
        elements.push(element);
        if depth >= MAX_DEPTH {
            return node;
        }
        let parent = elements[node.handle].clone();
        let mut next = self.walker.get_first_child(&parent).ok();
        while let Some(child) = next {
            if elements.len() >= MAX_RAW_NODES {
                break;
            }
            next = self.walker.get_next_sibling(&child).ok();
            node.children.push(self.walk(child, depth + 1, elements));
        }
        node
    }
}

/// Read one element's properties. Failures become defaults: elements can vanish mid-walk.
fn read_node(e: &UIElement) -> RawNode {
    let control_type = e.get_control_type().ok();
    let role = control_type.map(role_name).unwrap_or_else(|| "unknown".into());
    let password = e.is_password().unwrap_or(false);
    let value = if password || !matches!(control_type, Some(ControlType::Edit | ControlType::Document | ControlType::ComboBox)) {
        None
    } else {
        e.get_pattern::<UIValuePattern>().ok().and_then(|p| p.get_value().ok())
    };
    let bounds = e
        .get_bounding_rectangle()
        .map(|r| Bounds::new(r.get_left(), r.get_top(), r.get_width(), r.get_height()))
        .unwrap_or_default();
    RawNode {
        role,
        name: e.get_name().unwrap_or_default(),
        automation_id: e.get_automation_id().unwrap_or_default(),
        class_name: e.get_classname().unwrap_or_default(),
        value,
        enabled: e.is_enabled().unwrap_or(false),
        offscreen: e.is_offscreen().unwrap_or(false),
        focused: e.has_keyboard_focus().unwrap_or(false),
        password,
        bounds,
        handle: 0,
        children: Vec::new(),
    }
}

/// `ControlType::MenuItem` -> `menuitem`.
fn role_name(ct: ControlType) -> String {
    format!("{ct:?}").to_lowercase()
}

fn err(e: uiautomation::Error) -> UiError {
    UiError::Automation(e.to_string())
}
