//! Finding an app by a spoken name: Start menu shortcut matching and PATH lookup.
//!
//! The matching is pure and platform independent; directory walking uses
//! `std::fs` only, so it is testable with temp dirs.

use std::path::{Path, PathBuf};

/// Score at or above which a shortcut counts as a match.
pub const MIN_MATCH_SCORE: u32 = 300;

/// Words that mark shortcuts nobody means when they say an app's name.
const NOISE_WORDS: &[&str] = &[
    "uninstall",
    "uninstaller",
    "remove",
    "readme",
    "help",
    "documentation",
    "docs",
    "manual",
    "release",
    "notes",
    "license",
    "website",
    "support",
    "changelog",
    "safe",
    "mode",
    "debug",
];

/// Common spoken names that differ from the shortcut or executable name.
const ALIASES: &[(&str, &str)] = &[
    ("calculator", "calc"),
    ("command prompt", "cmd"),
    ("terminal", "wt"),
    ("windows terminal", "wt"),
    ("file explorer", "explorer"),
    ("files", "explorer"),
    ("explorer", "explorer"),
    ("task manager", "taskmgr"),
    ("control panel", "control"),
    ("registry editor", "regedit"),
    ("paint", "mspaint"),
    ("snipping tool", "snippingtool"),
    ("vs code", "code"),
    ("vscode", "code"),
    ("visual studio code", "code"),
    ("word", "winword"),
    ("excel", "excel"),
    ("powerpoint", "powerpnt"),
    ("chrome", "chrome"),
    ("google chrome", "chrome"),
    ("edge", "msedge"),
    ("microsoft edge", "msedge"),
    ("firefox", "firefox"),
    ("notepad", "notepad"),
    ("powershell", "powershell"),
];

/// Lowercase, turn punctuation into spaces, drop a trailing `.lnk`/`.exe`,
/// collapse whitespace. `"Visual Studio Code.lnk"` -> `"visual studio code"`.
pub fn normalize_name(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let stem = lower
        .strip_suffix(".lnk")
        .or_else(|| lower.strip_suffix(".exe"))
        .or_else(|| lower.strip_suffix(".url"))
        .unwrap_or(&lower);
    let spaced: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The executable an alias points to, e.g. `"calculator"` -> `"calc"`.
pub fn alias_for(query: &str) -> Option<&'static str> {
    let q = normalize_name(query);
    ALIASES.iter().find(|(k, _)| *k == q).map(|(_, v)| *v)
}

/// Well-known sites people ask for by name ("open gmail").
const SITES: &[(&str, &str)] = &[
    ("gmail", "https://mail.google.com"),
    ("google mail", "https://mail.google.com"),
    ("google", "https://www.google.com"),
    ("google calendar", "https://calendar.google.com"),
    ("google drive", "https://drive.google.com"),
    ("google docs", "https://docs.google.com"),
    ("google sheets", "https://sheets.google.com"),
    ("google maps", "https://maps.google.com"),
    ("youtube", "https://www.youtube.com"),
    ("github", "https://github.com"),
    ("reddit", "https://www.reddit.com"),
    ("twitter", "https://x.com"),
    ("wikipedia", "https://www.wikipedia.org"),
    ("amazon", "https://www.amazon.com"),
    ("netflix", "https://www.netflix.com"),
    ("chatgpt", "https://chatgpt.com"),
    ("claude", "https://claude.ai"),
    ("outlook web", "https://outlook.live.com"),
];

/// The web address to open for `query`, when it is a URL ("https://..."), a
/// bare domain ("mail.google.com", "github.com/foo"), or a well-known site
/// name ("gmail", "youtube"). Only http(s) is ever returned.
pub fn website_url(query: &str) -> Option<String> {
    let q = query.trim().trim_end_matches(['.', ',', '!']);
    let lower = q.to_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return (!q.contains(char::is_whitespace) && q.len() > 8).then(|| q.to_string());
    }
    if lower.contains("://") {
        return None; // file://, ms-settings: and other schemes are not websites
    }
    let host = lower.split('/').next().unwrap_or("");
    let labels: Vec<&str> = host.split('.').collect();
    let tld = labels.last().copied().unwrap_or("");
    let is_domain = !lower.contains(char::is_whitespace)
        && labels.len() >= 2
        && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && (2..=12).contains(&tld.len())
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        && !matches!(tld, "exe" | "lnk" | "msc" | "bat" | "cmd" | "txt" | "doc" | "pdf" | "png" | "jpg");
    if is_domain {
        return Some(format!("https://{q}"));
    }
    let name = normalize_name(q.strip_suffix(" website").or_else(|| q.strip_suffix(" site")).unwrap_or(q));
    SITES.iter().find(|(k, _)| *k == name).map(|(_, url)| (*url).to_string())
}

