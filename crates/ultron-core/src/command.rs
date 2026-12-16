//! The command grammar the planner speaks, and a tolerant parser for model output.
//!
//! Models wrap JSON in code fences, add chatter before and after it, or return a
//! bare array instead of `{"steps": [...]}`. [`parse_plan`] accepts all of those,
//! then validates every step so the executor only ever sees well-formed commands.

use serde::{Deserialize, Serialize};

use crate::error::ParseError;

/// Longest single `wait` a plan may ask for.
pub const MAX_WAIT_MS: u64 = 10_000;
/// Largest scroll amount (wheel notches) per step.
pub const MAX_SCROLL: u32 = 20;
/// Longest text a single `type` step may enter.
pub const MAX_TYPE_LEN: usize = 4_000;

/// Every command name the grammar knows, for error messages and prompts.
pub const COMMAND_NAMES: &[&str] = &[
    "open", "click", "double", "type", "press", "scroll", "wait", "click_xy", "say", "done",
];

/// Scroll direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScrollDir {
    Up,
    Down,
    Left,
    Right,
}

/// One step of a plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    /// Launch or switch to an app by name.
    Open { app: String },
    /// Click (invoke) a UI element by id.
    Click { target: String },
    /// Double-click a UI element by id.
    Double { target: String },
    /// Enter text, into `target` if given, else into the focused element.
    Type {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        text: String,
    },
    /// Press a key chord such as `ctrl+s` or `enter`.
    Press { keys: String },
    /// Scroll an element (or whatever is under the pointer).
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        dir: ScrollDir,
        #[serde(default = "default_scroll")]
        amount: u32,
    },
    /// Pause before the next step.
    Wait { ms: u64 },
    /// Click at screenshot pixel coordinates. Only valid when a screenshot was sent.
    ClickXy { x: u32, y: u32 },
    /// Speak or show a short message to the user.
    Say { text: String },
    /// The task is complete.
    Done,
}

fn default_scroll() -> u32 {
    3
}

impl Command {
    /// The command's name as it appears in the `cmd` field.
    pub fn name(&self) -> &'static str {
        match self {
            Command::Open { .. } => "open",
            Command::Click { .. } => "click",
            Command::Double { .. } => "double",
            Command::Type { .. } => "type",
            Command::Press { .. } => "press",
            Command::Scroll { .. } => "scroll",
            Command::Wait { .. } => "wait",
            Command::ClickXy { .. } => "click_xy",
            Command::Say { .. } => "say",
            Command::Done => "done",
        }
    }

    /// The element id this command acts on, if any.
    pub fn target(&self) -> Option<&str> {
        match self {
            Command::Click { target } | Command::Double { target } => Some(target),
            Command::Type { target, .. } | Command::Scroll { target, .. } => target.as_deref(),
            _ => None,
        }
    }

    /// Check field values that serde can't express.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(t) = self.target() {
            if !is_element_id(t) {
                return Err(format!("bad element id {t:?}, expected e<number>"));
            }
        }
        match self {
            Command::Open { app } if app.trim().is_empty() => Err("open: empty app".into()),
            Command::Type { text, .. } if text.is_empty() => Err("type: empty text".into()),
            Command::Type { text, .. } if text.chars().count() > MAX_TYPE_LEN => {
                Err(format!("type: text longer than {MAX_TYPE_LEN} chars"))
            }
            Command::Press { keys } if keys.trim().is_empty() => Err("press: empty keys".into()),
            Command::Scroll { amount, .. } if *amount == 0 || *amount > MAX_SCROLL => {
                Err(format!("scroll: amount must be 1..={MAX_SCROLL}"))
            }
            Command::Wait { ms } if *ms > MAX_WAIT_MS => {
                Err(format!("wait: {ms} ms is over the {MAX_WAIT_MS} ms limit"))
            }
            Command::Say { text } if text.trim().is_empty() => Err("say: empty text".into()),
            _ => Ok(()),
        }
    }
}

/// `e` followed by one or more digits.
pub fn is_element_id(s: &str) -> bool {
    s.len() > 1 && s.starts_with('e') && s[1..].bytes().all(|b| b.is_ascii_digit())
}

/// A validated plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub steps: Vec<Command>,
}

impl Plan {
    /// True if the plan ends the task.
    pub fn is_done(&self) -> bool {
        matches!(self.steps.last(), Some(Command::Done))
    }
}

