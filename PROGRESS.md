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

## 2026-12-16 Browser close safety; apps hidden in the tray
- Owner report: "close the gmail tab" closed every tab. Log: the first request pressed Ctrl+W (correct); the follow-up "close this Gmail tab" made the model click e4, the browser window's Close button. Now, in a browser (msedge/chrome/firefox/brave/opera/vivaldi/arc), clicking a button named Close/Exit, Alt+F4, Ctrl+Shift+W and Ctrl+Shift+Q need confirmation ("closes the whole browser window with all its tabs"). The prompt tells the model Ctrl+W closes one tab. Test `closing_a_whole_browser_window_needs_confirmation`.
- Owner report: "open discord" didn't show the app (it was running, hidden in the tray), so the model fell back to discord.com. `launch` now, when nothing comes to the front within 5 s, focuses a visible window of the app or shows its hidden top-level window (EnumWindows: hidden, unowned, not a tool window, titled; matched by exe/title score >= 80).
- Check: tests 309 passed, 0 failed, 8 ignored; clippy clean.

## 2026-12-15 Busy browser windows; "close gmail" no longer closes the browser
- Owner report: after "open gmail" worked, "close gmail but leave my other tabs open" failed with Ollama HTTP 400 "prompt is longer than the context length". Edge with ~40 tabs plus the Gmail list exceeded num_ctx 8192 (probed: Ollama honours num_ctx up to 32k on this machine).
- Default `llm.num_ctx` 8192 -> 16384. The planner now sizes the screen description to the context (`tree_budget`, ~2.5 chars/token after a 3.5k-token reserve) and, if Ollama still says the prompt is too long, halves it and retries (test `too_long_prompt_is_retried_with_a_smaller_screen`). Element names are clipped to 100 chars in the prompt.
- Found while reading the instant path: "close gmail" focused Edge by its title and pressed Alt+F4, which would close the whole browser. Now, when the focused window is a browser and the spoken name isn't the browser itself, instant close presses Ctrl+W (that tab only). "close the gmail tab" parses as close gmail. e2e test `closing_a_site_in_a_browser_closes_only_its_tab`.
- Check: tests 308 passed, 0 failed, 8 ignored; clippy clean.

## 2026-12-15 Fixes from the first live use
- Owner's first live run worked: open/close Spotify, voice dictation into the Claude prompt box.
- **Snipping Tool broken while Ultron ran** (confirmed: worked when hotkeys were paused). Cause: always-on low-level keyboard/mouse hooks. Push-to-talk is now a registered hotkey (RegisterHotKey Ctrl+Space, release detected by polling key state every 30 ms); the hooks are installed only while Ctrl+Space is held (to swallow Space auto-repeat) or a request runs (Esc / key / click stops it). Idle Ultron watches no input. Esc Esc double press replaced by a single Esc during a run; `HotkeyState` replaced by a pure `hotkeys::action()`.
- **URL typed into the wrong window** ("open a new browser tab and paste the gmail url": a new browser window opened, the text landed in the previous window). Fixes: `launch` waits up to 5 s for the foreground window to change (+400 ms); the planner drops the rest of a plan after a successful `open` and re-reads the screen (test `open_rereads_the_screen_before_typing`); WinDesktop refuses untargeted `type` and non-media `press` when the foreground window differs from the one observed, so the planner replans instead of typing blind.
- **Websites**: `open` accepts URLs, bare domains and well-known site names (gmail, youtube, github, ...), opened in the default browser via ShellExecute (http/https only). Prompt updated.
- Check: build ok; tests 300+ passed, 0 failed; clippy clean. Release binary not rebuilt: two ultron-tray.exe instances started by the owner lock it.

## 2026-12-15 M13 manual test script + M14 docs: done (merged from agent/m13-m14-docs, ee981ff + 11c8502); fixes from the docs review
- `docs/manual-tests.md`: 7 parts from safest to riskiest (build/tests, the 8 ignored live tests, dry-run CLI, live CLI on Notepad, tray dry run, tray live, safety checks), pass/fail criteria, results table, what to report back. The live run itself is for the owner.
- `README.md` (status, requirements, setup, usage, config reference, safety, architecture, limitations, credits) and `ultron.example.toml`.
- Issues the docs agent found while reading the code, now fixed:
  - Instant-command key presses were gated against stale window info: the pipeline now observes before instant presses and again after switching apps.
  - The prompt-injection detector was unused: every observation is now scanned; matches show an overlay warning and are listed to the planner as text to ignore (new e2e test).
  - `hotkey.kill_double_press_ms` is now used. `--help` no longer prints stray backticks. Dry-run instant commands say "would press".
  - Still not wired (documented): `hotkey.push_to_talk`/`hotkey.kill` keys (hard-coded Ctrl+Space / Esc), `llm.decider_model`, `stt.sample_rate`, `safety.confirm_risky`.
