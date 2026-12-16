//! Instant commands: simple requests handled without a model.
//!
//! [`parse_instant`] recognises short transcripts such as "open spotify",
//! "volume up 20" or "stop". Anything it isn't sure about returns `None` and
//! goes to the planner, so it errs on the side of falling through.

/// Change to the system volume. Amounts are percentage points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeChange {
    /// Up by this many points, or the executor's default step.
    Up(Option<u32>),
    Down(Option<u32>),
    /// Set to this level, 0..=100.
    Set(u32),
    Mute,
    Unmute,
}

/// Media keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
    Stop,
}

/// A request that runs without the planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstantAction {
    /// Launch an app (or focus it if running).
    Open { app: String },
    /// Close an app's windows, or the foreground window when `app` is `None`.
    Close { app: Option<String> },
    /// Bring a running app to the front.
    SwitchTo { app: String },
    /// Minimize an app, or the foreground window.
    Minimize { app: Option<String> },
    /// Maximize an app, or the foreground window.
    Maximize { app: Option<String> },
    Volume(VolumeChange),
    Media(MediaKey),
    /// Stop whatever Ultron is doing.
    Kill,
}

impl InstantAction {
    /// Short text for the overlay and logs.
    pub fn describe(&self) -> String {
        let target = |a: &Option<String>| a.clone().unwrap_or_else(|| "window".into());
        match self {
            Self::Open { app } => format!("open {app}"),
            Self::Close { app } => format!("close {}", target(app)),
            Self::SwitchTo { app } => format!("switch to {app}"),
            Self::Minimize { app } => format!("minimize {}", target(app)),
            Self::Maximize { app } => format!("maximize {}", target(app)),
            Self::Volume(VolumeChange::Up(n)) => format!("volume up{}", amount(*n)),
            Self::Volume(VolumeChange::Down(n)) => format!("volume down{}", amount(*n)),
            Self::Volume(VolumeChange::Set(n)) => format!("volume {n}%"),
            Self::Volume(VolumeChange::Mute) => "mute".into(),
            Self::Volume(VolumeChange::Unmute) => "unmute".into(),
            Self::Media(MediaKey::PlayPause) => "play/pause".into(),
            Self::Media(MediaKey::Next) => "next track".into(),
            Self::Media(MediaKey::Previous) => "previous track".into(),
            Self::Media(MediaKey::Stop) => "stop media".into(),
            Self::Kill => "stop".into(),
        }
    }
}

fn amount(n: Option<u32>) -> String {
    n.map(|n| format!(" {n}%")).unwrap_or_default()
}

/// Recognise an instant command in a transcript, or `None` for the planner.
pub fn parse_instant(transcript: &str) -> Option<InstantAction> {
    let words = normalize(transcript);
    let mut t: Vec<&str> = words.iter().map(String::as_str).collect();
    strip_fillers(&mut t);
    if t.is_empty() || t.len() > 10 {
        return None;
    }
    kill(&t)
        .or_else(|| media(&t))
        .or_else(|| volume(&t))
        .or_else(|| window_op(&t))
        .or_else(|| close(&t))
        .or_else(|| switch_to(&t))
        .or_else(|| open(&t))
}

/// Lowercase words; punctuation becomes spaces, `%` becomes "percent".
fn normalize(s: &str) -> Vec<String> {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '%' {
            out.push_str(" percent ");
        } else if c.is_alphanumeric() || c == '\'' {
            out.extend(c.to_lowercase());
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().map(|w| w.trim_matches('\'').to_owned()).filter(|w| !w.is_empty()).collect()
}

const LEADING: &[&[&str]] = &[
    &["hey"], &["hi"], &["hello"], &["ok"], &["okay"], &["yo"], &["ultron"], &["please"],
    &["um"], &["uh"], &["so"], &["just"], &["kindly"], &["now"], &["and"],
    &["could", "you"], &["can", "you"], &["would", "you"], &["will", "you"],
    &["i", "want", "you", "to"], &["i'd", "like", "you", "to"], &["i", "need", "you", "to"],
    &["go", "ahead", "and"],
];

const TRAILING: &[&[&str]] = &[
    &["please"], &["now"], &["right", "now"], &["for", "me"], &["thanks"], &["thank", "you"],
    &["ultron"], &["thx"],
];

fn strip_fillers(t: &mut Vec<&str>) {
    'lead: loop {
        for f in LEADING {
            if t.len() > f.len() && t.starts_with(f) {
                t.drain(..f.len());
                continue 'lead;
            }
        }
        break;
    }
    'trail: loop {
        for f in TRAILING {
            if t.len() > f.len() && t.ends_with(f) {
                t.truncate(t.len() - f.len());
                continue 'trail;
            }
        }
        break;
    }
}

