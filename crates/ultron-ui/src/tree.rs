//! Platform-independent UI tree model, pruning and serialization.
//!
//! The Windows reader produces a [`RawNode`] tree that mirrors UI Automation's
//! control view. [`prune`] turns it into a [`UiTree`] small enough for a model
//! prompt: offscreen and empty nodes go, anonymous layout containers are
//! flattened, the node count is capped breadth-first (so top-level menus and
//! toolbars survive before deep list items), and every kept node gets an id
//! `e0`, `e1`, ... in reading order.

use serde::Serialize;

/// Longest name or value kept, in characters.
pub const MAX_TEXT: usize = 200;

/// Screen rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Bounds {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// True if the rectangle has no area.
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    /// Center point, for clicking.
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

/// One element as read from the platform, before pruning.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RawNode {
    /// Lowercase control type, e.g. `button`, `edit`, `pane`.
    pub role: String,
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub value: Option<String>,
    pub enabled: bool,
    pub offscreen: bool,
    pub focused: bool,
    pub password: bool,
    pub bounds: Bounds,
    /// Index of the platform element this node came from (for acting on it later).
    pub handle: usize,
    pub children: Vec<RawNode>,
}

/// A kept element, as sent to the model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UiNode {
    pub id: String,
    pub role: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub focused: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub password: bool,
    pub bounds: Bounds,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<UiNode>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A pruned snapshot of one window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UiTree {
    pub title: String,
    pub process_id: u32,
    pub node_count: usize,
    /// True if nodes were dropped to stay under the cap.
    pub truncated: bool,
    pub root: UiNode,
    /// `handles[n]` is the platform handle of element `e<n>`.
    #[serde(skip)]
    pub handles: Vec<usize>,
}

impl UiTree {
    /// Compact JSON for prompts and logs.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Indented one-line-per-element text, much cheaper in tokens than JSON:
    /// `e3 button "Save" @10,20 80x24 [disabled]`.
    pub fn to_prompt_text(&self) -> String {
        let mut out = String::new();
        write_text(&self.root, 0, &mut out);
        if self.truncated {
            out.push_str("(tree truncated)\n");
        }
        out
    }

    /// Find an element by id.
    pub fn find(&self, id: &str) -> Option<&UiNode> {
        find_in(&self.root, id)
    }

    /// Platform handle for an element id like `e12`.
    pub fn handle_of(&self, id: &str) -> Option<usize> {
        let n: usize = id.strip_prefix('e')?.parse().ok()?;
        self.handles.get(n).copied()
    }

    /// All nodes in reading order.
    pub fn iter(&self) -> Vec<&UiNode> {
        let mut out = Vec::new();
        collect(&self.root, &mut out);
        out
    }
}

fn collect<'a>(node: &'a UiNode, out: &mut Vec<&'a UiNode>) {
    out.push(node);
    for c in &node.children {
        collect(c, out);
    }
}

fn find_in<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter().find_map(|c| find_in(c, id))
}

/// Longest element name sent to the model; e-mail rows and tabs can be huge.
const MAX_NAME_CHARS: usize = 100;

fn clip(s: &str, max: usize) -> std::borrow::Cow<'_, str> {
    if s.chars().count() <= max {
        s.into()
    } else {
        let mut t: String = s.chars().take(max).collect();
        t.push('…');
        t.into()
    }
}

fn write_text(node: &UiNode, depth: usize, out: &mut String) {
    use std::fmt::Write;
    let b = node.bounds;
    let _ = write!(out, "{:indent$}{} {}", "", node.id, node.role, indent = depth * 2);
    if !node.name.is_empty() {
        let _ = write!(out, " {:?}", clip(&node.name, MAX_NAME_CHARS));
    }
    if let Some(v) = &node.value {
        let _ = write!(out, " value={v:?}");
    }
    let _ = write!(out, " @{},{} {}x{}", b.x, b.y, b.w, b.h);
    for (flag, label) in [(node.disabled, "disabled"), (node.focused, "focused"), (node.password, "password")] {
        if flag {
            let _ = write!(out, " [{label}]");
        }
    }
    out.push('\n');
    for c in &node.children {
        write_text(c, depth + 1, out);
    }
}

/// Roles that are pure layout when they have no name or value.
const LAYOUT_ROLES: &[&str] = &["pane", "group", "custom", "window"];

/// Roles worth keeping even without a name, because they can be acted on.
const INTERACTIVE_ROLES: &[&str] = &[
    "button", "edit", "document", "checkbox", "radiobutton", "combobox", "listitem", "menuitem",
    "tabitem", "hyperlink", "slider", "treeitem", "dataitem", "spinner", "splitbutton", "scrollbar",
];

fn truncate(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= MAX_TEXT {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(MAX_TEXT).collect();
        t.push('…');
        t
    }
}

