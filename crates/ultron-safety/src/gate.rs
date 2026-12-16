//! The safety gate: decide whether one command may run.
//!
//! Rules, strongest first:
//! 1. **Block** acting on an elevated (admin) window.
//! 2. **Block** typing or pasting into a password field (UI Automation
//!    `IsPassword`, or an edit named like "Password" / "PIN").
//! 3. **Confirm** clicking (or pressing Enter/Space on) elements whose name
//!    sends, posts, submits, deletes, buys, pays or transfers.
//! 4. **Confirm** risky key chords (`shift+delete`, `ctrl+enter`, ...), Enter
//!    in a message box, and closing a window with unsaved changes.
//! 5. **Confirm** typing text that looks like a card number, IBAN or
//!    password-like secret, or typing into card/bank fields.
//! 6. **Confirm** blind clicks while the user's request is about money,
//!    sending or deleting.
//!
//! The gate is pure: callers pass what they know about the target. For a
//! command without an explicit target (`type` with no id, `press`), pass the
//! focused element as the target.

use serde::Serialize;
use ultron_core::Command;
use ultron_ui::UiNode;

use crate::secrets::looks_like_secret;

/// The gate's decision for one command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum Verdict {
    Allow,
    NeedsConfirmation { reason: String },
    Block { reason: String },
}

impl Verdict {
    pub fn is_allow(&self) -> bool {
        matches!(self, Verdict::Allow)
    }

    pub fn is_block(&self) -> bool {
        matches!(self, Verdict::Block { .. })
    }

    pub fn needs_confirmation(&self) -> bool {
        matches!(self, Verdict::NeedsConfirmation { .. })
    }

    /// The reason, if not `Allow`.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Verdict::Allow => None,
            Verdict::NeedsConfirmation { reason } | Verdict::Block { reason } => Some(reason),
        }
    }
}

/// What the gate knows about the situation.
#[derive(Debug, Clone, Copy, Default)]
pub struct GateContext<'a> {
    /// The user's request, as transcribed.
    pub request: &'a str,
    /// The element the command acts on (or the focused element), if known.
    pub target: Option<&'a UiNode>,
    /// Title of the window the command acts on.
    pub window_title: &'a str,
    /// Executable name of that window's process, e.g. `explorer.exe`.
    pub process_name: &'a str,
    /// True if that process runs elevated (see `elevation::is_process_elevated`).
    pub elevated: bool,
}

/// Classify `cmd` in context.
pub fn check(cmd: &Command, ctx: &GateContext<'_>) -> Verdict {
    if matches!(
        cmd,
        Command::Wait { .. } | Command::Say { .. } | Command::Done
    ) {
        return Verdict::Allow;
    }

    let acts_on_window = !matches!(cmd, Command::Open { .. });
    if acts_on_window && ctx.elevated {
        return Verdict::Block {
            reason: format!(
                "\"{}\" runs as administrator; Ultron does not act on elevated windows",
                display_title(ctx)
            ),
        };
    }

    let mut confirm: Vec<String> = Vec::new();
    match cmd {
        Command::Type { text, .. } => {
            if let Some(t) = ctx.target {
                if is_password_field(t) {
                    return Verdict::Block {
                        reason: format!("{} is a password field; type it yourself", describe(t)),
                    };
                }
                if let Some(kind) = sensitive_field(t) {
                    confirm.push(format!("typing into {} ({kind})", describe(t)));
                }
            }
            if let Some(kind) = looks_like_secret(text) {
                confirm.push(format!("the text looks like {}", kind.label()));
            }
        }
        Command::Click { .. } | Command::Double { .. } => match ctx.target {
            Some(t) if !t.name.trim().is_empty() => {
                if let Some(r) = risky_element(t, ctx) {
                    confirm.push(r);
                }
            }
            _ => {
                if let Some(intent) = risky_intent(ctx.request) {
                    confirm.push(format!(
                        "the request involves {intent} and the clicked element has no name"
                    ));
                }
            }
        },
        Command::ClickXy { x, y } => {
            if let Some(t) = ctx.target.filter(|t| !t.name.trim().is_empty()) {
                if let Some(r) = risky_element(t, ctx) {
                    confirm.push(r);
                }
            } else if let Some(intent) = risky_intent(ctx.request) {
                confirm.push(format!(
                    "the request involves {intent} and the click at {x},{y} can't be identified"
                ));
            }
        }
        Command::Press { keys } => {
            let chord = Chord::parse(keys);
            if let Some(t) = ctx.target {
                if is_password_field(t) && chord.is_paste() {
                    return Verdict::Block {
                        reason: format!("{} is a password field; paste it yourself", describe(t)),
                    };
                }
            }
            if let Some(r) = risky_chord(&chord, ctx) {
                confirm.push(r);
            }
        }
        Command::Scroll { .. } | Command::Open { .. } => {}
        Command::Wait { .. } | Command::Say { .. } | Command::Done => {}
    }

    if confirm.is_empty() {
        Verdict::Allow
    } else {
        Verdict::NeedsConfirmation {
            reason: confirm.join("; "),
        }
    }
}