fn is(t: &[&str], phrase: &[&str]) -> bool {
    t == phrase
}

fn any_of(t: &[&str], phrases: &[&[&str]]) -> bool {
    phrases.iter().any(|p| is(t, p))
}

fn kill(t: &[&str]) -> Option<InstantAction> {
    const KILL: &[&[&str]] = &[
        &["stop", "it"], &["stop", "that"], &["stop", "everything"], &["cancel", "that"],
        &["cancel", "it"], &["cancel", "everything"], &["never", "mind"], &["nevermind"],
        &["abort", "abort"], &["stop", "now"],
    ];
    let all_stop = t.iter().all(|w| matches!(*w, "stop" | "cancel" | "abort" | "halt"));
    (all_stop || any_of(t, KILL)).then_some(InstantAction::Kill)
}

fn media(t: &[&str]) -> Option<InstantAction> {
    const OBJECT: &[&[&str]] = &[
        &[], &["music"], &["the", "music"], &["song"], &["the", "song"], &["this", "song"],
        &["track"], &["the", "track"], &["this", "track"], &["playback"], &["it"],
    ];
    let with_object = |verbs: &[&str]| t.first().is_some_and(|v| verbs.contains(v)) && any_of(&t[1..], OBJECT);

    if is(t, &["play", "pause"]) || with_object(&["play", "pause", "resume", "unpause"]) {
        return Some(InstantAction::Media(MediaKey::PlayPause));
    }
    if any_of(t, &[&["stop", "the", "music"], &["stop", "music"], &["stop", "playback"], &["stop", "playing"]]) {
        return Some(InstantAction::Media(MediaKey::Stop));
    }
    // "next", "next song", "play the next track", "skip", "skip this song".
    let rest: &[&str] = match t {
        ["play", "the", rest @ ..] | ["go", "to", "the", rest @ ..] | ["play", rest @ ..] => rest,
        _ => t,
    };
    const TRACK: &[&[&str]] = &[&[], &["song"], &["track"], &["one"]];
    match rest {
        ["next", tail @ ..] if any_of(tail, TRACK) => Some(InstantAction::Media(MediaKey::Next)),
        ["skip", tail @ ..] if any_of(tail, OBJECT) || any_of(tail, &[&["ahead"], &["forward"]]) => {
            Some(InstantAction::Media(MediaKey::Next))
        }
        ["previous" | "prev" | "last", tail @ ..] if any_of(tail, TRACK) && (!tail.is_empty() || rest[0] != "last") => {
            Some(InstantAction::Media(MediaKey::Previous))
        }
        ["go", "back", "a" | "one", "song" | "track"] | ["back", "one", "song" | "track"] => {
            Some(InstantAction::Media(MediaKey::Previous))
        }
        _ => None,
    }
}

const VOLUME_WORDS: &[&str] = &["volume", "sound", "louder", "quieter", "softer"];
const VOLUME_FILLER: &[&str] = &[
    "turn", "the", "volume", "sound", "audio", "system", "by", "percent", "it", "a", "bit", "little",
    "make", "crank", "set", "to", "notches", "steps", "points", "more", "lot", "up", "down", "raise",
    "increase", "lower", "decrease", "reduce", "louder", "quieter", "softer", "much",
];

