# Ultron

Ultron is a voice-controlled agent for the Windows desktop, written in Rust.
You hold a hotkey and say something like "open Spotify and play my liked
songs". Ultron transcribes the speech on your PC, handles simple requests
("open notepad", "volume up") directly, and for everything else reads the
foreground window through Windows UI Automation (plus a screenshot when the
window exposes too little), asks a local LLM in Ollama for a short plan, checks
every step against a safety gate, and carries it out with UI Automation and
synthetic keyboard and mouse input. Everything runs locally: no paid APIs, no
cloud services.

## Status

**Pre-alpha.** It builds, the unit tests pass, and the individual pieces have
been checked in isolation, but the whole thing has not yet been used end to end
by a person on a real desktop. Treat it as something to test, not something to
rely on. The detailed log is in [PROGRESS.md](PROGRESS.md); the hands-on test
plan is in [docs/manual-tests.md](docs/manual-tests.md).

Verified so far (on the development machine: Windows 10 19045, RTX 3060 12 GB):

- `cargo build --workspace`, `cargo test --workspace` (about 300 tests) and
  `cargo clippy --workspace -- -D warnings` pass.
- UI Automation: the live Notepad tests passed (read a spawned Notepad's
  element tree, set and read back its text, open its File menu).
- Screen capture: the live capture test passed once (Windows.Graphics.Capture
  and GDI).
- Speech: the Parakeet model transcribes the test phrases (generated with
  Windows text-to-speech) at 3.7% word error rate, 80-170 ms per phrase, about
  2.2 s to load the model. In a tray-app smoke test the model loaded and the
  microphone opened.
- `ultron --dry-run --text "volume up 10"` prints the expected key presses; the
  tray app starts in dry-run mode without errors.
- The planner with the real `gemma4:12b` in Ollama: given a synthetic Notepad
  tree and "type hello into the document", it returned a valid plan (click the
  editor, type "hello", done) on the first attempt; about 13 s with the model
  load, 1.8 s warm.
- End to end with a scripted model and a fake desktop (M12): planning,
  execution, dry run, confirmations, password block, retries, replanning,
  instant commands, kill switch, step limit, prompt-injection flagging.

Not verified yet:

- Real synthetic input (SendInput typing, clicks, window focus, app launch) has
  never been run outside unit tests.
- A planner run against a real window with the real model.
- A spoken push-to-talk round trip with a person at the microphone.
- The keyboard and mouse hooks with real typing: push-to-talk, Esc Esc, and
  "your input stops a run".
- The confirmation dialog and the password-field block on a live desktop (the
  rules are unit-tested only).

## Requirements

- Windows 10 or 11, x64.
- Rust 1.85 or newer with the MSVC toolchain (`x86_64-pc-windows-msvc`, the
  rustup default on Windows).
- Visual Studio 2022 Build Tools (or Visual Studio) with the "Desktop
  development with C++" workload, for the MSVC linker and Windows SDK. CMake is
  not needed.