- **Live model check:** `ULTRON_TEST_MODEL=gemma4:12b cargo test -p ultron-brain --test ollama_mock -- --ignored live_ollama` passed: valid plan (click editor, type "hello", done) first try; 13.2 s with model load, 1.8 s warm.
- Check: build ok; `cargo test --workspace` 300 passed, 0 failed, 8 ignored; clippy clean.
- **All milestones M0-M14 are ticked.** What remains is the owner's hands-on run of docs/manual-tests.md.

## 2026-12-15 M12 End to end (dry-run): done
- `crates/ultron-app/tests/e2e.rs` (11 tests): real `Pipeline` + `Planner` + `Worker` + safety gate + action log, with `ScriptedProvider` and `FakeDesktop` (Notepad-like tree with a Delete button and a password field). Covers: plan in code fences executes and finishes; dry run executes nothing; risky click asks and respects No / runs after Yes; password typing blocked even with Yes; unknown element id retried; failed step triggers a replan; instant commands skip the model ("Hey Ultron, could you open Spotify?", "volume up"); kill switch mid-run stops the next click; step limit; empty request.
- `crates/ultron-app/tests/cli.rs` (4 tests): the `ultron` binary with `--dry-run --text` for "volume up 10" (5 described presses, nothing pressed) and "open notepad" (not launched), `--help`, unknown flag.
- **Bug found and fixed:** a blocked attempt to type into a password field wrote the typed text into actions.jsonl (the redactor only catches text that looks like a secret). The worker now logs `[redacted]` for any typing into password fields or blocked typing.
- `FakeDesktop::done` is now shared (`Arc<Mutex<..>>`) so tests can read it after the worker owns the desktop.
- Check: build ok; `cargo test --workspace` 299 passed, 0 failed, 8 ignored; clippy clean.
- Waiting on: docs agent (`agent/m13-m14-docs`).

## 2026-12-15 M8 STT + M9 Mic/VAD: done (merged from agent/m8-m9-stt, 8798197 + fe650f6); speech wired into the tray app
- Engine: official `sherpa-onnx` crate 2.0.4, statically linked; its build script downloads the prebuilt static lib from k2-fsa GitHub releases (first build ~6 min, per build profile). No CMake.
- Model: NVIDIA Parakeet TDT 0.6B v3 int8 on CPU (488 MB, SHA-256 pinned). `crates/ultron-stt/scripts/fetch-models.ps1` downloads only from k2-fsa releases into `models/` (gitignored). The agent's downloaded copy was copied into this checkout's `models/`.
- Fixtures (SAPI TTS, 8 phrases): WER 3.7% (1/27 words), 80-170 ms per phrase, model load ~2.2 s.
- `Microphone` (cpal) push-to-talk with 30 s cap, own windowed-sinc resampler to 16 kHz, energy VAD trimming, WER utilities.
- App: `ears::SttEars` (mic + transcriber, VAD-trimmed) created on the runner thread; if the model or mic is missing the overlay says why (`NoEars`). Tray app smoke test: model loaded in 2.2 s, mic "Mic in at front panel (Pink) (Realtek(R) Audio)" at 48 kHz stereo.
- Merge: Cargo.lock regenerated. Check: build ok; `cargo test --workspace` 284 passed, 0 failed, 8 ignored (fixture WER test ran with the model); clippy clean.
- Not verified: a real spoken push-to-talk round trip (needs a person at the mic) - in the manual tests.

