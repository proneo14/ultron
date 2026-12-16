//! Key names, chord parsing and the keyboard event sequences they expand to.
//!
//! Everything here is platform independent: it produces [`KeyEvent`]s that the
//! Windows layer turns into `SendInput` records.

use crate::error::{InputError, Result};

/// Most keys a single chord may hold (`ctrl+shift+alt+win+x` is five).
pub const MAX_CHORD_KEYS: usize = 5;
/// Most chords a single key sequence may hold.
pub const MAX_SEQUENCE_CHORDS: usize = 32;

/// A Windows virtual-key code plus whether it is an extended key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    /// Virtual-key code (`VK_*`).
    pub vk: u16,
    /// Needs `KEYEVENTF_EXTENDEDKEY` (arrows, navigation block, right ctrl/alt, ...).
    pub extended: bool,
}

impl Key {
    const fn new(vk: u16) -> Self {
        Key {
            vk,
            extended: is_extended_vk(vk),
        }
    }

    /// True for ctrl, shift, alt and the Windows keys.
    pub fn is_modifier(self) -> bool {
        is_modifier_vk(self.vk)
    }
}

/// Virtual-key codes used by this crate (subset of `VK_*`).
pub mod vk {
    pub const BACK: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const RETURN: u16 = 0x0D;
    pub const SHIFT: u16 = 0x10;
    pub const CONTROL: u16 = 0x11;
    pub const MENU: u16 = 0x12;
    pub const PAUSE: u16 = 0x13;
    pub const CAPITAL: u16 = 0x14;
    pub const ESCAPE: u16 = 0x1B;
    pub const SPACE: u16 = 0x20;
    pub const PRIOR: u16 = 0x21;
    pub const NEXT: u16 = 0x22;
    pub const END: u16 = 0x23;
    pub const HOME: u16 = 0x24;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const SNAPSHOT: u16 = 0x2C;
    pub const INSERT: u16 = 0x2D;
    pub const DELETE: u16 = 0x2E;
    pub const LWIN: u16 = 0x5B;
    pub const RWIN: u16 = 0x5C;
    pub const APPS: u16 = 0x5D;
    pub const SLEEP: u16 = 0x5F;
    pub const NUMPAD0: u16 = 0x60;
    pub const MULTIPLY: u16 = 0x6A;
    pub const ADD: u16 = 0x6B;
    pub const SUBTRACT: u16 = 0x6D;
    pub const DECIMAL: u16 = 0x6E;
    pub const DIVIDE: u16 = 0x6F;
    pub const F1: u16 = 0x70;
    pub const NUMLOCK: u16 = 0x90;
    pub const SCROLL: u16 = 0x91;
    pub const LSHIFT: u16 = 0xA0;
    pub const RSHIFT: u16 = 0xA1;
    pub const LCONTROL: u16 = 0xA2;
    pub const RCONTROL: u16 = 0xA3;
    pub const LMENU: u16 = 0xA4;
    pub const RMENU: u16 = 0xA5;
    pub const BROWSER_BACK: u16 = 0xA6;
    pub const BROWSER_FORWARD: u16 = 0xA7;
    pub const BROWSER_REFRESH: u16 = 0xA8;
    pub const BROWSER_STOP: u16 = 0xA9;
    pub const BROWSER_SEARCH: u16 = 0xAA;
    pub const BROWSER_FAVORITES: u16 = 0xAB;
    pub const BROWSER_HOME: u16 = 0xAC;
    pub const VOLUME_MUTE: u16 = 0xAD;
    pub const VOLUME_DOWN: u16 = 0xAE;
    pub const VOLUME_UP: u16 = 0xAF;
    pub const MEDIA_NEXT_TRACK: u16 = 0xB0;
    pub const MEDIA_PREV_TRACK: u16 = 0xB1;
    pub const MEDIA_STOP: u16 = 0xB2;
    pub const MEDIA_PLAY_PAUSE: u16 = 0xB3;
    pub const LAUNCH_MAIL: u16 = 0xB4;
    pub const LAUNCH_MEDIA_SELECT: u16 = 0xB5;
    pub const LAUNCH_APP1: u16 = 0xB6;
    pub const LAUNCH_APP2: u16 = 0xB7;
    pub const OEM_1: u16 = 0xBA; // ;:
    pub const OEM_PLUS: u16 = 0xBB; // =+
    pub const OEM_COMMA: u16 = 0xBC;
    pub const OEM_MINUS: u16 = 0xBD;
    pub const OEM_PERIOD: u16 = 0xBE;
    pub const OEM_2: u16 = 0xBF; // /?
    pub const OEM_3: u16 = 0xC0; // `~
    pub const OEM_4: u16 = 0xDB; // [{
    pub const OEM_5: u16 = 0xDC; // \|
    pub const OEM_6: u16 = 0xDD; // ]}
    pub const OEM_7: u16 = 0xDE; // '"
}

