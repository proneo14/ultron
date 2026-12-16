# Progress log

Newest entry first. Each loop iteration adds one entry:

```
## <date time> M<n> <title>: done | partial | blocked
- What was built
- Check run and its result (command + pass/fail counts)
- Problems, decisions, anything the user must do
- Next step
```

## Blockers for the user
(Things the agent can't do unattended, e.g. installing software, granting permissions.)

- Ollama is installed (not on PATH for the agent shell yet). Check the exact Gemma 4 tag with `ollama list` and set it in `ultron.toml` if it differs from `gemma4:12b`.
- CMake is not installed. Prefer crates with prebuilt binaries; if one truly needs CMake, log it here.

## Log

## 2026-12-15 M5 Safety: done (merged from agent/m5-safety, 320b096)
- `ultron-safety`: `gate::check(&Command, &GateContext) -> Verdict` (Allow / NeedsConfirmation / Block). Blocks: acting on elevated windows, typing or pasting into password/PIN/OTP fields. Confirms: pay/buy/delete/send/post/submit/accept/"Don't save" clicks (whole-word, negations like Undo/Cancel ignored), shift+delete, Delete in Explorer, ctrl+enter, closing windows with unsaved changes, typing card numbers (Luhn) / IBANs (mod-97) / password-like tokens, blind clicks during money/delete/send requests.
- `injection`: `SCREEN_TEXT_IS_UNTRUSTED` prompt snippet and `detect_injection` for prompt-injection-like screen text. `kill`: `KillSwitch` + `DoublePress`. `log`: JSONL action log with secret redaction. `elevation` (Windows): `is_process_elevated_or_unknown(pid)`.
- Check after merge on main: build ok; `cargo test --workspace` 96 passed, 0 failed, 3 ignored; clippy clean.
- Integration notes for M11/M12: pass the focused element as `target` for untargeted `type`/`press`; the app must compute `elevated` per target window. Expected harmless false positives: Accept/Confirm buttons, alt+s, 8+ char mixed tokens.

## 2026-12-15 M3 UI Automation act: done
- `ultron-ui::act`: `Snapshot::activate(id)` (Invoke, else Toggle, else SelectionItem, else Expand/Collapse; returns which), `set_value` / `get_value` (Value pattern; refuses password, disabled and read-only fields, re-checks password on the live element), `focus`, `scroll(id, dir, amount)` (Scroll pattern, small steps). No pointer movement or keystrokes. Unsupported controls return `UiError::Unsupported` so the executor can fall back to a real click at `Bounds::center()` (M4).
- Check: build ok; `cargo test --workspace` 55 passed, 0 failed, 2 ignored; clippy clean. Live tests (`cargo test -p ultron-ui --test live_notepad -- --ignored --test-threads=1`) both passed: set "hello from ultron" in a spawned Notepad and read it back, activated the File menu (Invoked); Notepad killed without saving.
- Parallel agents are building M4, M5, M6+M7, M8+M9 and M10 on `agent/*` branches; `.claude/worktrees/` is now gitignored.
- Next: merge agent branches as they finish; M11 needs them.

## 2026-12-15 M2 UI Automation read: done
- `ultron-ui::tree`: platform-independent `RawNode` -> `UiTree` pruning: drops offscreen/zero-size nodes, flattens anonymous panes/groups, drops empty text, keeps unnamed interactive controls, breadth-first node cap (default 300), ids `e0..` in reading order, `handle_of(id)` maps back to live elements. Output as compact JSON or token-cheap prompt text (`e3 button "Save" @x,y wxh [flags]`).
- `ultron-ui::win` (Windows only): `UiReader` over the `uiautomation` 0.26 crate, control-view walk (depth 40, 5000 raw nodes max), foreground window or window by PID, values read only for edit/document/combobox and never for password fields. `Snapshot::element(id)` returns the live `UIElement` for M3.
- `cargo run -p ultron-ui --example ui-dump [-- --pid N --json --max N]` (read-only).
- Check: build ok; `cargo test --workspace` 51 passed, 0 failed, 1 ignored; clippy `--all-targets -D warnings` clean. Live test `cargo test -p ultron-ui --test live_notepad -- --ignored` passed: spawned Notepad, read 25 nodes (menus, editor, status bar), Notepad killed afterwards.
- MSRV raised to 1.85.
- Next: M3 UI Automation act.

## 2026-12-15 M1 Core: done
- `ultron-core`: `Command` enum (open, click, double, type, press, scroll, wait, click_xy, say, done), `Plan`, tolerant `parse_plan` (code fences, prose around JSON, bare array, single command; truncated output is an error; steps after `done` dropped), field validation (element ids `e<n>`, wait <= 10 s, scroll 1..=20, non-empty text/keys).
- `Config` from `ultron.toml` with defaults for every field, unknown keys rejected, value checks. `ParseError` / `ConfigError` via thiserror.
- Check: build ok; `cargo test --workspace` 38 passed, 0 failed (32 in ultron-core); clippy `--all-targets -D warnings` clean.
- Default model tags in config (`qwen3-vl:8b`, `gemma4:e4b`) are unverified against the Ollama library; change them in `ultron.toml`.
- Next: M2 UI Automation read.

## 2026-12-15 M0 Workspace: done
- Cargo workspace with 8 crates (core, stt, ui, input, capture, brain, safety, app); `ultron` binary links all of them.
- Check: `cargo build --workspace` ok; `cargo test --workspace` 7 passed, 0 failed; `cargo clippy --workspace -- -D warnings` clean.
- `.gitignore` covers target/, models/, *.onnx.
- Next: M1 Core (command grammar, tolerant parser, config).