/// Intermediate node after filtering, before the cap and id assignment.
struct Kept {
    raw: RawNode,
    children: Vec<Kept>,
}

/// Drop and flatten nodes. Returns the kept nodes standing in for `node`.
fn filter(node: RawNode) -> Vec<Kept> {
    if node.offscreen || node.bounds.is_empty() {
        return Vec::new();
    }
    let mut node = node;
    let raw_children = std::mem::take(&mut node.children);
    let children: Vec<Kept> = raw_children.into_iter().flat_map(filter).collect();

    let anonymous = node.name.trim().is_empty() && node.value.as_deref().is_none_or(|v| v.trim().is_empty());
    let interactive = INTERACTIVE_ROLES.contains(&node.role.as_str());

    // An anonymous layout wrapper or empty decoration: let the children stand in for it.
    if anonymous && !interactive && (LAYOUT_ROLES.contains(&node.role.as_str()) || children.is_empty()) {
        return children;
    }
    vec![Kept { raw: node, children }]
}

/// Prune a raw tree into a [`UiTree`] with at most `max_nodes` nodes.
///
/// The root is always kept, even if it is offscreen or anonymous.
pub fn prune(root: RawNode, title: &str, process_id: u32, max_nodes: usize) -> UiTree {
    let max_nodes = max_nodes.max(1);
    let mut root = root;
    let raw_children = std::mem::take(&mut root.children);
    let kept_root = Kept { children: raw_children.into_iter().flat_map(filter).collect(), raw: root };

    // Breadth-first: decide which nodes fit under the cap, by path.
    let total = count(&kept_root);
    let mut allowed = std::collections::HashSet::new();
    let mut queue = std::collections::VecDeque::from([(vec![], &kept_root)]);
    while let Some((path, node)) = queue.pop_front() {
        if allowed.len() >= max_nodes {
            break;
        }
        allowed.insert(path.clone());
        for (i, c) in node.children.iter().enumerate() {
            let mut p = path.clone();
            p.push(i);
            queue.push_back((p, c));
        }
    }

    let mut handles = Vec::with_capacity(allowed.len());
    let root = build(kept_root, &mut vec![], &allowed, &mut handles);
    UiTree {
        title: truncate(title),
        process_id,
        node_count: handles.len(),
        truncated: total > handles.len(),
        root,
        handles,
    }
}

fn count(node: &Kept) -> usize {
    1 + node.children.iter().map(count).sum::<usize>()
}