## 2026-12-15 M11 App shell: done (speech hook-up pending M8/M9)
- `ultron-app` is now a lib + `ultron` binary.
  - `pipeline::Pipeline::handle(text)`: instant command (via `parse_instant` -> launch / focus app / gated key presses) or `Planner::run`; kill switch bridged to the planner's cancel flag.
  - `worker::Worker`: one desktop thread (UI Automation is apartment-bound). Every command: safety gate (target = id or focused element, window title, exe name, elevation) -> confirmation via `UserIo` -> act or, in dry run, describe -> JSONL action log.
  - `desktop::Desktop` trait + `FakeDesktop` for tests; `win_desktop::WinDesktop` reads the foreground window (screenshot attached when the tree has < 8 nodes), clicks via UIA patterns with a real-click fallback, types by focusing then `type_text`, scrolls via the Scroll pattern or the wheel, `click_xy` through the screenshot mapping, switches apps by matching window title/exe.
  - `gui`: tray icon (Quit), bottom-centre status overlay (click-through, never takes focus), low-level hooks: hold Ctrl+Space = push-to-talk (swallowed), Esc Esc = stop, any click/key from the user while a run is active stops it (Ultron's own input is skipped by its `INPUT_TAG`), confirmations in a topmost Yes/No box (default No) that doesn't count as user interruption.
  - `ears::Ears` trait, `NoEars` placeholder until the speech crate is merged.
- CLI: `ultron --text "..." [--dry-run] [--yes|--no] [--delay N] [--config ultron.toml]`; plain `ultron` starts the tray app.
- Check: build ok; `cargo test --workspace` 246 passed, 0 failed, 7 ignored; clippy clean. `ultron --dry-run --text "volume up 10"` printed 5 gated volumeup presses; tray app started in dry run and ran 6 s without error (killed by timeout, so its tray icon may linger until hovered). Confirmed Ollama has `gemma4:12b` loaded-able at 127.0.0.1:11434.
- Not verified live: a planner run against a real window (my attempt was blocked because its cleanup would have closed every Notepad), real SendInput, the hooks with real typing. These go in docs/manual-tests.md (M13).
- Next: M12 end-to-end dry-run test with a mock LLM; wire speech when `agent/m8-m9-stt` lands.

## 2026-12-15 M4 Input, M6 Brain, M7 Instant commands, M10 Capture: done (merged from agent branches)
- **M4** (`agent/m4-input`, a870719): `press` (chords and sequences, scan codes), `type_text` (unicode, surrogates, newlines), mouse move/click/double/drag/scroll, `make_dpi_aware`, `focus_window` (AttachThreadInput + verification), `find_app`/`launch_app` (Start menu .lnk, PATH .exe/.com only, Get-StartApps/shell:AppsFolder, App Paths). All injected input tagged `INPUT_TAG` ("ULTR") in dwExtraInfo so the app can tell its own input from the user's. Pure modules keys/coords/mouse/apps unit-tested (54). SendInput/focus/launch never run live yet.
- **M6+M7** (`agent/m6-m7-brain`, f2306d5 + 983da0a): `LlmProvider` trait, `OllamaProvider` (/api/chat, JSON mode, images, keep_alive -1 sent as number, clear errors for not running / model missing / timeout), `ScriptedProvider` fake, prompt builder (grammar, untrusted-screen-text rule, tree in `<ui_tree>`, last 10 history steps), `Planner` with parse-error retries, id validation against the tree, cancellation, `Executor` trait and `run` loop (step limit, 3 consecutive failures, any safety refusal ends the run). `parse_instant` for open/close/switch/minimize/maximize/volume/media/kill with ~75 transcript cases. 11 wiremock tests.
- **M10** (`agent/m10-capture`, e2f9277 + dbf3f0c): `capture(Target, Backend)` via Windows.Graphics.Capture with GDI fallback, monitor list with DPI, `Frame::into_screenshot(max_width)`, `Mapping` screenshot<->screen coords (negative origins ok), JPEG/PNG/base64, tile-based `ChangeDetector`. Release timings: WGC ~20-25 ms after a ~260 ms first call per thread, GDI ~36 ms, downscale+JPEG ~55 ms. Live capture test passed once.
- Merge: Cargo.lock conflict resolved by regenerating. Check on main: build ok; `cargo test --workspace` 228 passed, 0 failed, 7 ignored; clippy `--all-targets -D warnings` clean.
- Integration notes for M11: run capture on one long-lived thread; app needs a tokio runtime with time; WGC may draw a yellow border on Win10 (use GDI if it bothers); launcher gets lowercase spoken names; Store apps return no PID.
- Still running: M8+M9 speech agent (`agent/m8-m9-stt`).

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

