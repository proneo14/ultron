//! Append-only action log: one JSON object per executed command.
//!
//! Default location: `%LOCALAPPDATA%\ultron\logs\actions.jsonl`. Text that
//! looks like a secret (card number, IBAN, password) is redacted before it is
//! written.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use ultron_core::Command;

use crate::gate::Verdict;
use crate::secrets::looks_like_secret;
use crate::SafetyError;

/// Placeholder written instead of sensitive typed text.
pub const REDACTED: &str = "[redacted]";

/// One log line.
#[derive(Debug, Clone, Serialize)]
pub struct ActionRecord {
    /// Unix time in milliseconds.
    pub ts_ms: u64,
    /// The command, as in the plan grammar (typed secrets redacted).
    pub command: serde_json::Value,
    /// The gate's verdict for it.
    pub verdict: Verdict,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub window: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub process: String,
    /// "ok", "error: ...", "dry-run", ...
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

impl ActionRecord {
    /// A record stamped with the current time.
    pub fn new(cmd: &Command, verdict: Verdict) -> Self {
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self {
            ts_ms,
            command: redacted_command(cmd),
            verdict,
            window: String::new(),
            process: String::new(),
            outcome: None,
        }
    }

    pub fn window(mut self, title: &str, process: &str) -> Self {
        self.window = title.to_owned();
        self.process = process.to_owned();
        self
    }

    pub fn outcome(mut self, outcome: impl Into<String>) -> Self {
        self.outcome = Some(outcome.into());
        self
    }
}

/// Serialize `cmd`, replacing secret-looking typed text with [`REDACTED`].
pub fn redacted_command(cmd: &Command) -> serde_json::Value {
    let mut v = serde_json::to_value(cmd).unwrap_or(serde_json::Value::Null);
    if let Command::Type { text, .. } = cmd {
        if looks_like_secret(text).is_some() {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("text".into(), serde_json::Value::String(REDACTED.into()));
            }
        }
    }
    v
}

/// Writes [`ActionRecord`]s to a JSON-lines file.
#[derive(Debug, Clone)]
pub struct ActionLog {
    path: PathBuf,
}

impl ActionLog {
    /// Log to `path`. Parent directories are created on first write.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Log to the default path under `%LOCALAPPDATA%`.
    pub fn open_default() -> Result<Self, SafetyError> {
        Ok(Self::new(Self::default_path()?))
    }

    /// `%LOCALAPPDATA%\ultron\logs\actions.jsonl`.
    pub fn default_path() -> Result<PathBuf, SafetyError> {
        let base = std::env::var_os("LOCALAPPDATA").ok_or(SafetyError::NoLogDir)?;
        Ok(PathBuf::from(base)
            .join("ultron")
            .join("logs")
            .join("actions.jsonl"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append one record as a single line.
    pub fn append(&self, record: &ActionRecord) -> Result<(), SafetyError> {
        if let Some(dir) = self.path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        let mut line = serde_json::to_string(record)?;
        line.push('\n');
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        f.write_all(line.as_bytes())?;
        tracing::debug!(path = %self.path.display(), "logged action");
        Ok(())
    }

    /// Shortcut: build a record for `cmd` and append it.
    pub fn log(&self, cmd: &Command, verdict: Verdict, outcome: &str) -> Result<(), SafetyError> {
        self.append(&ActionRecord::new(cmd, verdict).outcome(outcome))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "ultron-safety-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn appends_one_json_line_per_command() {
        let dir = temp_dir("log");
        let log = ActionLog::new(dir.join("logs").join("actions.jsonl"));
        log.log(
            &Command::Open {
                app: "notepad".into(),
            },
            Verdict::Allow,
            "ok",
        )
        .expect("append");
        let rec = ActionRecord::new(
            &Command::Press {
                keys: "ctrl+s".into(),
            },
            Verdict::Allow,
        )
        .window("*Untitled - Notepad", "notepad.exe")
        .outcome("ok");
        log.append(&rec).expect("append");

        let text = std::fs::read_to_string(log.path()).expect("read");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let first: serde_json::Value = serde_json::from_str(lines[0]).expect("json");
        assert_eq!(first["command"]["cmd"], "open");
        assert_eq!(first["verdict"]["verdict"], "allow");
        let second: serde_json::Value = serde_json::from_str(lines[1]).expect("json");
        assert_eq!(second["command"]["keys"], "ctrl+s");
        assert_eq!(second["process"], "notepad.exe");
        assert!(second["ts_ms"].as_u64().is_some_and(|t| t > 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redacts_secrets_but_keeps_plain_text() {
        let secret = Command::Type {
            target: Some("e2".into()),
            text: "4111 1111 1111 1111".into(),
        };
        let v = redacted_command(&secret);
        assert_eq!(v["text"], REDACTED);
        assert_eq!(v["target"], "e2");
        let plain = Command::Type {
            target: None,
            text: "hello from ultron".into(),
        };
        assert_eq!(redacted_command(&plain)["text"], "hello from ultron");
    }

    #[test]
    fn default_path_is_under_localappdata() {
        if std::env::var_os("LOCALAPPDATA").is_some() {
            let p = ActionLog::default_path().expect("path");
            assert!(p.ends_with(Path::new("ultron").join("logs").join("actions.jsonl")));
        }
    }
}