/// How well a shortcut name matches a spoken query, or `None` for no match.
/// Higher is better; compare against [`MIN_MATCH_SCORE`].
///
/// Tiers: exact (1000), squashed-exact ignoring spaces (950), candidate
/// starts with the query (800), every query word starts a candidate word
/// (600), one typo in a long name (500), substring (400), query contains the
/// whole candidate (300). Extra words in the candidate cost a little, and
/// uninstallers/readmes are pushed below the threshold unless asked for.
pub fn match_score(query: &str, candidate: &str) -> Option<u32> {
    let q = normalize_name(query);
    let c = normalize_name(candidate);
    if q.is_empty() || c.is_empty() {
        return None;
    }
    let q_words: Vec<&str> = q.split(' ').collect();
    let c_words: Vec<&str> = c.split(' ').collect();
    let q_squash: String = q_words.concat();
    let c_squash: String = c_words.concat();

    let base = if q == c {
        1000
    } else if q_squash == c_squash {
        950
    } else if c.starts_with(&q) && c[q.len()..].starts_with(' ') {
        800
    } else if q_words
        .iter()
        .all(|qw| c_words.iter().any(|cw| cw.starts_with(qw)))
    {
        600
    } else if q_squash.chars().count() >= 5 && levenshtein(&q_squash, &c_squash) <= 1 {
        500
    } else if q_squash.len() >= 3 && c_squash.contains(&q_squash) {
        400
    } else if c_squash.len() >= 3 && contains_words(&q_words, &c_words) {
        300
    } else {
        return None;
    };

    let extra_words = c_words.len().saturating_sub(q_words.len()) as u32;
    let mut score = base - extra_words.min(10) * 5;
    let noisy = c_words
        .iter()
        .any(|w| NOISE_WORDS.contains(w) && !q_words.contains(w));
    if noisy {
        score = score.saturating_sub(700);
    }
    Some(score)
}

/// True if `needle` appears as a contiguous run of words in `hay`.
fn contains_words(hay: &[&str], needle: &[&str]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// Edit distance between two short strings (chars).
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// The best-matching candidate path for a query, judged by file stem.
/// Ties go to the shorter name, then to the earlier candidate (so list the
/// user's own Start menu first if it should win).
pub fn best_match<'a>(query: &str, candidates: &'a [PathBuf]) -> Option<(&'a PathBuf, u32)> {
    let alias = alias_for(query);
    let mut best: Option<(&PathBuf, u32, usize)> = None;
    for path in candidates {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let mut score = match_score(query, stem);
        if let Some(a) = alias {
            let via_alias = match_score(a, stem).map(|s| s.saturating_sub(50));
            score = score.max(via_alias);
        }
        let Some(score) = score.filter(|s| *s >= MIN_MATCH_SCORE) else {
            continue;
        };
        let len = stem.len();
        let better = match best {
            None => true,
            Some((_, bs, bl)) => score > bs || (score == bs && len < bl),
        };
        if better {
            best = Some((path, score, len));
        }
    }
    best.map(|(p, s, _)| (p, s))
}

/// Start menu program folders, user's first: `%AppData%\Microsoft\Windows\Start Menu\Programs`
/// then `%ProgramData%\Microsoft\Windows\Start Menu\Programs`.
pub fn start_menu_dirs(appdata: Option<&Path>, programdata: Option<&Path>) -> Vec<PathBuf> {
    let tail = Path::new("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs");
    [appdata, programdata]
        .into_iter()
        .flatten()
        .map(|base| base.join(&tail))
        .collect()
}

/// Start menu dirs from the `APPDATA` and `PROGRAMDATA` environment variables.
pub fn start_menu_dirs_from_env() -> Vec<PathBuf> {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let programdata = std::env::var_os("PROGRAMDATA").map(PathBuf::from);
    start_menu_dirs(appdata.as_deref(), programdata.as_deref())
}

/// Every `.lnk` under the given dirs (recursively, at most `max_depth` levels).
/// Missing or unreadable dirs are skipped.
pub fn find_shortcuts(dirs: &[PathBuf], max_depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in dirs {
        walk(dir, max_depth, &mut out);
    }
    out
}