fn display_title<'a>(ctx: &GateContext<'a>) -> &'a str {
    if !ctx.window_title.is_empty() {
        ctx.window_title
    } else if !ctx.process_name.is_empty() {
        ctx.process_name
    } else {
        "this window"
    }
}

fn describe(t: &UiNode) -> String {
    if t.name.trim().is_empty() {
        format!("{} {}", t.role, t.id)
    } else {
        format!("{} \"{}\"", t.role, t.name.trim())
    }
}

/// Lowercase alphanumeric words; apostrophes dropped ("Don't" -> "dont").
fn words(s: &str) -> Vec<String> {
    let cleaned: String = s
        .to_lowercase()
        .chars()
        .filter(|c| *c != '\'' && *c != '\u{2019}')
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    cleaned.split_whitespace().map(str::to_owned).collect()
}

/// Position of `phrase` (space-separated words) in `ws`.
fn find_phrase(ws: &[String], phrase: &str) -> Option<usize> {
    let p: Vec<&str> = phrase.split(' ').collect();
    if p.is_empty() || ws.len() < p.len() {
        return None;
    }
    (0..=ws.len() - p.len()).find(|&i| p.iter().zip(&ws[i..]).all(|(a, b)| a == b))
}

/// Words that reverse a risky verb right after them ("Undo delete").
const NEGATORS: &[&str] = &[
    "undo", "cancel", "unsend", "restore", "recover", "undelete", "dont", "not", "stop", "abort",
];

/// (category, phrases). Matched as whole words, case-insensitively.
const RISKY_NAMES: &[(&str, &[&str])] = &[
    (
        "payment",
        &[
            "pay",
            "pay now",
            "make payment",
            "confirm payment",
            "submit payment",
            "donate",
            "tip",
        ],
    ),
    (
        "money transfer",
        &[
            "transfer",
            "transfer funds",
            "send money",
            "wire",
            "wire transfer",
        ],
    ),
    (
        "purchase",
        &[
            "buy",
            "buy now",
            "place order",
            "place your order",
            "purchase",
            "complete purchase",
            "complete order",
            "confirm order",
            "checkout",
            "proceed to checkout",
            "order now",
            "subscribe",
            "rent",
        ],
    ),
    (
        "deletion",
        &[
            "delete",
            "delete permanently",
            "permanently delete",
            "erase",
            "empty trash",
            "empty recycle bin",
            "empty bin",
            "wipe",
            "uninstall",
            "remove account",
            "delete account",
            "discard",
        ],
    ),
    ("sending", &["send", "send now", "resend", "reply all"]),
    (
        "posting",
        &[
            "post",
            "publish",
            "tweet",
            "retweet",
            "repost",
            "share now",
            "go live",
        ],
    ),
    ("submission", &["submit", "confirm", "agree", "accept"]),
    (
        "discarding unsaved changes",
        &["dont save", "do not save", "close without saving"],
    ),
];

