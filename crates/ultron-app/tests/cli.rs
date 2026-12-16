//! The `ultron` binary end to end, in dry-run mode (nothing is pressed or clicked).

use std::process::Command;

fn ultron() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ultron"));
    // A config path that doesn't exist gives the defaults, whatever the working directory holds.
    c.args(["--config", "no-such-dir/ultron.toml"]);
    c
}

#[test]
fn dry_run_instant_command_prints_what_it_would_press() {
    let out = ultron().args(["--dry-run", "--text", "volume up 10"]).output().expect("run ultron");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout: {stdout}\nstderr: {stderr}");
    assert!(stdout.contains("would press volumeup x5"), "stdout: {stdout}");
    assert_eq!(stderr.matches("dry run: would").count(), 5, "stderr: {stderr}");
}

#[test]
fn dry_run_open_does_not_launch() {
    let out = ultron().args(["--dry-run", "--text", "open notepad"]).output().expect("run ultron");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(stdout.contains("dry run: would launch notepad"), "stdout: {stdout}");
}

#[test]
fn help_lists_flags() {
    let out = ultron().arg("--help").output().expect("run ultron");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    for flag in ["--text", "--dry-run", "--yes", "--delay", "--config"] {
        assert!(stdout.contains(flag), "missing {flag} in help: {stdout}");
    }
}

#[test]
fn unknown_flag_fails() {
    let out = ultron().arg("--frobnicate").output().expect("run ultron");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown argument"));
}