fn walk(dir: &Path, depth_left: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            subdirs.push(path);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
    if depth_left > 0 {
        subdirs.sort();
        for sub in subdirs {
            walk(&sub, depth_left - 1, out);
        }
    }
}

/// True if the name is a plausible program name to look up on PATH: no
/// path separators, no shell metacharacters, not empty.
pub fn is_plain_program_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.len() <= 128
        && !n.chars().any(|c| {
            matches!(
                c,
                '/' | '\\' | ':' | '&' | '|' | '<' | '>' | '^' | '"' | '%' | '*' | '?' | '\''
            ) || c.is_control()
        })
}

/// File names to try on PATH for a program name: the name as given if it has
/// an extension in `pathext`, otherwise name + each extension.
pub fn exe_file_names(name: &str, pathext: &str) -> Vec<String> {
    let n = name.trim();
    let exts: Vec<String> = pathext
        .split(';')
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| e.starts_with('.') && e.len() > 1)
        .collect();
    let lower = n.to_ascii_lowercase();
    if exts.iter().any(|e| lower.ends_with(e.as_str())) {
        return vec![n.to_string()];
    }
    exts.iter().map(|e| format!("{n}{e}")).collect()
}

/// Search the given PATH-style directories for a program.
pub fn find_on_path(name: &str, path_var: &str, pathext: &str) -> Option<PathBuf> {
    if !is_plain_program_name(name) {
        return None;
    }
    let candidates = exe_file_names(name, pathext);
    std::env::split_paths(path_var)
        .filter(|d| !d.as_os_str().is_empty())
        .flat_map(|d| candidates.iter().map(move |c| d.join(c)))
        .find(|p| p.is_file())
}

/// Default `PATHEXT` used when the variable is missing. Only real executables:
/// scripts are not launched by name.
pub const DEFAULT_PATHEXT: &str = ".EXE;.COM";

/// Restrict a `PATHEXT` value to `.exe` and `.com`, so a spoken name never
/// runs a `.bat`/`.cmd`/`.vbs` script that happens to share it.
pub fn safe_pathext(pathext: &str) -> String {
    let kept: Vec<&str> = pathext
        .split(';')
        .filter(|e| e.eq_ignore_ascii_case(".exe") || e.eq_ignore_ascii_case(".com"))
        .collect();
    if kept.is_empty() {
        DEFAULT_PATHEXT.to_string()
    } else {
        kept.join(";")
    }
}

/// An entry from `Get-StartApps`: display name and AppUserModelID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartApp {
    pub name: String,
    pub app_id: String,
}

/// Parse `name<TAB>appid` lines (the format the launcher asks PowerShell for).
/// Lines without a tab, or with an unsafe AppID, are skipped.
pub fn parse_start_apps(output: &str) -> Vec<StartApp> {
    output
        .lines()
        .filter_map(|line| {
            let (name, id) = line.split_once('\t')?;
            let (name, id) = (name.trim(), id.trim());
            (!name.is_empty() && is_safe_app_id(id)).then(|| StartApp {
                name: name.to_string(),
                app_id: id.to_string(),
            })
        })
        .collect()
}

/// AppIDs are like `Microsoft.WindowsCalculator_8wekyb3d8bbwe!App` or
/// `{6D809377-6AF0-444B-8957-A3773F02200E}\Notepad++\notepad++.exe`.
/// Reject anything with quotes or shell metacharacters.
pub fn is_safe_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 512
        && id.chars().all(|c| {
            c.is_alphanumeric()
                || matches!(
                    c,
                    '.' | '_' | '-' | '!' | '{' | '}' | '\\' | ' ' | '+' | '(' | ')' | ':' | '~'
                )
        })
}