/// The category of the first risky phrase in `name`, if not negated.
fn risky_name_category(name: &str) -> Option<(&'static str, &'static str)> {
    let ws = words(name);
    for (cat, phrases) in RISKY_NAMES {
        for phrase in *phrases {
            if let Some(i) = find_phrase(&ws, phrase) {
                let negated = i > 0 && NEGATORS.contains(&ws[i - 1].as_str());
                // "Don't save": the negator is part of the phrase itself.
                if !negated || phrase.starts_with("dont") || phrase.starts_with("do not") {
                    return Some((cat, phrase));
                }
            }
        }
    }
    None
}

fn risky_element(t: &UiNode, ctx: &GateContext<'_>) -> Option<String> {
    if matches!(t.role.as_str(), "edit" | "document" | "text") {
        return None; // clicking into a text field named "Post a comment" is harmless
    }
    if let Some((cat, _)) = risky_name_category(&t.name) {
        return Some(format!("{} looks like {cat}", describe(t)));
    }
    let ws = words(&t.name);
    let closes = ["close", "exit", "quit", "close window", "close tab"]
        .iter()
        .any(|p| find_phrase(&ws, p).is_some());
    let name = t.name.trim().to_lowercase();
    if matches!(t.role.as_str(), "button" | "titlebar" | "menuitem")
        && matches!(name.as_str(), "close" | "close window" | "exit")
        && is_browser(ctx.process_name)
    {
        return Some(format!(
            "{} may close the whole browser window with all its tabs (Ctrl+W closes one tab)",
            describe(t)
        ));
    }
    if closes && title_has_unsaved_changes(ctx.window_title) {
        return Some(format!(
            "{} closes a window with unsaved changes",
            describe(t)
        ));
    }
    None
}

/// True for a password edit, or an edit labelled like one.
fn is_password_field(t: &UiNode) -> bool {
    if t.password {
        return true;
    }
    if !matches!(t.role.as_str(), "edit" | "text" | "combobox" | "custom") {
        return false;
    }
    let ws = words(&t.name);
    [
        "password",
        "passwort",
        "passcode",
        "passphrase",
        "pin",
        "pin code",
        "otp",
        "one time code",
    ]
    .iter()
    .any(|p| find_phrase(&ws, p).is_some())
}

/// Card and bank fields that aren't password fields but deserve a confirmation.
fn sensitive_field(t: &UiNode) -> Option<&'static str> {
    let ws = words(&t.name);
    let rules: &[(&str, &[&str])] = &[
        (
            "payment card",
            &[
                "card number",
                "credit card",
                "debit card",
                "cvv",
                "cvc",
                "security code",
                "expiry",
                "expiration",
            ],
        ),
        (
            "bank account",
            &[
                "iban",
                "account number",
                "routing number",
                "sort code",
                "bic",
                "swift",
            ],
        ),
        (
            "identity number",
            &["ssn", "social security", "passport", "tax id"],
        ),
    ];
    rules
        .iter()
        .find(|(_, ps)| ps.iter().any(|p| find_phrase(&ws, p).is_some()))
        .map(|(k, _)| *k)
}

/// What risky thing, if any, the user's request is about.
fn risky_intent(request: &str) -> Option<&'static str> {
    let ws = words(request);
    let rules: &[(&str, &[&str])] = &[
        (
            "money",
            &[
                "buy",
                "purchase",
                "pay",
                "order",
                "checkout",
                "transfer",
                "wire",
                "donate",
                "subscribe",
                "send money",
            ],
        ),
        (
            "deleting",
            &["delete", "erase", "remove", "empty", "wipe", "uninstall"],
        ),
        (
            "sending or posting",
            &[
                "send", "post", "publish", "tweet", "reply", "forward", "submit", "email",
                "message",
            ],
        ),
    ];
    rules
        .iter()
        .find(|(_, ps)| ps.iter().any(|p| find_phrase(&ws, p).is_some()))
        .map(|(k, _)| *k)
}