/// Keys that need `KEYEVENTF_EXTENDEDKEY` so they are not confused with their
/// numpad twins (or so the right-hand modifier is reported).
pub const fn is_extended_vk(code: u16) -> bool {
    matches!(
        code,
        vk::PRIOR
            | vk::NEXT
            | vk::END
            | vk::HOME
            | vk::LEFT
            | vk::UP
            | vk::RIGHT
            | vk::DOWN
            | vk::SNAPSHOT
            | vk::INSERT
            | vk::DELETE
            | vk::LWIN
            | vk::RWIN
            | vk::APPS
            | vk::DIVIDE
            | vk::NUMLOCK
            | vk::RCONTROL
            | vk::RMENU
    ) || (code >= vk::BROWSER_BACK && code <= vk::LAUNCH_APP2)
}

/// True for ctrl, shift, alt and the Windows keys (generic or sided).
pub const fn is_modifier_vk(code: u16) -> bool {
    matches!(
        code,
        vk::SHIFT
            | vk::CONTROL
            | vk::MENU
            | vk::LWIN
            | vk::RWIN
            | vk::LSHIFT
            | vk::RSHIFT
            | vk::LCONTROL
            | vk::RCONTROL
            | vk::LMENU
            | vk::RMENU
    )
}

/// Look up one key by name (case-insensitive). Accepts single characters
/// (`a`, `7`, `;`), common names (`enter`, `pgup`, `f5`, `volumeup`) and their
/// usual spellings with `_`, `-` or spaces (`page_up`, `Volume Up`).
pub fn key_from_name(name: &str) -> Option<Key> {
    let trimmed = name.trim();
    let mut chars = trimmed.chars();
    if let (Some(c), None) = (chars.next(), chars.clone().next()) {
        return key_from_char(c);
    }
    let norm: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .flat_map(char::to_lowercase)
        .collect();
    if norm.is_empty() {
        return None;
    }
    if let Some(k) = function_key(&norm) {
        return Some(k);
    }
    if let Some(k) = numpad_key(&norm) {
        return Some(k);
    }
    let code = match norm.as_str() {
        "ctrl" | "control" | "ctl" => vk::CONTROL,
        "lctrl" | "leftctrl" | "lcontrol" | "leftcontrol" => vk::LCONTROL,
        "rctrl" | "rightctrl" | "rcontrol" | "rightcontrol" => vk::RCONTROL,
        "shift" => vk::SHIFT,
        "lshift" | "leftshift" => vk::LSHIFT,
        "rshift" | "rightshift" => vk::RSHIFT,
        "alt" | "option" => vk::MENU,
        "lalt" | "leftalt" => vk::LMENU,
        "ralt" | "rightalt" | "altgr" => vk::RMENU,
        "win" | "windows" | "super" | "meta" | "cmd" | "command" | "lwin" | "leftwin" | "start" => {
            vk::LWIN
        }
        "rwin" | "rightwin" => vk::RWIN,
        "enter" | "return" | "ret" => vk::RETURN,
        "esc" | "escape" => vk::ESCAPE,
        "tab" => vk::TAB,
        "space" | "spacebar" => vk::SPACE,
        "backspace" | "back" | "bksp" | "bs" => vk::BACK,
        "delete" | "del" => vk::DELETE,
        "insert" | "ins" => vk::INSERT,
        "home" => vk::HOME,
        "end" => vk::END,
        "pageup" | "pgup" | "prior" => vk::PRIOR,
        "pagedown" | "pgdn" | "pgdown" | "next" => vk::NEXT,
        "up" | "uparrow" | "arrowup" => vk::UP,
        "down" | "downarrow" | "arrowdown" => vk::DOWN,
        "left" | "leftarrow" | "arrowleft" => vk::LEFT,
        "right" | "rightarrow" | "arrowright" => vk::RIGHT,
        "capslock" | "caps" => vk::CAPITAL,
        "numlock" => vk::NUMLOCK,
        "scrolllock" => vk::SCROLL,
        "printscreen" | "prtsc" | "prtscn" | "print" | "snapshot" => vk::SNAPSHOT,
        "pause" | "break" => vk::PAUSE,
        "apps" | "contextmenu" | "application" => vk::APPS,
        "sleep" => vk::SLEEP,
        "plus" | "equals" | "equal" => vk::OEM_PLUS,
        "minus" | "hyphen" | "dash" => vk::OEM_MINUS,
        "comma" => vk::OEM_COMMA,
        "period" | "dot" => vk::OEM_PERIOD,
        "slash" | "forwardslash" => vk::OEM_2,
        "backslash" => vk::OEM_5,
        "semicolon" => vk::OEM_1,
        "quote" | "apostrophe" => vk::OEM_7,
        "backtick" | "grave" | "tilde" => vk::OEM_3,
        "lbracket" | "leftbracket" | "openbracket" => vk::OEM_4,
        "rbracket" | "rightbracket" | "closebracket" => vk::OEM_6,
        "multiply" | "nummultiply" => vk::MULTIPLY,
        "add" | "numadd" | "numplus" => vk::ADD,
        "subtract" | "numsubtract" | "numminus" => vk::SUBTRACT,
        "decimal" | "numdecimal" => vk::DECIMAL,
        "divide" | "numdivide" => vk::DIVIDE,
        "volumeup" | "volup" => vk::VOLUME_UP,
        "volumedown" | "voldown" => vk::VOLUME_DOWN,
        "volumemute" | "mute" | "volmute" => vk::VOLUME_MUTE,
        "playpause" | "mediaplaypause" | "play" | "mediaplay" => vk::MEDIA_PLAY_PAUSE,
        "nexttrack" | "medianext" | "medianexttrack" | "nextsong" => vk::MEDIA_NEXT_TRACK,
        "prevtrack" | "previoustrack" | "mediaprev" | "mediaprevious" | "mediaprevtrack"
        | "prevsong" | "previoussong" => vk::MEDIA_PREV_TRACK,
        "stop" | "mediastop" => vk::MEDIA_STOP,
        "browserback" => vk::BROWSER_BACK,
        "browserforward" => vk::BROWSER_FORWARD,
        "browserrefresh" => vk::BROWSER_REFRESH,
        "browserstop" => vk::BROWSER_STOP,
        "browsersearch" => vk::BROWSER_SEARCH,
        "browserfavorites" => vk::BROWSER_FAVORITES,
        "browserhome" => vk::BROWSER_HOME,
        "launchmail" | "mail" => vk::LAUNCH_MAIL,
        "launchmedia" | "mediaselect" => vk::LAUNCH_MEDIA_SELECT,
        "launchapp1" => vk::LAUNCH_APP1,
        "launchapp2" | "calculatorkey" => vk::LAUNCH_APP2,
        _ => return None,
    };
    Some(Key::new(code))
}