fn volume(t: &[&str]) -> Option<InstantAction> {
    const MUTE_OBJ: &[&[&str]] =
        &[&[], &["it"], &["the", "sound"], &["sound"], &["the", "volume"], &["volume"], &["audio"], &["the", "audio"], &["the", "computer"]];
    match t {
        ["mute", rest @ ..] if any_of(rest, MUTE_OBJ) => return Some(InstantAction::Volume(VolumeChange::Mute)),
        ["unmute", rest @ ..] if any_of(rest, MUTE_OBJ) => return Some(InstantAction::Volume(VolumeChange::Unmute)),
        ["turn", "off", "the", "sound"] | ["sound", "off"] => return Some(InstantAction::Volume(VolumeChange::Mute)),
        ["turn", "on", "the", "sound"] | ["sound", "on"] => return Some(InstantAction::Volume(VolumeChange::Unmute)),
        _ => {}
    }
    let turn_it = matches!(t, ["turn", "it", "up" | "down", ..]);
    if !turn_it && !t.iter().any(|w| VOLUME_WORDS.contains(w)) {
        return None;
    }
    let (number, words) = take_number(t)?;
    if !words.iter().all(|w| VOLUME_FILLER.contains(w) || matches!(*w, "max" | "maximum" | "min" | "minimum" | "zero" | "half")) {
        return None;
    }
    let has = |ws: &[&str]| words.iter().any(|w| ws.contains(w));
    let amount = number.map(|n| n.min(100));
    if has(&["set"]) || words.last() == Some(&"to") {
        let level = if has(&["max", "maximum"]) {
            100
        } else if has(&["min", "minimum", "zero"]) {
            0
        } else if has(&["half"]) {
            50
        } else {
            amount?
        };
        return Some(InstantAction::Volume(VolumeChange::Set(level)));
    }
    if has(&["max", "maximum", "min", "minimum", "half"]) {
        return None;
    }
    let up = has(&["up", "raise", "increase", "louder"]);
    let down = has(&["down", "lower", "decrease", "reduce", "quieter", "softer"]);
    match (up, down) {
        (true, false) => Some(InstantAction::Volume(VolumeChange::Up(amount))),
        (false, true) => Some(InstantAction::Volume(VolumeChange::Down(amount))),
        _ => None,
    }
}

/// Pull one number (digits or words) out of `t`. Returns `None` if there are
/// two separate numbers; otherwise the number (if any) and the other words.
fn take_number<'a>(t: &[&'a str]) -> Option<(Option<u32>, Vec<&'a str>)> {
    let mut number: Option<u32> = None;
    let mut words = Vec::new();
    let mut in_number = false;
    let mut current = 0u32;
    let mut seen_number = false;
    for w in t {
        if let Some(v) = number_word(w) {
            // Only "twenty five" style pairs combine; any other second number is ambiguous.
            let compound = in_number && (20..=90).contains(&current) && current % 10 == 0 && v < 10;
            if seen_number && !compound {
                return None;
            }
            in_number = true;
            seen_number = true;
            current += v;
            number = Some(current);
        } else {
            in_number = false;
            words.push(*w);
        }
    }
    Some((number, words))
}

fn number_word(w: &str) -> Option<u32> {
    if let Ok(n) = w.parse::<u32>() {
        return Some(n);
    }
    let n = match w {
        "one" => 1, "three" => 3, "four" => 4, "five" => 5, "six" => 6, "seven" => 7, "eight" => 8,
        "nine" => 9, "ten" => 10, "eleven" => 11, "twelve" => 12, "fifteen" => 15, "twenty" => 20,
        "thirty" => 30, "forty" => 40, "fifty" => 50, "sixty" => 60, "seventy" => 70, "eighty" => 80,
        "ninety" => 90, "hundred" => 100,
        // "two" is left out on purpose: STT confuses it with "to" and "too".
        _ => return None,
    };
    Some(n)
}

/// Words that mean "the current window" after a window verb.
const THIS_WINDOW: &[&[&str]] = &[
    &[], &["it"], &["this"], &["window"], &["this", "window"], &["the", "window"], &["current", "window"],
    &["the", "current", "window"], &["this", "app"], &["the", "app"], &["that"], &["that", "window"],
];

fn window_op(t: &[&str]) -> Option<InstantAction> {
    let (verb, rest) = t.split_first()?;
    let make = match *verb {
        "minimize" | "minimise" => |app| InstantAction::Minimize { app },
        "maximize" | "maximise" => |app| InstantAction::Maximize { app },
        _ => return None,
    };
    if any_of(rest, THIS_WINDOW) {
        return Some(make(None));
    }
    app_name(rest).map(|a| make(Some(a)))
}

fn close(t: &[&str]) -> Option<InstantAction> {
    let (verb, rest) = t.split_first()?;
    if !matches!(*verb, "close" | "quit" | "exit") {
        return None;
    }
    if any_of(rest, THIS_WINDOW) {
        return Some(InstantAction::Close { app: None });
    }
    // "close the gmail tab" -> "gmail" (closing a tab is handled by close_keys)
    let rest: Vec<&str> = match rest.split_last() {
        Some((last, head)) if matches!(*last, "tab" | "page") && !head.is_empty() => head.to_vec(),
        _ => rest.to_vec(),
    };
    app_name(&rest).map(|a| InstantAction::Close { app: Some(a) })
}