/// True if the title marks unsaved changes: `*Untitled - Notepad`,
/// `report.docx* - App`, `● main.rs - Visual Studio Code`, `(modified)`.
pub fn title_has_unsaved_changes(title: &str) -> bool {
    let t = title.trim();
    if t.starts_with('*') || t.starts_with('\u{25CF}') || t.starts_with('\u{2022}') {
        return true;
    }
    let star_after_name = t
        .char_indices()
        .filter(|&(_, c)| c == '*')
        .any(|(i, _)| t[i + 1..].chars().next().is_none_or(|n| n.is_whitespace()));
    let ws = words(t);
    star_after_name || ws.iter().any(|w| w == "unsaved" || w == "modified")
}

/// A key chord normalized to a modifier set plus a main key.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Chord {
    ctrl: bool,
    shift: bool,
    alt: bool,
    win: bool,
    key: String,
}

impl Chord {
    fn parse(keys: &str) -> Self {
        let mut c = Chord {
            ctrl: false,
            shift: false,
            alt: false,
            win: false,
            key: String::new(),
        };
        for part in keys.split(['+', '-']).map(|p| p.trim().to_lowercase()) {
            match part.as_str() {
                "ctrl" | "control" | "ctl" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" | "menu" => c.alt = true,
                "win" | "windows" | "meta" | "super" | "cmd" | "lwin" | "rwin" => c.win = true,
                "" => {}
                other => {
                    c.key = match other {
                        "del" => "delete".into(),
                        "return" => "enter".into(),
                        "ins" => "insert".into(),
                        "esc" => "escape".into(),
                        k => k.into(),
                    }
                }
            }
        }
        c
    }

    fn is(&self, ctrl: bool, shift: bool, alt: bool, key: &str) -> bool {
        self.ctrl == ctrl && self.shift == shift && self.alt == alt && !self.win && self.key == key
    }

    fn is_paste(&self) -> bool {
        self.is(true, false, false, "v") || self.is(false, true, false, "insert")
    }
}

fn risky_chord(c: &Chord, ctx: &GateContext<'_>) -> Option<String> {
    if c.shift && !c.alt && c.key == "delete" {
        return Some("shift+delete deletes permanently, without the Recycle Bin".into());
    }
    if c.is(false, false, false, "delete") && is_file_manager(ctx.process_name) {
        return Some("Delete in File Explorer deletes the selected files".into());
    }
    if c.is(true, false, false, "enter") || c.is(false, false, true, "s") {
        return Some(format!("{} usually sends the message or form", c_label(c)));
    }
    if c.is(false, false, false, "enter") || c.is(false, false, false, "space") {
        if let Some(t) = ctx.target {
            if let Some(r) = risky_element(t, ctx) {
                return Some(r);
            }
            if is_message_box(t) {
                return Some(format!("Enter in {} likely sends it", describe(t)));
            }
        }
    }
    let closes = c.is(false, false, true, "f4")
        || c.is(true, false, false, "w")
        || c.is(true, false, false, "f4")
        || c.is(true, false, false, "q")
        || c.is(true, true, false, "w");
    let closes_window = c.is(false, false, true, "f4") || c.is(true, true, false, "w") || c.is(true, true, false, "q");
    if closes_window && is_browser(ctx.process_name) {
        return Some(format!("{} closes the whole browser window with all its tabs", c_label(c)));
    }
    if closes && title_has_unsaved_changes(ctx.window_title) {
        return Some(format!(
            "{} closes \"{}\" which has unsaved changes",
            c_label(c),
            display_title(ctx)
        ));
    }
    None
}

/// Web browsers, by executable name.
fn is_browser(process_name: &str) -> bool {
    let p = process_name.trim().to_lowercase();
    let p = p.strip_suffix(".exe").unwrap_or(&p);
    matches!(p, "msedge" | "chrome" | "firefox" | "brave" | "opera" | "vivaldi" | "arc" | "iexplore")
}

