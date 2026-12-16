//! How the pipeline talks to the user: status lines, spoken/shown messages
//! and yes/no confirmations. The GUI shows these in the overlay and a
//! message box; the CLI uses the terminal; tests script the answers.

use std::io::{BufRead, Write};
use std::sync::Mutex;

/// User-facing side of a run. Must be usable from the worker thread.
pub trait UserIo: Send + Sync {
    /// Short status for the overlay ("Listening…", "Planning…").
    fn status(&self, text: &str);
    /// A message for the user (the planner's `say`, results, errors).
    fn say(&self, text: &str);
    /// Ask before a risky step. `false` refuses it.
    fn confirm(&self, question: &str) -> bool;
}

/// Terminal I/O for `--text` runs.
pub struct ConsoleIo {
    /// Answer every confirmation with this instead of asking (dry runs, scripts).
    pub auto_answer: Option<bool>,
}

impl UserIo for ConsoleIo {
    fn status(&self, text: &str) {
        eprintln!("· {text}");
    }

    fn say(&self, text: &str) {
        println!("ultron: {text}");
    }

    fn confirm(&self, question: &str) -> bool {
        if let Some(answer) = self.auto_answer {
            println!("confirm? {question} -> {}", if answer { "yes (auto)" } else { "no (auto)" });
            return answer;
        }
        print!("confirm? {question} [y/N] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).is_err() {
            return false;
        }
        matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
    }
}

/// Records everything and answers confirmations from a fixed value (tests).
#[derive(Default)]
pub struct RecordingIo {
    pub answer: bool,
    pub lines: Mutex<Vec<String>>,
}

impl RecordingIo {
    pub fn new(answer: bool) -> Self {
        Self { answer, lines: Mutex::new(Vec::new()) }
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().map(|l| l.clone()).unwrap_or_default()
    }

    fn push(&self, s: String) {
        if let Ok(mut l) = self.lines.lock() {
            l.push(s);
        }
    }
}

impl UserIo for RecordingIo {
    fn status(&self, text: &str) {
        self.push(format!("status: {text}"));
    }

    fn say(&self, text: &str) {
        self.push(format!("say: {text}"));
    }

    fn confirm(&self, question: &str) -> bool {
        self.push(format!("confirm: {question} -> {}", self.answer));
        self.answer
    }
}
