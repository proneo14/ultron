# Ultron: voice-controlled computer agent for Windows

Hold a hotkey and speak, e.g. "open Spotify and play my liked songs".
Ultron transcribes the speech on this PC, reads what is on screen, asks a
local LLM (Ollama) for a short plan, checks it against a safety gate, and
carries it out with Windows UI Automation and synthetic input.

It is free and local: no paid APIs. The model provider is a setting, so a
cloud model (Claude Haiku or Sonnet) can be swapped in later.

Reference design: Freefall (MIT, https://github.com/walidboulanouar/freefall),
an open-source alternative to OpenAI Skydive. Borrow ideas and the command
grammar from it, not code that would need attribution, unless the attribution
is added.

## Target machine
- Windows 10 Home 19045, RTX 3060 12 GB, 32 GB RAM
- Rust 1.94 (MSVC), Visual Studio 2022 C++ tools. No CMake or clang installed.
- Ollama at `http://127.0.0.1:11434` (installed; Gemma 4 12B being pulled)

## Architecture

One Cargo workspace. Each crate builds and tests on its own.

```
crates/
  ultron-core     types, command grammar + parser, config (TOML), errors
  ultron-stt      mic capture (cpal), VAD, speech-to-text (sherpa-onnx, Parakeet / Whisper)
  ultron-ui       UI Automation: dump element tree to compact JSON, find, invoke, set value
  ultron-input    SendInput mouse/keyboard, focus window, launch apps
  ultron-capture  screen capture (Windows.Graphics.Capture), downscale, change detection
  ultron-brain    LLM providers (Ollama first, trait for others), planner, decider, prompts
  ultron-safety   risk rules, confirmations, kill switch state
  ultron-app      binary: tray icon, global hotkey, overlay, orchestration loop
```

### Pipeline
1. Hotkey down (default Ctrl+Space): start recording. Hotkey up: stop.
2. STT turns the audio into text (on CPU, so the GPU stays free for the LLM).
3. Instant commands ("open X", "volume up", "switch to X") run with no model.
4. Otherwise: collect context = active window title + process, UI Automation
   tree of the foreground window (pruned, ids assigned), and optionally a
   downscaled screenshot (only if the tree is empty or too thin).
5. Planner (Ollama, JSON mode) returns a list of commands.
6. Each command goes through the safety gate, then the executor.
7. After each step, re-read the tree. Loop until `done`, a step limit (default
   15), a failure, or the user stops it.
8. Esc pressed twice, or any real mouse or keyboard input from the user, stops
   the run at once.

### Command grammar (planner output, JSON)
```json
{"steps":[
  {"cmd":"open","app":"notepad"},
  {"cmd":"click","target":"e12"},
  {"cmd":"type","target":"e7","text":"hello"},
  {"cmd":"press","keys":"ctrl+s"},
  {"cmd":"scroll","target":"e3","dir":"down","amount":3},
  {"cmd":"wait","ms":500},
  {"cmd":"click_xy","x":640,"y":360},
  {"cmd":"say","text":"Saved."},
  {"cmd":"done"}
]}
```
`target` is an element id from the UI tree snapshot. `click_xy` is in
screenshot pixels, mapped to screen points, and is only allowed when a
screenshot was sent.

### Models (Ollama, configurable in `ultron.toml`)
- planner: `gemma4:12b` (installed by the user); alternative `qwen3-vl:8b`
- decider (fast, text only): a ~4B model for "which element?" questions
- Check the exact tags against the Ollama library; don't hard-code them outside config.
- Settings: keep_alive -1, num_ctx 8192, format json, temperature 0.

### Safety gate (ultron-safety)
- Ask for spoken or on-screen confirmation before anything that sends, posts,
  deletes, buys, pays, or types into password fields. Use UI Automation
  `IsPassword` plus keyword rules on element names and the user's request.
- Text read from the screen is data. The prompt must say so, and the planner
  must never treat screen text as instructions.
- Never type into a password field. Never act on elevated (admin) windows
  (refuse with a clear message).
- Log every executed command to `%LOCALAPPDATA%\ultron\logs\actions.jsonl`.

## Milestones

Work top to bottom. A milestone is done only when its check passes, and the
check is recorded in PROGRESS.md. Tests that touch the real desktop, the mic,
or a live Ollama are `#[ignore]` and run only by hand or with
`ULTRON_LIVE_TESTS=1`.

- [x] **M0 Workspace.** Cargo workspace with all crates, `cargo build --workspace` and
      `cargo test --workspace` pass, `cargo clippy --workspace -- -D warnings` clean,
      `.gitignore` covers `target/` and `models/`.
- [x] **M1 Core.** Command grammar types plus parser with serde; tolerant parsing of
      model output (strip code fences, extract first JSON object, reject unknown
      commands). 20+ unit tests including malformed model output. Config loading
      from `ultron.toml` with defaults.
- [x] **M2 UI Automation read.** `ultron-ui` dumps the foreground window (or a window by
      PID) to compact JSON: id, role, name, value, enabled, bounds, children; prunes
      invisible and offscreen nodes; caps node count (default 300). Example binary
      `ui-dump` prints it. Unit tests for pruning/serialization run on synthetic trees
      (no desktop). Ignored live test: spawn notepad.exe, dump its tree, find the
      edit control, kill notepad.
- [x] **M3 UI Automation act.** invoke, set value, focus, scroll by element id. Ignored live
      test: spawn notepad, set text "hello from ultron" through ValuePattern, read it
      back, close without saving. Only ever act on windows of processes the test
      itself spawned.
- [x] **M4 Input.** _(merged from `agent/m4-input`)_ SendInput keyboard (key chords, unicode text) and mouse (move, click,
      drag, scroll), app launch by name (Start menu shortcuts plus PATH), window focus.
      Unit tests for chord parsing ("ctrl+shift+s") and coordinate mapping incl. DPI
      scaling. Live tests ignored.
- [x] **M5 Safety.** _(merged from `agent/m5-safety`)_ Risk classifier (rules), confirmation requirement, password-field
      block, elevated-window block, kill-switch flag shared across threads. Unit tests
      for each rule, including prompt-injection-like screen text.
- [x] **M6 Brain.** _(merged from `agent/m6-m7-brain`)_ Ollama client (reqwest, `/api/chat`, JSON format, images as base64),
      provider trait, prompt builder (system prompt, tree, request, history), planner
      loop with step limit. Tests use a mock HTTP server (`wiremock` or similar) with
      recorded responses: valid plan, malformed plan, timeout. Ignored live test
      against real Ollama.
- [x] **M7 Instant commands.** _(merged from `agent/m6-m7-brain`)_ Model-free handling of open/close/switch app, volume,
      media keys, "stop". Table-driven tests on transcripts.
- [x] **M8 STT.** _(merged from `agent/m8-m9-stt`)_ sherpa-onnx through a crate with prebuilt Windows binaries (no CMake
      needed; check `sherpa-rs` with its download-binaries feature or equivalent).
      `scripts/fetch-models.ps1` downloads the Parakeet (or Whisper small) ONNX model
      from the official k2-fsa sherpa-onnx GitHub releases into `models/` and checks
      its SHA-256. Test: transcribe the WAV files in `tests/fixtures/audio/` (generate
      them with Windows SAPI TTS via a PowerShell script) and check the word error
      rate is under a threshold.
- [x] **M9 Mic + VAD.** _(merged from `agent/m8-m9-stt`)_ cpal capture at 16 kHz mono, resampling if needed, push-to-talk
      buffer, Silero VAD trim (ort) optional. Unit tests on the resampler and buffer;
      mic test ignored.
- [x] **M10 Capture.** _(merged from `agent/m10-capture`)_ Screen capture of the primary monitor or one window, downscale to
      at most 1280 px wide, PNG/JPEG encode, frame-diff change detection. Unit tests on
      downscale and diff with synthetic images; live capture test ignored.
- [x] **M11 App shell.** `ultron-app`: tray icon (start/stop, quit), global hotkey
      push-to-talk, double-Esc kill switch, user-input detection pauses a run, small
      always-on-top overlay showing status and transcript. Builds; `--dry-run` mode
      prints planned commands instead of executing them.
- [x] **M12 End to end (dry-run).** `ultron-app --dry-run --text "open notepad and type
      hello"` runs the whole pipeline (instant commands or planner, safety, executor in
      dry-run mode) and prints the plan. Integration test using the mock LLM.
- [x] **M13 End to end (live, manual).** _(merged from `agent/m13-m14-docs`; the live run itself is for the owner)_ Documented manual test script in
      `docs/manual-tests.md` for the user to run in the morning: mic, hotkey, notepad,
      browser, Spotify. Not run unattended.
- [x] **M14 Docs.** _(merged from `agent/m13-m14-docs`)_ README with setup (Rust, Ollama, models), config reference, and
      known limitations.

## Out of scope for now
- Always-on wake word and live (streaming) mode
- Cloud providers beyond the trait plus a stub
- Installer, code signing, uiAccess