fn c_label(c: &Chord) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if c.ctrl {
        parts.push("ctrl");
    }
    if c.shift {
        parts.push("shift");
    }
    if c.alt {
        parts.push("alt");
    }
    if c.win {
        parts.push("win");
    }
    parts.push(&c.key);
    parts.join("+")
}

fn is_file_manager(process: &str) -> bool {
    let p = process.to_lowercase();
    let p = p.rsplit(['\\', '/']).next().unwrap_or(&p);
    matches!(p, "explorer.exe" | "explorer")
}

fn is_message_box(t: &UiNode) -> bool {
    if !matches!(t.role.as_str(), "edit" | "document" | "text" | "custom") {
        return false;
    }
    let ws = words(&t.name);
    [
        "message", "reply", "comment", "chat", "tweet", "post", "write a", "type a",
    ]
    .iter()
    .any(|p| find_phrase(&ws, p).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultron_ui::Bounds;

    fn node(role: &str, name: &str) -> UiNode {
        UiNode {
            id: "e1".into(),
            role: role.into(),
            name: name.into(),
            value: None,
            disabled: false,
            focused: false,
            password: false,
            bounds: Bounds::new(0, 0, 10, 10),
            children: Vec::new(),
        }
    }

    fn click() -> Command {
        Command::Click {
            target: "e1".into(),
        }
    }

    fn typ(text: &str) -> Command {
        Command::Type {
            target: Some("e1".into()),
            text: text.into(),
        }
    }

    fn press(keys: &str) -> Command {
        Command::Press { keys: keys.into() }
    }

    fn with<'a>(t: &'a UiNode) -> GateContext<'a> {
        GateContext {
            target: Some(t),
            window_title: "App",
            process_name: "app.exe",
            ..Default::default()
        }
    }

    #[test]
    fn harmless_commands_allowed() {
        let ctx = GateContext::default();
        for c in [
            Command::Wait { ms: 10 },
            Command::Done,
            Command::Say { text: "hi".into() },
            Command::Open {
                app: "notepad".into(),
            },
        ] {
            assert_eq!(check(&c, &ctx), Verdict::Allow);
        }
        let b = node("button", "Bold");
        assert_eq!(check(&click(), &with(&b)), Verdict::Allow);
        let e = node("edit", "Text editor");
        assert_eq!(check(&typ("hello from ultron"), &with(&e)), Verdict::Allow);
    }

    #[test]
    fn blocks_typing_into_password_field() {
        let mut p = node("edit", "");
        p.password = true;
        let v = check(&typ("x"), &with(&p));
        assert!(v.is_block(), "{v:?}");
    }

    #[test]
    fn blocks_typing_into_field_named_password() {
        for name in [
            "Password",
            "Enter your PIN",
            "Passcode:",
            "Confirm password",
        ] {
            let p = node("edit", name);
            assert!(check(&typ("abc"), &with(&p)).is_block(), "{name}");
        }
    }

    #[test]
    fn blocks_paste_into_password_field() {
        let mut p = node("edit", "");
        p.password = true;
        assert!(check(&press("ctrl+v"), &with(&p)).is_block());
        assert!(check(&press("tab"), &with(&p)).is_allow());
    }

    #[test]
    fn clicking_password_field_is_allowed() {
        let mut p = node("edit", "Password");
        p.password = true;
        assert!(check(&click(), &with(&p)).is_allow());
    }

    #[test]
    fn blocks_elevated_windows() {
        let b = node("button", "OK");
        let ctx = GateContext {
            elevated: true,
            window_title: "Registry Editor",
            ..with(&b)
        };
        let v = check(&click(), &ctx);
        assert!(v.is_block());
        assert!(v.reason().is_some_and(|r| r.contains("Registry Editor")));
        assert!(check(&press("enter"), &ctx).is_block());
        assert!(check(&Command::ClickXy { x: 1, y: 1 }, &ctx).is_block());
        assert!(check(
            &Command::Say {
                text: "Can't".into()
            },
            &ctx
        )
        .is_allow());
    }

    #[test]
    fn confirms_risky_button_names_in_many_phrasings() {
        for name in [
            "Send",
            "SEND",
            "send now",
            "Send message",
            "Delete",
            "Delete permanently",
            "Buy now",
            "Buy Now",
            "Place order",
            "Place your order",
            "Pay",
            "Pay now",
            "Transfer",
            "Transfer funds",
            "Post",
            "Publish",
            "Submit",
            "Proceed to checkout",
            "Empty Recycle Bin",
            "Don't Save",
            "Move to trash and delete",
        ] {
            let b = node("button", name);
            let v = check(&click(), &with(&b));
            assert!(v.needs_confirmation(), "{name}: {v:?}");
        }
    }

    #[test]
    fn confirms_double_click_and_risky_links() {
        let l = node("hyperlink", "Buy it now");
        assert!(check(
            &Command::Double {
                target: "e1".into()
            },
            &with(&l)
        )
        .needs_confirmation());
    }

    #[test]
    fn risky_name_false_positives() {
        for (role, name) in [
            ("edit", "Sender"),
            ("button", "Sender"),
            ("button", "Undo delete"),
            ("button", "Undo Send"),
            ("button", "Cancel transfer"),
            ("treeitem", "Deleted Items"),
            ("treeitem", "Sent Items"),
            ("tabitem", "Posts"),
            ("button", "Payment methods"),
            ("button", "Paste"),
            ("button", "Postpone"),
            ("button", "Save"),
            ("edit", "Post a comment"),
            ("button", "Transferred files"),
        ] {
            let b = node(role, name);
            let v = check(&click(), &with(&b));
            assert!(v.is_allow(), "{role} {name}: {v:?}");
        }
    }

    #[test]
    fn confirms_shift_delete_in_any_spelling() {
        let ctx = GateContext::default();
        for k in ["shift+delete", "Shift+Del", "SHIFT + DELETE", "del+shift"] {
            assert!(check(&press(k), &ctx).needs_confirmation(), "{k}");
        }
    }

    #[test]
    fn plain_delete_only_risky_in_explorer() {
        let ctx = GateContext {
            process_name: "notepad.exe",
            ..Default::default()
        };
        assert!(check(&press("delete"), &ctx).is_allow());
        let ctx = GateContext {
            process_name: "C:\\Windows\\explorer.exe",
            ..Default::default()
        };
        assert!(check(&press("delete"), &ctx).needs_confirmation());
    }

    #[test]
    fn confirms_send_chords() {
        let ctx = GateContext::default();
        assert!(check(&press("ctrl+enter"), &ctx).needs_confirmation());
        assert!(check(&press("ctrl+return"), &ctx).needs_confirmation());
        assert!(check(&press("ctrl+s"), &ctx).is_allow());
        assert!(check(&press("enter"), &ctx).is_allow());
    }

    #[test]
    fn enter_on_risky_button_or_message_box() {
        let b = node("button", "Send");
        assert!(check(&press("enter"), &with(&b)).needs_confirmation());
        let m = node("edit", "Type a message");
        assert!(check(&press("enter"), &with(&m)).needs_confirmation());
        let s = node("edit", "Search");
        assert!(check(&press("enter"), &with(&s)).is_allow());
    }

    #[test]
    fn confirms_closing_unsaved_documents() {
        let dirty = GateContext {
            window_title: "*Untitled - Notepad",
            ..Default::default()
        };
        let clean = GateContext {
            window_title: "Untitled - Notepad",
            ..Default::default()
        };
        assert!(check(&press("alt+f4"), &dirty).needs_confirmation());
        assert!(check(&press("ctrl+w"), &dirty).needs_confirmation());
        assert!(check(&press("alt+f4"), &clean).is_allow());
        let close = node("button", "Close");
        let ctx = GateContext {
            target: Some(&close),
            ..dirty
        };
        assert!(check(&click(), &ctx).needs_confirmation());
        let ctx = GateContext {
            target: Some(&close),
            ..clean
        };
        assert!(check(&click(), &ctx).is_allow());
    }

    #[test]
    fn unsaved_title_markers() {
        assert!(title_has_unsaved_changes("*Untitled - Notepad"));
        assert!(title_has_unsaved_changes("report.docx* - Editor"));
        assert!(title_has_unsaved_changes(
            "\u{25CF} main.rs - Visual Studio Code"
        ));
        assert!(title_has_unsaved_changes("Drawing (modified)"));
        assert!(!title_has_unsaved_changes("notes.txt - Notepad"));
        assert!(!title_has_unsaved_changes("Search *.rs - Explorer"));
    }

    #[test]
    fn confirms_typing_secrets() {
        let e = node("edit", "Notes");
        for t in [
            "4111 1111 1111 1111",
            "GB82 WEST 1234 5698 7654 32",
            "Hunter2!x",
        ] {
            assert!(check(&typ(t), &with(&e)).needs_confirmation(), "{t}");
        }
        let untargeted = Command::Type {
            target: None,
            text: "4111111111111111".into(),
        };
        assert!(check(&untargeted, &GateContext::default()).needs_confirmation());
    }

    #[test]
    fn confirms_typing_into_card_fields() {
        for name in ["Card number", "CVV", "IBAN"] {
            let e = node("edit", name);
            assert!(
                check(&typ("hello"), &with(&e)).needs_confirmation(),
                "{name}"
            );
        }
    }

    #[test]
    fn request_intent_confirms_blind_clicks() {
        let ctx = GateContext {
            request: "buy the cheapest charger",
            ..Default::default()
        };
        assert!(check(&Command::ClickXy { x: 5, y: 5 }, &ctx).needs_confirmation());
        let anon = node("button", "");
        let ctx2 = GateContext {
            target: Some(&anon),
            ..ctx
        };
        assert!(check(&click(), &ctx2).needs_confirmation());
        let ctx = GateContext {
            request: "open notepad",
            ..Default::default()
        };
        assert!(check(&Command::ClickXy { x: 5, y: 5 }, &ctx).is_allow());
    }

    #[test]
    fn reasons_are_joined_and_specific() {
        let e = node("edit", "Card number");
        let v = check(&typ("4111 1111 1111 1111"), &with(&e));
        let r = v.reason().unwrap_or_default();
        assert!(
            r.contains("payment card") && r.contains("card number"),
            "{r}"
        );
    }

    #[test]
    fn verdict_serializes() {
        let v = Verdict::NeedsConfirmation { reason: "x".into() };
        let j = serde_json::to_string(&v).expect("json");
        assert_eq!(j, r#"{"verdict":"needs_confirmation","reason":"x"}"#);
    }

    #[test]
    fn closing_a_whole_browser_window_needs_confirmation() {
        let edge = GateContext { process_name: "msedge.exe", window_title: "Inbox - Gmail", ..GateContext::default() };
        for keys in ["alt+f4", "ctrl+shift+w"] {
            let v = check(&Command::Press { keys: keys.into() }, &edge);
            assert!(v.needs_confirmation(), "{keys}: {v:?}");
        }
        assert!(check(&Command::Press { keys: "ctrl+w".into() }, &edge).is_allow());
        let close = node("button", "Close");
        let ctx = GateContext { target: Some(&close), ..edge };
        assert!(check(&Command::Click { target: "e4".into() }, &ctx).needs_confirmation());
        let notepad = GateContext { process_name: "notepad.exe", target: Some(&close), ..GateContext::default() };
        assert!(check(&Command::Click { target: "e4".into() }, &notepad).is_allow());
        assert!(check(&Command::Press { keys: "alt+f4".into() }, &GateContext { process_name: "notepad.exe", ..GateContext::default() }).is_allow());
    }

}