fn build(
    node: Kept,
    path: &mut Vec<usize>,
    allowed: &std::collections::HashSet<Vec<usize>>,
    handles: &mut Vec<usize>,
) -> UiNode {
    let id = format!("e{}", handles.len());
    handles.push(node.raw.handle);
    let mut children = Vec::new();
    for (i, c) in node.children.into_iter().enumerate() {
        path.push(i);
        if allowed.contains(path) {
            children.push(build(c, path, allowed, handles));
        }
        path.pop();
    }
    let raw = node.raw;
    UiNode {
        id,
        role: raw.role,
        name: truncate(&raw.name),
        value: raw.value.map(|v| truncate(&v)).filter(|v| !v.is_empty()),
        disabled: !raw.enabled,
        focused: raw.focused,
        password: raw.password,
        bounds: raw.bounds,
        children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(role: &str, name: &str, children: Vec<RawNode>) -> RawNode {
        RawNode {
            role: role.into(),
            name: name.into(),
            enabled: true,
            bounds: Bounds::new(0, 0, 100, 20),
            children,
            ..Default::default()
        }
    }

    fn with_handles(mut node: RawNode, next: &mut usize) -> RawNode {
        node.handle = *next;
        *next += 1;
        node.children = node.children.into_iter().map(|c| with_handles(c, next)).collect();
        node
    }

    fn sample() -> RawNode {
        let mut h = 0;
        with_handles(
            n("window", "Untitled - Notepad", vec![
                n("pane", "", vec![
                    n("menubar", "Application", vec![n("menuitem", "File", vec![]), n("menuitem", "Edit", vec![])]),
                ]),
                n("document", "Text Editor", vec![]),
                n("text", "", vec![]),
            ]),
            &mut h,
        )
    }

    #[test]
    fn flattens_anonymous_panes_and_drops_empty_text() {
        let t = prune(sample(), "Untitled - Notepad", 42, 300);
        let roles: Vec<_> = t.iter().iter().map(|n| n.role.as_str()).collect();
        assert_eq!(roles, ["window", "menubar", "menuitem", "menuitem", "document"]);
        assert!(!t.truncated);
        assert_eq!(t.node_count, 5);
    }

    #[test]
    fn ids_are_sequential_in_reading_order() {
        let t = prune(sample(), "x", 1, 300);
        let ids: Vec<_> = t.iter().iter().map(|n| n.id.clone()).collect();
        assert_eq!(ids, ["e0", "e1", "e2", "e3", "e4"]);
    }

    #[test]
    fn handles_map_ids_back_to_platform_elements() {
        let t = prune(sample(), "x", 1, 300);
        // window=0, pane=1, menubar=2, File=3, Edit=4, document=5, text=6
        assert_eq!(t.handle_of("e0"), Some(0));
        assert_eq!(t.handle_of("e1"), Some(2));
        assert_eq!(t.handle_of("e3"), Some(4));
        assert_eq!(t.handle_of("e4"), Some(5));
        assert_eq!(t.handle_of("e99"), None);
        assert_eq!(t.handle_of("x1"), None);
    }

    #[test]
    fn drops_offscreen_and_zero_size_nodes() {
        let mut off = n("button", "Hidden", vec![]);
        off.offscreen = true;
        let mut zero = n("button", "Zero", vec![]);
        zero.bounds = Bounds::new(5, 5, 0, 10);
        let t = prune(n("window", "w", vec![off, zero, n("button", "OK", vec![])]), "w", 1, 300);
        let names: Vec<_> = t.iter().iter().map(|n| n.name.clone()).collect();
        assert_eq!(names, ["w", "OK"]);
    }

    #[test]
    fn keeps_root_even_if_offscreen() {
        let mut root = n("window", "", vec![]);
        root.offscreen = true;
        let t = prune(root, "", 1, 300);
        assert_eq!(t.node_count, 1);
        assert_eq!(t.root.id, "e0");
    }

    #[test]
    fn keeps_unnamed_interactive_nodes() {
        let t = prune(n("window", "w", vec![n("button", "", vec![]), n("edit", "", vec![])]), "w", 1, 300);
        assert_eq!(t.node_count, 3);
    }

    #[test]
    fn keeps_named_containers() {
        let t = prune(n("window", "w", vec![n("group", "Settings", vec![n("checkbox", "Wrap", vec![])])]), "w", 1, 300);
        let roles: Vec<_> = t.iter().iter().map(|n| n.role.as_str()).collect();
        assert_eq!(roles, ["window", "group", "checkbox"]);
    }

    #[test]
    fn cap_is_breadth_first() {
        let deep = n("list", "Files", (0..50).map(|i| n("listitem", &format!("f{i}"), vec![])).collect());
        let root = n("window", "w", vec![deep, n("button", "Save", vec![]), n("button", "Cancel", vec![])]);
        let t = prune(root, "w", 1, 6);
        assert_eq!(t.node_count, 6);
        assert!(t.truncated);
        let names: Vec<_> = t.iter().iter().map(|n| n.name.clone()).collect();
        // window, then all three top-level children, then the first two list items.
        assert_eq!(names, ["w", "Files", "f0", "f1", "Save", "Cancel"]);
    }

    #[test]
    fn truncates_long_text() {
        let long = "x".repeat(500);
        let t = prune(n("window", "w", vec![n("text", &long, vec![])]), "w", 1, 300);
        let name = &t.iter()[1].name;
        assert_eq!(name.chars().count(), MAX_TEXT + 1);
        assert!(name.ends_with('…'));
    }

    #[test]
    fn empty_values_are_dropped() {
        let mut e = n("edit", "Search", vec![]);
        e.value = Some("   ".into());
        let t = prune(n("window", "w", vec![e]), "w", 1, 300);
        assert_eq!(t.iter()[1].value, None);
    }

    #[test]
    fn json_skips_default_fields() {
        let t = prune(n("window", "w", vec![n("button", "OK", vec![])]), "w", 7, 300);
        let json = t.to_json();
        assert!(json.contains(r#""role":"button","name":"OK""#), "{json}");
        assert!(!json.contains("disabled"));
        assert!(!json.contains("handles"));
        assert!(json.contains(r#""process_id":7"#));
    }

    #[test]
    fn prompt_text_shows_flags_and_indent() {
        let mut b = n("button", "Save", vec![]);
        b.enabled = false;
        let mut p = n("edit", "Password", vec![]);
        p.password = true;
        p.focused = true;
        let t = prune(n("window", "w", vec![b, p]), "w", 1, 300);
        let text = t.to_prompt_text();
        assert_eq!(
            text,
            "e0 window \"w\" @0,0 100x20\n  e1 button \"Save\" @0,0 100x20 [disabled]\n  e2 edit \"Password\" @0,0 100x20 [focused] [password]\n"
        );
    }

    #[test]
    fn find_by_id() {
        let t = prune(sample(), "x", 1, 300);
        assert_eq!(t.find("e4").map(|n| n.role.as_str()), Some("document"));
        assert!(t.find("e9").is_none());
    }

    #[test]
    fn bounds_center() {
        assert_eq!(Bounds::new(10, 20, 100, 40).center(), (60, 40));
    }
}