/// Key for a single printable character on a US layout, ignoring shift.
fn key_from_char(c: char) -> Option<Key> {
    let code = match c.to_ascii_uppercase() {
        u @ 'A'..='Z' => u as u16,
        d @ '0'..='9' => d as u16,
        ' ' => vk::SPACE,
        ';' | ':' => vk::OEM_1,
        '=' | '+' => vk::OEM_PLUS,
        ',' | '<' => vk::OEM_COMMA,
        '-' | '_' => vk::OEM_MINUS,
        '.' | '>' => vk::OEM_PERIOD,
        '/' | '?' => vk::OEM_2,
        '`' | '~' => vk::OEM_3,
        '[' | '{' => vk::OEM_4,
        '\\' | '|' => vk::OEM_5,
        ']' | '}' => vk::OEM_6,
        '\'' | '"' => vk::OEM_7,
        '*' => vk::MULTIPLY,
        _ => return None,
    };
    Some(Key::new(code))
}

fn function_key(norm: &str) -> Option<Key> {
    let n: u16 = norm.strip_prefix('f')?.parse().ok()?;
    (1..=24).contains(&n).then(|| Key::new(vk::F1 + n - 1))
}

fn numpad_key(norm: &str) -> Option<Key> {
    let rest = norm
        .strip_prefix("numpad")
        .or_else(|| norm.strip_prefix("num"))?;
    let n: u16 = rest.parse().ok()?;
    (n <= 9 && rest.len() == 1).then(|| Key::new(vk::NUMPAD0 + n))
}