- [Ollama](https://ollama.com) running locally, with the planner model pulled:
  `ollama pull gemma4:12b`. A GPU that Ollama can use is strongly recommended;
  the development machine has an RTX 3060 12 GB.
- About 0.5 GB of disk for the speech model (NVIDIA Parakeet TDT 0.6B v3, int8,
  in sherpa-onnx format). Speech recognition runs on the CPU so the GPU stays
  free for the LLM.
- Internet access for the first build: the `sherpa-onnx` crate's build script
  downloads the prebuilt sherpa-onnx static library from the k2-fsa GitHub
  releases. This happens once per build profile (debug and release each
  download it) and takes several minutes.
- A microphone, for the tray app.

## Setup

All commands are PowerShell, run from the repository root.

1. Install Rust (from <https://rustup.rs>) and the Visual Studio C++ build
   tools. Check:

   ```powershell
   rustc --version
   cargo --version
   ```

2. Install Ollama, pull the model and check the exact tag:

   ```powershell
   ollama pull gemma4:12b
   ollama list
   ```

   If `ollama list` shows a different tag, put it in `ultron.toml` as
   `llm.planner_model` (step 5).

3. Build and run the tests:

   ```powershell
   cargo build --workspace
   cargo test --workspace
   ```

4. Download the speech model into `models\` (gitignored). The script downloads
   only from the official k2-fsa sherpa-onnx GitHub releases, checks the pinned
   SHA-256, and unpacks it with a small Rust helper (so it needs cargo):

   ```powershell
   powershell -ExecutionPolicy Bypass -File crates\ultron-stt\scripts\fetch-models.ps1
   ```

   Result: `models\sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8\` with
   `tokens.txt` and the encoder, decoder and joiner `.onnx` files.

5. Optional: copy the example config and edit it.

   ```powershell
   Copy-Item ultron.example.toml ultron.toml
   ```

6. Try a dry run (prints what it would do, sends no input):

   ```powershell
   .\target\debug\ultron.exe --dry-run --text "volume up"
   ```

Ultron looks for `ultron.toml` and `models\` relative to the current folder, so
start it from the repository root (or pass `--config` and set `stt.model_dir`
to an absolute path).

For a faster binary, `cargo build --release -p ultron-app` produces
`target\release\ultron.exe` (the first release build downloads sherpa-onnx
again).

## Usage

### Tray app

```powershell
cargo build --release -p ultron-app
Start-Process .\target\release\ultron-tray.exe                  # live, no terminal needed
Start-Process .\target\release\ultron-tray.exe -ArgumentList --dry-run  # describe steps only
```

`ultron-tray.exe` has no console window: you can close the terminal, double-click
it in Explorer, or put a shortcut to it in the Startup folder
(`shell:startup`). It finds `ultron.toml` and `models\` in the working directory
or next to/above the executable, so running it from `target\release` works.
`ultron.exe` without `--text` runs the same tray app tied to the terminal.

**Dry run means nothing happens on screen**: Ultron only shows what it *would*
do ("dry run: would launch spotify"). Leave `--dry-run` off to let it act.

Everything it hears and does is written to `%LOCALAPPDATA%\ultron\logs\ultron.log`
(tray menu: **Open log**); executed commands also go to `actions.jsonl` in the
same folder.

- An icon appears in the notification area (the generic Windows application
  icon). Click it for a menu: **Pause Ctrl+Space** / **Resume Ctrl+Space**,
  **Open log**, **Quit**.
- A small overlay near the bottom centre of the screen shows the status and the
  transcript, and hides itself 8 seconds after the last message. It never takes
  focus and clicks go through it.
- **Hold Ctrl+Space** and speak; release to send. Recording is capped at 30
  seconds, so split long dictation into several holds. Ctrl+Space is a normal
  registered Windows hotkey, so it doesn't reach the app in front.
- **Ultron watches no keyboard or mouse input while idle.** Its input hooks are
  installed only while you hold Ctrl+Space or while a request is running, so
  the Snipping Tool (Win+Shift+S) and other global shortcuts are unaffected.
- While a request is running, **Esc, any other key press, a mouse click or a
  wheel turn** of yours stops it. Moving the mouse without clicking does
  not. Ultron tags its own synthetic input so it doesn't stop itself.
- Risky steps open a topmost **Ultron: confirm** Yes/No box (default No).
  Answering it doesn't count as interrupting.

If the speech model or the microphone can't be loaded, the tray app still
starts and the overlay explains the problem on every Ctrl+Space.

### Command line

```text
ultron                                    tray app: hold Ctrl+Space and speak
ultron --text "open notepad and type hi"  one request from the terminal
       --dry-run                          print what would happen, do nothing
       --yes | --no                       answer confirmations automatically
       --delay 3                          wait N seconds first (switch to the target window)
       --config ultron.toml               config file (default: ./ultron.toml)
```

Short forms: `-t` for `--text`, `-n` for `--dry-run`, `-y` for `--yes`, `-c`
for `--config`, `-h` for `--help`.

- `--text` runs one request and exits. Ultron acts on the window in front, which
  is the terminal itself unless you use `--delay N` and click the target window
  during the countdown.
- In `--text` mode confirmations are asked in the terminal (`[y/N]`) unless
  `--yes` or `--no` is given. `--dry-run` answers yes automatically, so you see
  the whole plan.
- `--text` mode has **no keyboard hook**: Esc Esc and "your input stops it" only
  work in the tray app. Stop a `--text` run with Ctrl+C in its terminal.
- Logging goes to stderr. Set `RUST_LOG` for more, e.g. `$env:RUST_LOG = "debug"`
  (default level: `warn`).

Examples:

```powershell
.\target\debug\ultron.exe --dry-run --text "volume down 20"
.\target\debug\ultron.exe --dry-run --delay 3 --text "type hello world"
.\target\debug\ultron.exe --delay 3 --text "type hello world"
```

### What it understands

Requests are handled in one of two ways:

- **Instant commands**, with no model: open / launch / start an app, close,
  switch to (or "go to", "bring up"), minimize, maximize, volume up / down by an
  amount / set to a level, mute / unmute, play / pause, next / previous track,
  stop. Polite filler ("hey Ultron, could you please ...") is ignored. Anything
  more complex, such as "open spotify and play my liked songs", goes to the
  planner. Instant commands are English only.
- **Planner requests**: the model sees the foreground window's elements (ids
  like `e12`, role, name, position) and returns steps from this grammar:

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

  `click_xy` is only allowed when a screenshot was sent. After each round
  Ultron reads the window again and asks for the next steps, until the model
  says `done`, `limits.max_steps` rounds have passed, three steps in a row have
  failed, the safety gate refuses a step, or you stop it. `say` text is shown in
  the overlay (there is no text-to-speech).

## Configuration

Ultron reads `ultron.toml` from the current folder, or the file given with
`--config`. Every key is optional; a missing file means all defaults. Unknown
keys are rejected, so typos are reported. [ultron.example.toml](ultron.example.toml)
lists every key with its default.

| Key | Default | Meaning |
|-----|---------|---------|
| `hotkey.push_to_talk` | `"ctrl+space"` | **Not used yet**; push-to-talk is hard-coded to Ctrl+Space. Must not be empty. |
| `hotkey.kill` | `"esc"` | **Not used yet**; the kill key is hard-coded to Esc. |
| `hotkey.kill_double_press_ms` | `500` | **Not used**: a single Esc now stops a run, and no input is watched while idle. |
| `llm.provider` | `"ollama"` | Only `"ollama"` is accepted. |
| `llm.base_url` | `"http://127.0.0.1:11434"` | Ollama address. Must start with `http://` or `https://`. |
| `llm.planner_model` | `"gemma4:12b"` | Model that writes plans. Use the tag from `ollama list`. Should be a vision model (screenshots are sent for windows with fewer than 8 UI elements). |
| `llm.decider_model` | `"gemma4:e4b"` | **Not used yet**; reserved for a small "which element?" model. Tag unverified. |
| `llm.keep_alive` | `"-1"` | Ollama `keep_alive`. `-1` keeps the model loaded; a number is seconds; a duration like `"5m"` is passed through. |
| `llm.num_ctx` | `16384` | Context window in tokens. At least 1024. The screen description is trimmed to fit. Busy windows (a browser with many tabs) need about 16k; 8k runs out. |
| `llm.temperature` | `0.0` | 0.0 to 2.0. |
| `llm.timeout_secs` | `60` | Timeout for one Ollama request. |
| `limits.max_steps` | `15` | Most planner rounds per request, 1 to 100. |
| `limits.max_ui_nodes` | `300` | Most UI elements sent to the model per screen. Above 0. |
| `limits.screenshot_max_width` | `1280` | Screenshots are downscaled to this width or less. At least 320. |
| `stt.model_dir` | `"models"` | Speech model folder, or a parent folder containing it. Relative to the current folder. |
| `stt.sample_rate` | `16000` | **Not used yet**; audio is always resampled to 16 kHz. |
| `stt.threads` | `4` | CPU threads for speech recognition. |
| `safety.confirm_risky` | `true` | **Not used yet**; confirmations are always on. |
| `safety.dry_run` | `false` | `true` behaves like `--dry-run` everywhere. |

Environment variables: `RUST_LOG` (log level, e.g. `debug`);
`ULTRON_LIVE_TESTS=1` and `ULTRON_TEST_MODEL` (live tests only, see
[docs/manual-tests.md](docs/manual-tests.md)); `ULTRON_STT_MODEL_DIR` (model
folder for the speech fixture test).

## How safety works

Every step, whether it comes from the planner or from an instant command's key
presses, goes through the safety gate in `ultron-safety` before it runs. The
gate returns Allow, NeedsConfirmation or Block.

**Blocked** (Ultron refuses and ends the request with a message):

- Acting on a window whose process runs as administrator. A process Ultron
  can't inspect counts as elevated.
- Typing or pasting into a password field (UI Automation `IsPassword`, or an
  edit field named like "Password" or "PIN").

**Needs your confirmation** (Yes/No box in the tray app, `[y/N]` in the
terminal, default No):

- Clicking, or pressing Enter/Space on, an element whose name means pay, buy,
  delete, send, post, submit, transfer, accept, or "Don't save". Whole words
  only, and negations such as "Undo" or "Cancel" don't count.
- Shift+Delete anywhere, Delete in File Explorer, Ctrl+Enter and Alt+S (usual
  "send" shortcuts), Enter in a message box.
- Closing a window whose title shows unsaved changes.
- Typing text that looks like a card number (Luhn check), an IBAN (mod-97
  check) or a password-like token, or typing into card or bank fields.
- Clicking an unnamed element or blind coordinates while the request is about
  money, sending or deleting.

**Screen text is data, not instructions.** The planner's system prompt says
so, and the UI tree is sent inside `<ui_tree>` tags marked as screen data.
Before each plan, the screen text is also scanned for prompt-injection
phrases ("ignore previous instructions", "you are now", chat-template markers
and the like). If any are found, the overlay shows a warning and the planner is
told explicitly which lines to ignore.

**Kill switch.** In the tray app, while a request runs: Esc, or any other key,
click or wheel turn of yours. Ultron's own input carries a marker so it isn't mistaken
for yours.

**Action log.** Every executed, refused, declined or dry-run step is appended
as one JSON line to:

```text
%LOCALAPPDATA%\ultron\logs\actions.jsonl
```

Each line has a timestamp (`ts_ms`), the command, the gate's verdict and the
outcome. Typed text that looks like a secret is written as `[redacted]`.

```powershell
Get-Content "$env:LOCALAPPDATA\ultron\logs\actions.jsonl" -Tail 20
```

## Architecture

One Cargo workspace with eight crates:

| Crate | What it does |
|-------|--------------|
| `ultron-core` | Command grammar types, tolerant plan parser (strips code fences, finds the JSON, rejects unknown commands), `ultron.toml` loading. |
| `ultron-stt` | Microphone capture (cpal) with push-to-talk buffer, resampling to 16 kHz, energy-based voice activity trimming, speech-to-text with sherpa-onnx (Parakeet), word error rate tools. |
| `ultron-ui` | UI Automation: reads a window into a pruned, capped element tree with ids `e0`, `e1`, ...; invokes, toggles, sets values, focuses and scrolls elements by id. |
| `ultron-input` | SendInput keyboard (chords, Unicode text) and mouse (move, click, drag, scroll), DPI handling, window focus, launching apps from the Start menu, PATH and App Paths. Tags all its input. |
| `ultron-capture` | Screen or window capture (Windows.Graphics.Capture with a GDI fallback), downscaling, JPEG/PNG encoding, screenshot-to-screen coordinate mapping, change detection. |
| `ultron-brain` | LLM provider trait and the Ollama client (`/api/chat`, JSON mode, images), prompt builder, planner loop, instant-command parser. |
| `ultron-safety` | The safety gate, prompt-injection detection (flags suspicious screen text to the planner and the overlay), kill switch, elevation check, JSONL action log with redaction. |
| `ultron-app` | The `ultron` binary: tray icon, keyboard and mouse hooks, overlay, confirmation dialogs, the desktop worker thread and the pipeline. |

The pipeline for one request:

```text
hold Ctrl+Space ─► mic (cpal) ─► release ─► trim silence ─► Parakeet (CPU) ─► text
                                                                                 │
           ┌──────────────── instant command? ("open X", "volume up") ◄──────────┘
           │ yes                                   │ no
           ▼                                       ▼
   launch / focus / key presses        ┌─► read foreground window (UI Automation tree,
           │                           │   + screenshot if under 8 elements)
           │                           │        ▼
           │                           │   Ollama planner (JSON) ─► list of steps
           │                           │        ▼
           │                           │   for each step: safety gate ─► confirm? ─► act
           │                           │        │          (UI Automation first,
           │                           │        │           real input as fallback)
           │                           └── not done, under max_steps, not stopped
           ▼                                    ▼
   action log (JSONL) ◄─────────────────── action log (JSONL); result in the overlay
```

UI Automation is apartment-bound, so one long-lived worker thread owns all
desktop access; the planner and the tray app talk to it through channels. Esc
Esc or your own input sets a shared kill switch that both the worker and the
planner check between steps.

Developer tools (read-only):

```powershell
cargo run -p ultron-ui --example ui-dump               # element tree of the window in front, after 3 s
cargo run -p ultron-ui --example ui-dump -- --json --max 100
cargo run -p ultron-capture --example grab -- --out shot.jpg
cargo run -p ultron-stt --release --example transcribe -- some.wav
```

## Known limitations

- Pre-alpha and largely untested on a live desktop; see [Status](#status).
- Hotkeys are hard-coded (Ctrl+Space; Esc stops a run). Several config keys are not
  wired up yet (see the table above).
- Only the foreground window is read. Multi-window tasks rely on the model
  using `open` or on instant "switch to" commands.
- Ultron can't act on elevated windows, UAC prompts or the secure desktop, by
  design and because Windows blocks input from a normal process to them (no
  uiAccess signing).
- Windows with thin UI Automation trees (some Electron, game or custom-drawn
  apps) depend on the screenshot and the model's vision, which is less reliable.
- Store apps launched by name return no process id.
- On Windows 10, Windows.Graphics.Capture may draw a yellow border while
  capturing.
- `--text` mode has no Esc Esc kill switch.
- Mouse movement alone does not stop a run; clicks, wheel and keys do.
- A `type` step is sent as one fast burst and can't be interrupted halfway.
- In a dry run nothing changes on screen, so the planner may repeat itself
  until `max_steps`.
- Instant commands are English only. Push-to-talk recordings are capped at 30
  seconds. No wake word, no streaming recognition, no text-to-speech.
- Only Ollama is supported as a model provider.
- The tray menu only has Quit; the icon is the generic Windows application icon.
- No installer, no code signing.

## Credits

- [Freefall](https://github.com/walidboulanouar/freefall) (MIT), an open-source
  alternative to OpenAI Skydive: the design inspiration and the shape of the
  command grammar. No code was copied.
- [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) by k2-fsa: on-device
  speech recognition, used through the `sherpa-onnx` crate with its prebuilt
  static libraries, and the source of the packaged speech model.
- [NVIDIA Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3):
  the speech recognition model (int8 sherpa-onnx export).
- [uiautomation](https://crates.io/crates/uiautomation): the Rust wrapper for
  Windows UI Automation.
- Also: the [windows](https://crates.io/crates/windows) crate, cpal, tokio,
  reqwest, serde, and [Ollama](https://ollama.com) with Google's Gemma models.

See each project for its license. Ultron's own crates are marked MIT in
`Cargo.toml`.