/// Parse a plan from raw model output.
///
/// Accepts `{"steps":[...]}`, a bare array of commands, or a single command
/// object, optionally inside code fences or surrounded by prose. Steps after
/// `done` are dropped. Unknown commands and invalid fields are errors.
pub fn parse_plan(raw: &str) -> Result<Plan, ParseError> {
    let json = extract_json(raw).ok_or(ParseError::NoJson)?;
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| ParseError::InvalidJson(e.to_string()))?;

    let items = match value {
        serde_json::Value::Array(items) => items,
        serde_json::Value::Object(mut map) => match map.remove("steps") {
            Some(serde_json::Value::Array(items)) => items,
            Some(_) => return Err(ParseError::Shape("\"steps\" is not an array".into())),
            None if map.contains_key("cmd") => vec![serde_json::Value::Object(map)],
            None => return Err(ParseError::Shape("no \"steps\" array or \"cmd\" field".into())),
        },
        _ => return Err(ParseError::Shape("expected an object or array".into())),
    };

    if items.is_empty() {
        return Err(ParseError::Empty);
    }

    let mut steps = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let name = item
            .get("cmd")
            .and_then(|c| c.as_str())
            .map(str::to_owned)
            .ok_or_else(|| ParseError::Step { index, reason: "missing \"cmd\"".into() })?;
        if !COMMAND_NAMES.contains(&name.as_str()) {
            return Err(ParseError::UnknownCommand { index, name });
        }
        let cmd: Command = serde_json::from_value(item)
            .map_err(|e| ParseError::Step { index, reason: e.to_string() })?;
        cmd.validate().map_err(|reason| ParseError::Step { index, reason })?;
        let done = matches!(cmd, Command::Done);
        steps.push(cmd);
        if done {
            break;
        }
    }
    Ok(Plan { steps })
}

/// Find the first complete JSON object or array in `raw`.
///
/// Scans for a balanced `{...}` or `[...]` (ignoring brackets inside strings),
/// which also skips code fences and prose. A balanced block that isn't valid JSON
/// is skipped. An opener that never closes means the output was cut off, so the
/// result is `None` rather than some fragment nested inside it.
pub fn extract_json(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        let open = bytes[start..].iter().position(|&b| b == b'{' || b == b'[')? + start;
        let end = balanced_end(bytes, open)?;
        let candidate = &raw[open..=end];
        if serde_json::from_str::<serde_json::Value>(candidate).is_ok() {
            return Some(candidate);
        }
        start = end + 1;
    }
    None
}

