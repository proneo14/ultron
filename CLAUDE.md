# Ultron: working rules

Read SPEC.md (what to build, milestones) and PROGRESS.md (what's done, blockers)
before doing anything.

## Each iteration
1. Take the first unchecked milestone in SPEC.md that isn't blocked and isn't
   marked _(assigned: branch ...)_. Assigned milestones are being built by parallel
   agents on their own branches; the main session merges them into `main`.
   If nothing is free, merge finished agent branches or wait.
2. Build it, with tests. Keep the change to that milestone.
3. Run `cargo build --workspace`, `cargo test --workspace`, and
   `cargo clippy --workspace -- -D warnings`. All three must pass.
4. Tick the milestone in SPEC.md only if its check passed. Add an entry to
   PROGRESS.md (newest first).
5. Commit to the current branch with a message like `M3: UI Automation actions`,
   then `git push`. Commit and push at sensible checkpoints inside a milestone
   too (each must build), so there are many versions to go back to. Never
   force-push. Never rewrite history.
6. Commit messages carry no attribution: no `Co-Authored-By` trailer, no
   "Generated with Claude" line. The author is the repo owner only.

If a milestone is stuck after two real attempts, mark it blocked in PROGRESS.md
with the error and what was tried, then move to the next one.

## Unattended-safety rules (must follow)
- Never drive the real desktop in unattended runs: no SendInput, no clicking or
  typing into windows. Tests that touch the desktop, mic, or live Ollama are
  `#[ignore]` and are not run unless `ULTRON_LIVE_TESTS=1` is set by the user.
- The only exception: UI Automation tests may act on a notepad.exe the test spawned
  itself (by PID) and must kill it afterwards. Never touch other windows.
- Don't install system software (winget, choco, MSI, Ollama, CMake), don't change
  system settings, don't modify files outside this repo except `%LOCALAPPDATA%\ultron`.
  Record what's needed under "Blockers for the user" in PROGRESS.md.
- Downloads: crates from crates.io, and model files only from the official k2-fsa
  sherpa-onnx GitHub releases, via `scripts/fetch-models.ps1`. Model files go in
  `models/` (gitignored). Nothing else.
- Don't pull large Ollama models. Use the mock server for tests.

## Code conventions
- Rust 2021 edition, `windows` crate for Win32/WinRT, `anyhow` in binaries,
  `thiserror` in libraries, `tracing` for logs, `tokio` for async.
- No `unwrap()` outside tests. Every `unsafe` block has a `// SAFETY:` comment.
- Keep Windows-only code behind `#[cfg(windows)]` so pure logic stays unit-testable.