/// A set of keys pressed together: modifiers held, then the last key tapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    /// Every key in press order. The last one is the "main" key.
    pub keys: Vec<Key>,
}

impl Chord {
    /// Press events in order, then releases in reverse order.
    pub fn events(&self) -> Vec<KeyEvent> {
        let mut out = Vec::with_capacity(self.keys.len() * 2);
        out.extend(
            self.keys
                .iter()
                .map(|&k| KeyEvent::Vk { key: k, up: false }),
        );
        out.extend(
            self.keys
                .iter()
                .rev()
                .map(|&k| KeyEvent::Vk { key: k, up: true }),
        );
        out
    }
}

/// Parse one chord such as `ctrl+shift+s`, `alt+f4`, `win+r`, `ctrl++` or `enter`.
///
/// Spaces around `+` are ignored. Key names are case-insensitive. A literal
/// `+` key is written as the last element (`ctrl++`) or as `plus`.
pub fn parse_chord(input: &str) -> Result<Chord> {
    let compact: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return Err(InputError::EmptyChord);
    }
    let mut names: Vec<&str> = Vec::new();
    if compact == "+" {
        names.push("+");
    } else if let Some(head) = compact.strip_suffix("++") {
        if head.is_empty() {
            return Err(InputError::BadChord(input.to_string()));
        }
        names.extend(head.split('+'));
        names.push("+");
    } else {
        names.extend(compact.split('+'));
    }
    if names.iter().any(|n| n.is_empty()) {
        return Err(InputError::BadChord(input.to_string()));
    }
    if names.len() > MAX_CHORD_KEYS {
        return Err(InputError::TooManyKeys(input.to_string()));
    }
    let mut keys = Vec::with_capacity(names.len());
    for name in names {
        let key = key_from_name(name).ok_or_else(|| InputError::UnknownKey(name.to_string()))?;
        if keys.contains(&key) {
            return Err(InputError::BadChord(input.to_string()));
        }
        keys.push(key);
    }
    Ok(Chord { keys })
}

/// Parse a sequence of chords separated by whitespace or commas, e.g.
/// `"ctrl+a ctrl+c"`, `"tab, tab, enter"` or `"ctrl + s"`.
pub fn parse_sequence(input: &str) -> Result<Vec<Chord>> {
    // Glue `a + b` into `a+b` so spaces only separate chords.
    let mut glued = String::with_capacity(input.len());
    let mut pending_space = false;
    for c in input.chars() {
        if c.is_whitespace() || c == ',' {
            pending_space = true;
            continue;
        }
        if pending_space {
            let last = glued.chars().last();
            if c != '+' && last != Some('+') && !glued.is_empty() {
                glued.push(' ');
            }
            pending_space = false;
        }
        glued.push(c);
    }
    let chords = glued
        .split(' ')
        .filter(|s| !s.is_empty())
        .map(parse_chord)
        .collect::<Result<Vec<_>>>()?;
    if chords.is_empty() {
        return Err(InputError::EmptyChord);
    }
    if chords.len() > MAX_SEQUENCE_CHORDS {
        return Err(InputError::TooManyKeys(format!("{} chords", chords.len())));
    }
    Ok(chords)
}