fn switch_to(t: &[&str]) -> Option<InstantAction> {
    let (rest, allow_the) = match t {
        ["switch", "to", rest @ ..] | ["switch", "over", "to", rest @ ..] | ["switch", "back", "to", rest @ ..] => {
            (rest, true)
        }
        ["change", "to", rest @ ..] | ["jump", "to", rest @ ..] | ["focus", "on", rest @ ..] | ["focus", rest @ ..] => {
            (rest, true)
        }
        // "go to the inbox" is usually navigation inside an app, so no "the".
        ["go", "to", rest @ ..] | ["go", "back", "to", rest @ ..] => (rest, false),
        ["bring", "up", rest @ ..] => (rest, true),
        _ => return None,
    };
    if !allow_the && rest.first() == Some(&"the") {
        return None;
    }
    app_name(rest).map(|app| InstantAction::SwitchTo { app })
}

fn open(t: &[&str]) -> Option<InstantAction> {
    let rest = match t {
        ["open", "up", rest @ ..] | ["start", "up", rest @ ..] | ["fire", "up", rest @ ..] | ["boot", "up", rest @ ..] => rest,
        ["open" | "launch" | "start" | "run", rest @ ..] => rest,
        _ => return None,
    };
    app_name(rest).map(|app| InstantAction::Open { app })
}

/// Words that never appear in an app name we'd act on directly. Their presence
/// means the request is about something inside an app, so the planner takes it.
const NOT_APP: &[&str] = &[
    "and", "then", "also", "after", "before", "with", "in", "on", "to", "for", "from", "at", "of",
    "into", "about", "by", "or", "but", "if", "so", "my", "your", "his", "her", "their", "our",
    "a", "an", "the", "this", "that", "these", "those", "it", "them", "me", "new", "first",
    "second", "third", "fourth", "fifth", "last", "next", "previous", "latest", "recent", "email",
    "emails", "message", "messages", "file", "files", "folder", "document", "documents", "tab",
    "tabs", "link", "links", "page", "website", "site", "url", "chat", "conversation", "reply",
    "video", "song", "playlist", "album", "all", "everything", "full", "screen", "fullscreen",
    "some", "any", "there", "here", "where", "what", "which", "who", "how", "up", "down", "back",
    "please", "com", "org", "net", "www", "http", "https", "inbox", "line", "top", "bottom",
    "home", "end", "sleep", "bed",
];

