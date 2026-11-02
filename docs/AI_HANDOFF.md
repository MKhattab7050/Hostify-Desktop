# Hostify AI: handoff (2026-11-02)

Branch `feature/windows-audit-fixes`. All Milestone 2 work below is committed on this branch; nothing has been pushed.
Read with: `docs/AI_COORDINATION.md` (contract + log), `docs/AI_ARCHITECTURE.md` (module map + feature matrix), `docs/AI_API.md` (IPC as implemented).

## Checks

```
npm.cmd run lint
npm.cmd run build
npm.cmd run test:unit
npm.cmd run preview -- --port 4179 --strictPort     # keep running for the UI tests
$env:HOSTIFY_UI_URL='http://localhost:4179'; npm.cmd run test:ui
cargo test -p hostify-ai --offline
cargo test -p hostify-engine --offline -j 1 --test ai_pipe
cargo test -p hostify-engine --offline -j 1 -- --skip environment_secrets_are_not_in_pipe_errors_or_activity   # DPAPI test fails in sandbox (OS error 2)
cargo test -p hostify-desktop --offline --lib
cargo clippy -p hostify-ai --offline -- -D warnings
```

`test:ui` needs a running preview server. Without one, every check fails with `ERR_CONNECTION_REFUSED`, which says nothing about the code. `pnpm` may be missing from PATH in agent shells; `npm.cmd run` works.

## Done

* **M1 local model + chat:** automated tests only. Crate `hostify-ai` (own `ai/ai.db`), Ollama adapter (loopback only), hardware probe, catalog, pull, delete, load/unload, benchmark, streaming chat + stop, per-user conversations, limits, interrupted recovery, log redaction.
* **M2 assistants, engine:** storage, immutable versions, draft/publish/restore, assistant chat with real streaming, marker stripping, fallback and handoff messages, test runs, evaluation runs and stop. Details in `docs/AI_API.md`.
* **M2 assistants, frontend:** Assistants page works against the engine shapes: multi-turn test, evaluation progress and stop, chat assistant selection. JSX in `src/ai/pages` and `src/ai/components` is formatted by hand; no formatter is available offline.

## Fixed in this pass, worth knowing

Engine tests did not catch these because they bypass the Tauri shell or used mock data:

* `src-tauri/src/engine.rs` did not forward `ai_chat` or `ai_op`, so the desktop UI never received chat text or download progress. Now in `is_forwarded_event`, with a unit test.
* Regenerate failed on empty content and would have duplicated messages.
* Assistants never streamed, ignored fallback, handoff and context settings, and showed empty text for a marker-only reply.
* Lowering a global limit broke published assistants instead of clamping them.
* Evaluation "Add case" could not save, and "Must include" could not accept a comma.
* The customer support template was English despite its Egyptian Arabic setting.
* `tests/ui/ai.test.mjs` held garbled text where Arabic belonged, so the Arabic chat check was not testing Arabic.

## Not verified

**The desktop UI has not been driven end to end.** The Tauri path from UI to engine and back is untested, so treat the event forwarding fix as untested in the app itself. A second desktop instance is not isolated: `pipe_name()` in `src-tauri/src/windows.rs` depends only on the Windows user, so it connects to whichever engine is running and uses that engine's data. Test the UI only after the user closes their app or installs the new build.

**Verified with a real model, through the engine only** (Ollama 0.40.13, `qwen2.5:0.5b`, 2026-11-02): runtime status, benchmark (207 tokens/s reported), streaming chat in English and Arabic, usage counts, regenerate, stop with partial text kept, assistant publish, chat, test run without saving, and evaluation. Rerun with `cargo test -p hostify-engine --offline --test ai_live -- --ignored --nocapture --test-threads=1`.

**Not verified with a real model:** a handoff or fallback marker. The model never emitted one, so that path is covered by the fake Ollama only.

**Model quality finding:** `qwen2.5:0.5b` does not follow the customer support instructions. For "I want a refund" it answered with an invented price and delivery date, and reported kind `answer`. The evaluation correctly failed that case. Do not present this model as suitable for customer support. Evaluate a larger catalog model before relying on assistants.

Ollama is installed at `D:\Ollama` with models in `D:\Ollama\models` (user environment variable `OLLAMA_MODELS`). Drive C: is nearly full, so keep large downloads and build output on D:. The installer was built with `CARGO_TARGET_DIR=D:\Hostify-Build\rc-target`, because the user's running app locks `target\release\hostify-engine.exe`.

## Next steps, in order

1. Real-model and desktop verification, as above.
2. M3 knowledge, M4 API gateway + keys, M5 remote chat, M6 hardening: not started. See the matrix in `AI_ARCHITECTURE.md`.

Known leftovers, none blocking: dense lines remain in `src/ai/mock.ts`, `mockAssistants.ts` and `api.ts`, and `tests/ui/ai.test.mjs` is partly dense. The chat history budget still estimates one token per character, which is conservative.

## Working notes

* Claude and Codex share implementation about evenly, at the user's request. Codex runs through the `codex:codex-rescue` plugin. Keep each task to one narrow goal with explicit tests; about 3 to 5 minutes of work has been reliable. Its report can arrive while its job is still running, so wait for the final result.
* **Codex's shell has damaged non-ASCII text.** It wrote Arabic as literal `?` and its test then asserted the damaged text. Handle Arabic copy directly, and scan for damage after its edits.
* Nothing has been pushed. No DNS, tunnel or public exposure was changed.