/// Index of the bracket closing the one at `open`, or `None` if unbalanced.
fn balanced_end(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        if in_str {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(raw: &str) -> Plan {
        parse_plan(raw).unwrap_or_else(|e| panic!("parse failed for {raw:?}: {e}"))
    }

    #[test]
    fn parses_canonical_plan() {
        let p = ok(r#"{"steps":[{"cmd":"open","app":"notepad"},{"cmd":"type","target":"e7","text":"hello"},{"cmd":"done"}]}"#);
        assert_eq!(p.steps.len(), 3);
        assert_eq!(p.steps[0], Command::Open { app: "notepad".into() });
        assert!(p.is_done());
    }

    #[test]
    fn parses_every_command() {
        let p = ok(r#"{"steps":[
            {"cmd":"open","app":"spotify"},
            {"cmd":"click","target":"e1"},
            {"cmd":"double","target":"e2"},
            {"cmd":"type","text":"hi"},
            {"cmd":"press","keys":"ctrl+s"},
            {"cmd":"scroll","dir":"down"},
            {"cmd":"wait","ms":500},
            {"cmd":"click_xy","x":10,"y":20},
            {"cmd":"say","text":"Saved."},
            {"cmd":"done"}]}"#);
        let names: Vec<_> = p.steps.iter().map(Command::name).collect();
        assert_eq!(names, COMMAND_NAMES);
    }

    #[test]
    fn scroll_amount_defaults_to_three() {
        let p = ok(r#"[{"cmd":"scroll","target":"e3","dir":"up"}]"#);
        assert_eq!(p.steps[0], Command::Scroll { target: Some("e3".into()), dir: ScrollDir::Up, amount: 3 });
    }

    #[test]
    fn strips_code_fences() {
        let p = ok("```json\n{\"steps\":[{\"cmd\":\"done\"}]}\n```");
        assert_eq!(p.steps, vec![Command::Done]);
    }

    #[test]
    fn ignores_prose_around_json() {
        let p = ok("Sure! Here is the plan:\n{\"steps\":[{\"cmd\":\"press\",\"keys\":\"enter\"}]}\nLet me know.");
        assert_eq!(p.steps, vec![Command::Press { keys: "enter".into() }]);
    }

    #[test]
    fn accepts_bare_array() {
        assert_eq!(ok(r#"[{"cmd":"done"}]"#).steps, vec![Command::Done]);
    }

    #[test]
    fn accepts_single_command_object() {
        assert_eq!(ok(r#"{"cmd":"click","target":"e4"}"#).steps, vec![Command::Click { target: "e4".into() }]);
    }

    #[test]
    fn braces_inside_strings_do_not_confuse_extraction() {
        let p = ok(r#"{"steps":[{"cmd":"type","text":"a } b ] { \" c"}]}"#);
        assert_eq!(p.steps[0], Command::Type { target: None, text: "a } b ] { \" c".into() });
    }

    #[test]
    fn skips_invalid_json_before_valid_json() {
        let p = ok("{not json} then {\"steps\":[{\"cmd\":\"done\"}]}");
        assert_eq!(p.steps, vec![Command::Done]);
    }

    #[test]
    fn drops_steps_after_done() {
        let p = ok(r#"[{"cmd":"done"},{"cmd":"click","target":"e1"}]"#);
        assert_eq!(p.steps, vec![Command::Done]);
    }

    #[test]
    fn rejects_no_json() {
        assert_eq!(parse_plan("I can't help with that."), Err(ParseError::NoJson));
    }

    #[test]
    fn rejects_truncated_json() {
        assert_eq!(parse_plan(r#"{"steps":[{"cmd":"click","target":"e1"}"#), Err(ParseError::NoJson));
    }

    #[test]
    fn rejects_empty_plan() {
        assert_eq!(parse_plan(r#"{"steps":[]}"#), Err(ParseError::Empty));
    }

    #[test]
    fn rejects_unknown_command() {
        assert_eq!(
            parse_plan(r#"[{"cmd":"format_disk"}]"#),
            Err(ParseError::UnknownCommand { index: 0, name: "format_disk".into() })
        );
    }

    #[test]
    fn rejects_missing_cmd() {
        assert!(matches!(parse_plan(r#"[{"target":"e1"}]"#), Err(ParseError::Step { index: 0, .. })));
    }

    #[test]
    fn rejects_missing_field() {
        assert!(matches!(parse_plan(r#"[{"cmd":"click"}]"#), Err(ParseError::Step { index: 0, .. })));
    }

    #[test]
    fn rejects_extra_fields() {
        assert!(matches!(
            parse_plan(r#"[{"cmd":"click","target":"e1","force":true}]"#),
            Err(ParseError::Step { .. })
        ));
    }

    #[test]
    fn rejects_bad_element_id() {
        assert!(matches!(parse_plan(r#"[{"cmd":"click","target":"button"}]"#), Err(ParseError::Step { .. })));
        assert!(matches!(parse_plan(r#"[{"cmd":"click","target":"e"}]"#), Err(ParseError::Step { .. })));
    }

    #[test]
    fn rejects_long_wait_and_big_scroll() {
        assert!(matches!(parse_plan(r#"[{"cmd":"wait","ms":60000}]"#), Err(ParseError::Step { .. })));
        assert!(matches!(parse_plan(r#"[{"cmd":"scroll","dir":"down","amount":0}]"#), Err(ParseError::Step { .. })));
        assert!(matches!(parse_plan(r#"[{"cmd":"scroll","dir":"down","amount":99}]"#), Err(ParseError::Step { .. })));
    }

    #[test]
    fn rejects_empty_text_and_keys() {
        assert!(matches!(parse_plan(r#"[{"cmd":"type","text":""}]"#), Err(ParseError::Step { .. })));
        assert!(matches!(parse_plan(r#"[{"cmd":"press","keys":"  "}]"#), Err(ParseError::Step { .. })));
        assert!(matches!(parse_plan(r#"[{"cmd":"open","app":""}]"#), Err(ParseError::Step { .. })));
    }

    #[test]
    fn rejects_bad_scroll_direction() {
        assert!(matches!(parse_plan(r#"[{"cmd":"scroll","dir":"sideways"}]"#), Err(ParseError::Step { .. })));
    }

    #[test]
    fn rejects_non_array_steps() {
        assert!(matches!(parse_plan(r#"{"steps":"click e1"}"#), Err(ParseError::Shape(_))));
        assert!(matches!(parse_plan(r#"{"plan":[]}"#), Err(ParseError::Shape(_))));
    }

    #[test]
    fn reports_failing_step_index() {
        let err = parse_plan(r#"[{"cmd":"done_not"},{"cmd":"done"}]"#);
        assert_eq!(err, Err(ParseError::UnknownCommand { index: 0, name: "done_not".into() }));
        let err = parse_plan(r#"[{"cmd":"press","keys":"a"},{"cmd":"click","target":"x"}]"#);
        assert!(matches!(err, Err(ParseError::Step { index: 1, .. })));
    }

    #[test]
    fn round_trips_through_serde() {
        let plan = ok(r#"[{"cmd":"type","target":"e2","text":"x"},{"cmd":"scroll","dir":"left","amount":2},{"cmd":"done"}]"#);
        let json = serde_json::to_string(&plan).expect("serialize");
        assert_eq!(parse_plan(&json), Ok(plan));
    }

    #[test]
    fn element_id_rules() {
        assert!(is_element_id("e0"));
        assert!(is_element_id("e123"));
        assert!(!is_element_id("E1"));
        assert!(!is_element_id("e1a"));
        assert!(!is_element_id("12"));
    }
}