/// Turn the words after a verb into an app name, or `None` if they don't look like one.
fn app_name(rest: &[&str]) -> Option<String> {
    let mut words = rest;
    if let ["the", tail @ ..] = words {
        words = tail;
    }
    if let [head @ .., "app" | "application" | "program" | "window"] = words {
        words = head;
    }
    if words.is_empty() || words.len() > 3 {
        return None;
    }
    let ok = words.iter().all(|w| {
        !NOT_APP.contains(w) && !w.chars().all(|c| c.is_ascii_digit()) && (w.len() <= 4 || !w.ends_with("ing"))
    });
    ok.then(|| words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use InstantAction as A;

    fn open(app: &str) -> Option<A> {
        Some(A::Open { app: app.into() })
    }
    fn switch(app: &str) -> Option<A> {
        Some(A::SwitchTo { app: app.into() })
    }
    fn close(app: Option<&str>) -> Option<A> {
        Some(A::Close { app: app.map(Into::into) })
    }
    fn vol(v: VolumeChange) -> Option<A> {
        Some(A::Volume(v))
    }
    fn media(m: MediaKey) -> Option<A> {
        Some(A::Media(m))
    }

    #[test]
    fn table() {
        use MediaKey::*;
        use VolumeChange::*;
        let cases: Vec<(&str, Option<A>)> = vec![
            // open
            ("open spotify", open("spotify")),
            ("Open Spotify.", open("spotify")),
            ("Hey Ultron, could you please open Spotify?", open("spotify")),
            ("launch notepad", open("notepad")),
            ("start the calculator app", open("calculator")),
            ("ok ultron fire up google chrome please", open("google chrome")),
            ("can you open visual studio code for me", open("visual studio code")),
            ("run paint", open("paint")),
            ("open up discord", open("discord")),
            ("Open file explorer!", None),
            // close
            ("close spotify", close(Some("spotify"))),
            ("quit Discord.", close(Some("discord"))),
            ("close this window", close(None)),
            ("close it", close(None)),
            ("exit", close(None)),
            ("close the tab", None),
            ("close the second tab", None),
            // switch
            ("switch to chrome", switch("chrome")),
            ("Switch to the browser.", switch("browser")),
            ("go to spotify", switch("spotify")),
            ("bring up notepad", switch("notepad")),
            ("focus on outlook", switch("outlook")),
            ("go to the inbox", None),
            ("go to google.com", None),
            // window
            ("minimize", Some(A::Minimize { app: None })),
            ("maximize this window", Some(A::Maximize { app: None })),
            ("minimise spotify", Some(A::Minimize { app: Some("spotify".into()) })),
            ("minimize everything", None),
            // volume
            ("volume up", vol(Up(None))),
            ("Volume up 20.", vol(Up(Some(20)))),
            ("turn the volume up by 10 percent", vol(Up(Some(10)))),
            ("turn up the volume by twenty five", vol(Up(Some(25)))),
            ("louder", vol(Up(None))),
            ("make it a bit quieter", vol(Down(None))),
            ("turn it down", vol(Down(None))),
            ("volume down 5%", vol(Down(Some(5)))),
            ("lower the volume", vol(Down(None))),
            ("set the volume to 50", vol(Set(50))),
            ("set volume to max", vol(Set(100))),
            ("mute", vol(Mute)),
            ("Mute the sound, please.", vol(Mute)),
            ("unmute", vol(Unmute)),
            ("turn the volume up in spotify", None),
            ("volume", None),
            // media
            ("play", media(PlayPause)),
            ("Pause.", media(PlayPause)),
            ("pause the music", media(PlayPause)),
            ("resume", media(PlayPause)),
            ("next track", media(Next)),
            ("next", media(Next)),
            ("skip this song", media(Next)),
            ("play the next song", media(Next)),
            ("previous song", media(Previous)),
            ("go back a song", media(Previous)),
            ("stop the music", media(Stop)),
            ("play my liked songs", None),
            ("play despacito on youtube", None),
            // kill
            ("stop", Some(A::Kill)),
            ("Stop!", Some(A::Kill)),
            ("stop stop stop", Some(A::Kill)),
            ("cancel", Some(A::Kill)),
            ("Ultron, cancel that.", Some(A::Kill)),
            ("never mind", Some(A::Kill)),
            ("cancel the meeting", None),
            // planner territory
            ("open the second email and reply", None),
            ("open spotify and play my liked songs", None),
            ("open my documents folder", None),
            ("open a new tab", None),
            ("start recording", None),
            ("type hello world", None),
            ("what's the weather like", None),
            ("", None),
            ("hey ultron", None),
            ("please", None),
        ];
        let mut failures = Vec::new();
        for (input, want) in &cases {
            let got = parse_instant(input);
            if &got != want {
                failures.push(format!("{input:?}: got {got:?}, want {want:?}"));
            }
        }
        assert!(failures.is_empty(), "{} of {} cases failed:\n{}", failures.len(), cases.len(), failures.join("\n"));
        assert!(cases.len() >= 30);
    }

    #[test]
    fn normalize_handles_punctuation_and_case() {
        assert_eq!(normalize("Hey, ULTRON... open Spotify!"), ["hey", "ultron", "open", "spotify"]);
        assert_eq!(normalize("volume 20%"), ["volume", "20", "percent"]);
    }

    #[test]
    fn describe_is_readable() {
        assert_eq!(A::Open { app: "spotify".into() }.describe(), "open spotify");
        assert_eq!(A::Volume(VolumeChange::Up(Some(10))).describe(), "volume up 10%");
        assert_eq!(A::Close { app: None }.describe(), "close window");
        assert_eq!(A::Kill.describe(), "stop");
    }

    #[test]
    fn volume_amount_is_capped() {
        assert_eq!(parse_instant("volume up 500"), vol(VolumeChange::Up(Some(100))));
    }

    #[test]
    fn two_numbers_fall_through() {
        assert_eq!(parse_instant("volume up 10 20"), None);
    }
}