/// Best `Get-StartApps` entry for a query.
pub fn best_start_app<'a>(query: &str, apps: &'a [StartApp]) -> Option<&'a StartApp> {
    let alias = alias_for(query);
    apps.iter()
        .filter_map(|a| {
            let direct = match_score(query, &a.name);
            let via_alias = alias
                .and_then(|al| match_score(al, &a.name))
                .map(|s| s.saturating_sub(50));
            let s = direct.max(via_alias)?;
            (s >= MIN_MATCH_SCORE).then_some((a, s))
        })
        .fold(None::<(&StartApp, u32)>, |best, (a, s)| match best {
            Some((b, bs)) if bs > s || (bs == s && b.name.len() <= a.name.len()) => Some((b, bs)),
            _ => Some((a, s)),
        })
        .map(|(a, _)| a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_apps_parsing_and_matching() {
        let out = "Calculator\tMicrosoft.WindowsCalculator_8wekyb3d8bbwe!App\r\n\
                   Settings\twindows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel\r\n\
                   Notepad++\t{6D809377-6AF0-444B-8957-A3773F02200E}\\Notepad++\\notepad++.exe\r\n\
                   Evil\tfoo\" & calc\r\n\
                   no tab here\r\n";
        let apps = parse_start_apps(out);
        assert_eq!(apps.len(), 3, "{apps:?}");
        assert_eq!(
            best_start_app("calculator", &apps).unwrap().name,
            "Calculator"
        );
        assert_eq!(best_start_app("settings", &apps).unwrap().name, "Settings");
        assert_eq!(
            best_start_app("notepad plus plus", &apps).unwrap().name,
            "Notepad++"
        );
        assert_eq!(best_start_app("notepad", &apps).unwrap().name, "Notepad++");
        assert!(best_start_app("spotify", &apps).is_none());
        assert!(!is_safe_app_id("a\"b"));
        assert!(!is_safe_app_id("a&b"));
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|n| PathBuf::from(format!("C:\\sm\\{n}.lnk")))
            .collect()
    }

    #[test]
    fn normalize() {
        assert_eq!(
            normalize_name("Visual Studio Code.lnk"),
            "visual studio code"
        );
        assert_eq!(normalize_name("  Notepad++  "), "notepad");
        assert_eq!(normalize_name("Spotify.EXE"), "spotify");
        assert_eq!(
            normalize_name("Microsoft Edge (Beta)"),
            "microsoft edge beta"
        );
        assert_eq!(normalize_name(""), "");
    }

    #[test]
    fn exact_beats_prefix_beats_words() {
        let exact = match_score("spotify", "Spotify").unwrap();
        let prefix = match_score("visual studio", "Visual Studio Code").unwrap();
        let words = match_score("studio code", "Visual Studio Code").unwrap();
        assert_eq!(exact, 1000);
        assert!(prefix > words, "{prefix} {words}");
        assert!(words >= MIN_MATCH_SCORE);
    }

    #[test]
    fn spacing_and_case_insensitive() {
        assert_eq!(match_score("onenote", "OneNote").unwrap(), 1000);
        assert_eq!(match_score("one note", "OneNote").unwrap(), 950);
        assert_eq!(match_score("VLC", "vlc").unwrap(), 1000);
    }

    #[test]
    fn typo_tolerated() {
        assert!(match_score("spotfy", "Spotify").unwrap() >= MIN_MATCH_SCORE);
        assert!(
            match_score("discrod", "Discord").is_none(),
            "transposition is 2 edits"
        );
        assert!(
            match_score("vlx", "vlc").is_none(),
            "short names need exact"
        );
    }

    #[test]
    fn substring_and_containment() {
        assert!(match_score("office", "Microsoft Office Tools").unwrap() >= MIN_MATCH_SCORE);
        assert!(
            match_score("open google chrome please", "Google Chrome").unwrap() >= MIN_MATCH_SCORE
        );
        assert!(match_score("zzz", "Spotify").is_none());
    }

    #[test]
    fn uninstaller_demoted() {
        let s = match_score("spotify", "Uninstall Spotify").unwrap_or(0);
        assert!(s < MIN_MATCH_SCORE, "{s}");
        assert!(match_score("uninstall spotify", "Uninstall Spotify").unwrap() >= MIN_MATCH_SCORE);
    }

    #[test]
    fn best_match_picks_main_app() {
        let c = paths(&[
            "Uninstall Firefox",
            "Firefox Private Browsing",
            "Firefox",
            "Mozilla Thunderbird",
        ]);
        let (p, _) = best_match("firefox", &c).unwrap();
        assert!(p.ends_with("Firefox.lnk"));
    }

    #[test]
    fn best_match_prefers_shorter_on_tie() {
        let c = paths(&["Visual Studio Code Insiders", "Visual Studio Code"]);
        let (p, _) = best_match("visual studio", &c).unwrap();
        assert!(p.ends_with("Visual Studio Code.lnk"));
    }

    #[test]
    fn best_match_uses_aliases() {
        let c = paths(&["Calc", "Character Map"]);
        let (p, _) = best_match("calculator", &c).unwrap();
        assert!(p.ends_with("Calc.lnk"));
        assert!(best_match("nothing like it", &c).is_none());
    }

    #[test]
    fn alias_lookup() {
        assert_eq!(alias_for("Command Prompt"), Some("cmd"));
        assert_eq!(alias_for("vs code"), Some("code"));
        assert_eq!(alias_for("spotify"), None);
    }

    #[test]
    fn levenshtein_basic() {
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("", "abc"), 3);
        assert_eq!(levenshtein("same", "same"), 0);
    }

    #[test]
    fn start_menu_paths() {
        let d = start_menu_dirs(
            Some(Path::new("C:\\U\\AppData\\Roaming")),
            Some(Path::new("C:\\ProgramData")),
        );
        assert_eq!(d.len(), 2);
        assert!(d[0].starts_with("C:\\U\\AppData\\Roaming"));
        assert!(d[0].ends_with(
            Path::new("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
        ));
        assert!(d[1].starts_with("C:\\ProgramData"));
        assert_eq!(
            start_menu_dirs(None, Some(Path::new("C:\\ProgramData"))).len(),
            1
        );
    }

    #[test]
    fn plain_program_names() {
        assert!(is_plain_program_name("notepad"));
        assert!(is_plain_program_name("code.exe"));
        assert!(is_plain_program_name("Google Chrome"));
        assert!(!is_plain_program_name(""));
        assert!(!is_plain_program_name("calc & del x"));
        assert!(!is_plain_program_name("..\\evil"));
        assert!(!is_plain_program_name("C:\\x.exe"));
        assert!(!is_plain_program_name("a|b"));
    }

    #[test]
    fn exe_names_and_pathext() {
        assert_eq!(
            exe_file_names("notepad", ".EXE;.COM"),
            vec!["notepad.exe", "notepad.com"]
        );
        assert_eq!(
            exe_file_names("notepad.exe", ".EXE;.COM"),
            vec!["notepad.exe"]
        );
        assert_eq!(safe_pathext(".COM;.EXE;.BAT;.CMD;.VBS"), ".COM;.EXE");
        assert_eq!(safe_pathext(".BAT"), DEFAULT_PATHEXT);
    }

    #[test]
    fn find_shortcuts_and_path_in_temp_dir() {
        let root = std::env::temp_dir().join(format!("ultron-input-test-{}", std::process::id()));
        let sub = root.join("Accessories");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(root.join("Spotify.lnk"), b"").unwrap();
        std::fs::write(sub.join("Notepad.LNK"), b"").unwrap();
        std::fs::write(sub.join("readme.txt"), b"").unwrap();
        std::fs::write(root.join("tool.exe"), b"").unwrap();

        let found = find_shortcuts(std::slice::from_ref(&root), 4);
        assert_eq!(found.len(), 2, "{found:?}");
        let shallow = find_shortcuts(std::slice::from_ref(&root), 0);
        assert_eq!(shallow.len(), 1);
        let (best, _) = best_match("notepad", &found).unwrap();
        assert!(best.ends_with("Notepad.LNK"));

        let path_var = std::env::join_paths([root.join("missing"), root.clone()]).unwrap();
        let path_var = path_var.to_str().unwrap();
        let hit = find_on_path("tool", path_var, ".exe").expect("tool on path");
        assert_eq!(hit.parent(), Some(root.as_path()));
        assert!(hit.is_file());
        assert!(find_on_path("nope", path_var, ".exe").is_none());
        assert!(find_on_path("..\\tool", path_var, ".exe").is_none());

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn website_urls() {
        assert_eq!(website_url("https://mail.google.com").as_deref(), Some("https://mail.google.com"));
        assert_eq!(website_url("mail.google.com").as_deref(), Some("https://mail.google.com"));
        assert_eq!(website_url("github.com/proneo14").as_deref(), Some("https://github.com/proneo14"));
        assert_eq!(website_url("Gmail").as_deref(), Some("https://mail.google.com"));
        assert_eq!(website_url("youtube.").as_deref(), Some("https://www.youtube.com"));
        assert_eq!(website_url("reddit website").as_deref(), Some("https://www.reddit.com"));
    }

    #[test]
    fn non_websites_are_not_urls() {
        for q in ["spotify", "notepad", "notepad.exe", "file://c:/x", "ms-settings:display", "javascript:alert(1)", "word", "my file.txt", "c:\\windows", "1.2"] {
            assert_eq!(website_url(q), None, "{q}");
        }
    }

}
