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

- Ollama is not installed yet (or not on PATH). Live LLM tests stay ignored until it is.
- CMake is not installed. Prefer crates with prebuilt binaries; if one truly needs CMake, log it here.

## Log

## 2026-12-15 M0 Workspace: done
- Cargo workspace with 8 crates (core, stt, ui, input, capture, brain, safety, app); `ultron` binary links all of them.
- Check: `cargo build --workspace` ok; `cargo test --workspace` 7 passed, 0 failed; `cargo clippy --workspace -- -D warnings` clean.
- `.gitignore` covers target/, models/, *.onnx.
- Next: M1 Core (command grammar, tolerant parser, config).