/// One keyboard event to inject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    /// A virtual-key press or release.
    Vk { key: Key, up: bool },
    /// One UTF-16 code unit sent with `KEYEVENTF_UNICODE`.
    Unicode { unit: u16, up: bool },
}

/// Expand text into keyboard events.
///
/// Characters go out as `KEYEVENTF_UNICODE` code units, so the active keyboard
/// layout doesn't matter. Characters outside the BMP become surrogate pairs
/// (each unit pressed and released). `\n`, `\r\n` and lone `\r` become the
/// Enter key and `\t` the Tab key, because many controls ignore those as
/// unicode characters.
pub fn text_events(text: &str) -> Vec<KeyEvent> {
    let mut out = Vec::with_capacity(text.len() * 2);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                push_tap(&mut out, Key::new(vk::RETURN));
            }
            '\n' => push_tap(&mut out, Key::new(vk::RETURN)),
            '\t' => push_tap(&mut out, Key::new(vk::TAB)),
            _ => {
                let mut buf = [0u16; 2];
                for &unit in c.encode_utf16(&mut buf).iter() {
                    out.push(KeyEvent::Unicode { unit, up: false });
                    out.push(KeyEvent::Unicode { unit, up: true });
                }
            }
        }
    }
    out
}

fn push_tap(out: &mut Vec<KeyEvent>, key: Key) {
    out.push(KeyEvent::Vk { key, up: false });
    out.push(KeyEvent::Vk { key, up: true });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vks(chord: &Chord) -> Vec<u16> {
        chord.keys.iter().map(|k| k.vk).collect()
    }

    #[test]
    fn single_keys() {
        assert_eq!(vks(&parse_chord("enter").unwrap()), vec![vk::RETURN]);
        assert_eq!(vks(&parse_chord("Escape").unwrap()), vec![vk::ESCAPE]);
        assert_eq!(vks(&parse_chord("a").unwrap()), vec![b'A' as u16]);
        assert_eq!(vks(&parse_chord("Z").unwrap()), vec![b'Z' as u16]);
        assert_eq!(vks(&parse_chord("7").unwrap()), vec![b'7' as u16]);
        assert_eq!(vks(&parse_chord("space").unwrap()), vec![vk::SPACE]);
    }

    #[test]
    fn ctrl_shift_s() {
        let c = parse_chord("ctrl+shift+s").unwrap();
        assert_eq!(vks(&c), vec![vk::CONTROL, vk::SHIFT, b'S' as u16]);
    }

    #[test]
    fn alt_f4_and_win_r() {
        assert_eq!(
            vks(&parse_chord("alt+f4").unwrap()),
            vec![vk::MENU, vk::F1 + 3]
        );
        let c = parse_chord("win+r").unwrap();
        assert_eq!(vks(&c), vec![vk::LWIN, b'R' as u16]);
        assert!(c.keys[0].extended);
    }

    #[test]
    fn case_and_spaces_ignored() {
        assert_eq!(
            parse_chord("CTRL + Shift + S").unwrap(),
            parse_chord("ctrl+shift+s").unwrap()
        );
    }

    #[test]
    fn function_keys_f1_to_f24() {
        assert_eq!(key_from_name("f1").unwrap().vk, 0x70);
        assert_eq!(key_from_name("F12").unwrap().vk, 0x7B);
        assert_eq!(key_from_name("f24").unwrap().vk, 0x87);
        assert!(key_from_name("f0").is_none());
        assert!(key_from_name("f25").is_none());
    }

    #[test]
    fn arrows_are_extended() {
        for name in [
            "up", "down", "left", "right", "pageup", "pgdn", "home", "end", "delete", "insert",
        ] {
            let k = key_from_name(name).unwrap();
            assert!(k.extended, "{name} should be extended");
        }
        assert!(!key_from_name("enter").unwrap().extended);
        assert!(!key_from_name("a").unwrap().extended);
    }

    #[test]
    fn media_and_volume_keys() {
        assert_eq!(key_from_name("volumeup").unwrap().vk, vk::VOLUME_UP);
        assert_eq!(key_from_name("Volume_Down").unwrap().vk, vk::VOLUME_DOWN);
        assert_eq!(key_from_name("volume-up").unwrap().vk, vk::VOLUME_UP);
        assert_eq!(key_from_name("mute").unwrap().vk, vk::VOLUME_MUTE);
        assert_eq!(key_from_name("playpause").unwrap().vk, vk::MEDIA_PLAY_PAUSE);
        assert_eq!(
            key_from_name("next track").unwrap().vk,
            vk::MEDIA_NEXT_TRACK
        );
        assert_eq!(key_from_name("prevtrack").unwrap().vk, vk::MEDIA_PREV_TRACK);
        assert!(key_from_name("volumeup").unwrap().extended);
    }

    #[test]
    fn plus_key() {
        assert_eq!(
            vks(&parse_chord("ctrl++").unwrap()),
            vec![vk::CONTROL, vk::OEM_PLUS]
        );
        assert_eq!(vks(&parse_chord("+").unwrap()), vec![vk::OEM_PLUS]);
        assert_eq!(
            vks(&parse_chord("ctrl+plus").unwrap()),
            vec![vk::CONTROL, vk::OEM_PLUS]
        );
        assert_eq!(
            vks(&parse_chord("ctrl+-").unwrap()),
            vec![vk::CONTROL, vk::OEM_MINUS]
        );
    }

    #[test]
    fn malformed_chords() {
        assert_eq!(parse_chord(""), Err(InputError::EmptyChord));
        assert_eq!(parse_chord("   "), Err(InputError::EmptyChord));
        assert!(matches!(parse_chord("ctrl+"), Err(InputError::BadChord(_))));
        assert!(matches!(parse_chord("+s"), Err(InputError::BadChord(_))));
        assert!(matches!(
            parse_chord("ctrl++s"),
            Err(InputError::BadChord(_))
        ));
        assert!(matches!(parse_chord("++"), Err(InputError::BadChord(_))));
        assert!(matches!(
            parse_chord("ctrl+ctrl"),
            Err(InputError::BadChord(_))
        ));
    }

    #[test]
    fn unknown_key_named() {
        assert_eq!(
            parse_chord("ctrl+banana"),
            Err(InputError::UnknownKey("banana".into()))
        );
    }

    #[test]
    fn too_many_keys() {
        assert!(matches!(
            parse_chord("ctrl+shift+alt+win+a+b"),
            Err(InputError::TooManyKeys(_))
        ));
        assert!(parse_chord("ctrl+shift+alt+win+a").is_ok());
    }

    #[test]
    fn chord_events_press_then_release_reversed() {
        let ev = parse_chord("ctrl+shift+s").unwrap().events();
        let order: Vec<(u16, bool)> = ev
            .iter()
            .map(|e| match e {
                KeyEvent::Vk { key, up } => (key.vk, *up),
                KeyEvent::Unicode { .. } => panic!("unexpected unicode"),
            })
            .collect();
        assert_eq!(
            order,
            vec![
                (vk::CONTROL, false),
                (vk::SHIFT, false),
                (b'S' as u16, false),
                (b'S' as u16, true),
                (vk::SHIFT, true),
                (vk::CONTROL, true),
            ]
        );
    }

    #[test]
    fn sequences() {
        let s = parse_sequence("ctrl+a ctrl+c").unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(vks(&s[1]), vec![vk::CONTROL, b'C' as u16]);
        let s = parse_sequence("tab, tab,enter").unwrap();
        assert_eq!(s.len(), 3);
        let s = parse_sequence("ctrl + shift + esc").unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(vks(&s[0]), vec![vk::CONTROL, vk::SHIFT, vk::ESCAPE]);
        assert_eq!(parse_sequence(" , "), Err(InputError::EmptyChord));
    }

    #[test]
    fn sequence_limit() {
        let many = vec!["tab"; MAX_SEQUENCE_CHORDS + 1].join(" ");
        assert!(matches!(
            parse_sequence(&many),
            Err(InputError::TooManyKeys(_))
        ));
    }

    #[test]
    fn modifiers_detected() {
        for name in ["ctrl", "shift", "alt", "win", "rctrl", "ralt", "lshift"] {
            assert!(key_from_name(name).unwrap().is_modifier(), "{name}");
        }
        assert!(!key_from_name("a").unwrap().is_modifier());
        assert!(key_from_name("rctrl").unwrap().extended);
        assert!(!key_from_name("lctrl").unwrap().extended);
    }

    #[test]
    fn numpad_and_punctuation() {
        assert_eq!(key_from_name("numpad5").unwrap().vk, vk::NUMPAD0 + 5);
        assert_eq!(key_from_name("num0").unwrap().vk, vk::NUMPAD0);
        assert!(key_from_name("numpad10").is_none());
        assert_eq!(key_from_name(";").unwrap().vk, vk::OEM_1);
        assert_eq!(key_from_name("backslash").unwrap().vk, vk::OEM_5);
        assert_eq!(key_from_name("/").unwrap().vk, vk::OEM_2);
        assert!(key_from_name("divide").unwrap().extended);
    }

    #[test]
    fn text_ascii() {
        let ev = text_events("hi");
        assert_eq!(
            ev,
            vec![
                KeyEvent::Unicode {
                    unit: 'h' as u16,
                    up: false
                },
                KeyEvent::Unicode {
                    unit: 'h' as u16,
                    up: true
                },
                KeyEvent::Unicode {
                    unit: 'i' as u16,
                    up: false
                },
                KeyEvent::Unicode {
                    unit: 'i' as u16,
                    up: true
                },
            ]
        );
    }

    #[test]
    fn text_surrogate_pairs() {
        // U+1F600 GRINNING FACE = D83D DE00
        let ev = text_events("\u{1F600}");
        assert_eq!(
            ev,
            vec![
                KeyEvent::Unicode {
                    unit: 0xD83D,
                    up: false
                },
                KeyEvent::Unicode {
                    unit: 0xD83D,
                    up: true
                },
                KeyEvent::Unicode {
                    unit: 0xDE00,
                    up: false
                },
                KeyEvent::Unicode {
                    unit: 0xDE00,
                    up: true
                },
            ]
        );
    }

    #[test]
    fn text_newlines_and_tabs() {
        let enter = Key::new(vk::RETURN);
        for s in ["a\nb", "a\r\nb", "a\rb"] {
            let ev = text_events(s);
            assert_eq!(ev.len(), 6, "{s:?}");
            assert_eq!(
                ev[2],
                KeyEvent::Vk {
                    key: enter,
                    up: false
                }
            );
            assert_eq!(
                ev[3],
                KeyEvent::Vk {
                    key: enter,
                    up: true
                }
            );
        }
        let ev = text_events("\t");
        assert_eq!(
            ev[0],
            KeyEvent::Vk {
                key: Key::new(vk::TAB),
                up: false
            }
        );
    }

    #[test]
    fn text_non_latin_bmp() {
        let ev = text_events("é日");
        assert_eq!(ev.len(), 4);
        assert_eq!(
            ev[0],
            KeyEvent::Unicode {
                unit: 0x00E9,
                up: false
            }
        );
        assert_eq!(
            ev[2],
            KeyEvent::Unicode {
                unit: 0x65E5,
                up: false
            }
        );
        assert!(text_events("").is_empty());
    }
}
