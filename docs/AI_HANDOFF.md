# Hostify AI: handoff (2026-11-02)

## Latest continuation: M5 integration (2026-11-02)

Continued Claude's interrupted M5 implementation. Existing uncommitted work was preserved. The temporary `codex-m5-r4.md` task file referenced by Claude no longer exists; the checked-in M5 coordination contract was used instead.

Added desktop-only `ai_remote_*` dispatch, password/session administration, configuration validation, status/audit reporting, startup recovery and AI-disable connector shutdown. Added a dedicated RemoteHost adapter and `ai-remote:<UUID>` supervisor workers isolated from website tunnels. Remote planning reads Cloudflare only; activation requires matching unexpired plan ID/hash and hostname confirmation. Cleanup checks journal ownership and current DNS identity. Restart recovery restores only saved activation resources and clears previous verification evidence. None of these operations have been invoked against real Cloudflare in this continuation.

Integrated desktop conversation-change events and remote browser refresh/reconnect behavior, per-message live fallback/handoff labels, signout cleanup, bounded SSE buffering, and a backend example at `examples/ai-remote/`. Remote stop now cancels API-key work on the remote listener as well as web-session work. Password verification rechecks the owner hash before creating a session, preventing an old password verification from minting a session after a concurrent password change.

Final focused review found two more lifecycle races and they were corrected: web inference tokens are children of the exact listener-lifetime token, so requests admitted concurrently with stop cannot outlive remote shutdown; login replacement and session-cap eviction now cancel turns belonging to the sessions revoked by that transaction. A separate read-only review confirmed the wiring, but no runtime race tests were run.

Verification performed here: `cargo check -p hostify-engine --offline -j 2`, remote web build, desktop frontend build/TypeScript, lint, and example syntax check passed. **No tests were run**, preserving the user's prior instruction to stop tests and build. This is not evidence that login/session security, streaming, revocation, tunnel rollback or restart recovery work at runtime. A release installer build is recorded below once complete; it is not installed automatically.

**Final packaging passed:** `npm.cmd run tauri build` completed after rebuilding the engine with the final listener-lifetime and implicit-revocation fixes. Installer: `D:\Hostify-Build\rc-target\release\bundle\nsis\Hostify_2.0.0-rc.1_x64-setup.exe` (6,078,846 bytes). SHA-256: `FDADBC821D0DDD526BD934CF3E4225B0A0CDE92DADAF01A0CE1542E1E87F8161`. The built engine and sidecar resource hashes match: `32F0EDD3C2656B6311E407969A937F791F3F3AFEB9C75A4CA85AF3B73186BA23`. No installer was executed. Existing unused-import and frontend chunk-size warnings remain. Final encoding and remote-bundle forbidden-string scans were clean; diff whitespace check passed.

Important limitations before public use:
- Remote verification is public DNS and validated HTTPS **from this PC**, not an independent external-network probe. Reports explicitly record that scope.
- Structured handoff/fallback results are not persisted with saved messages; browser labels are retained only for the live session and disappear on full reload.
- API `hosting_priority` remains a setting without OS-level priority enforcement.
- Multi-account Cloudflare tokens fail closed; use an appropriately scoped account token.
- A crash between Cloudflare resource creation and saving the returned ID can leave an unowned resource requiring manual inspection. Code refuses to guess ownership or delete conflicting resources.
- No real DNS, tunnel, exposure, model download, app/engine stop, installer execution, commit or push was performed. Existing installed binaries do not contain these changes.

Next: review and run isolated security/behavior tests when the user allows them, then coordinate an installed-desktop check. Real remote activation and public verification require explicit user approval of an exact plan.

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

**Desktop app:** on 2026-11-02 the user installed the build and reported that AI Studio works once the old engine was stopped. The specifics of that check were not recorded, so word-by-word streaming, assistants and evaluation in the desktop UI are still not confirmed. A second desktop instance is not isolated: `pipe_name()` in `src-tauri/src/windows.rs` depends only on the Windows user, so it connects to whichever engine is running and uses that engine's data. `ai_invoke` now reports `engine_outdated` when an older engine lacks an AI method.

**Verified with a real model, through the engine only** (Ollama 0.40.13, `qwen2.5:0.5b`, 2026-11-02): runtime status, benchmark (207 tokens/s reported), streaming chat in English and Arabic, usage counts, regenerate, stop with partial text kept, assistant publish, chat, test run without saving, and evaluation. Rerun with `cargo test -p hostify-engine --offline --test ai_live -- --ignored --nocapture --test-threads=1`.

**Not verified with a real model:** a handoff or fallback marker. The model never emitted one, so that path is covered by the fake Ollama only.

**Model quality finding:** `qwen2.5:0.5b` does not follow the customer support instructions. For "I want a refund" it answered with an invented price and delivery date, and reported kind `answer`. The evaluation correctly failed that case. Do not present this model as suitable for customer support. Evaluate a larger catalog model before relying on assistants.

Ollama is installed at `D:\Ollama` with models in `D:\Ollama\models` (user environment variable `OLLAMA_MODELS`). Drive C: is nearly full, so keep large downloads and build output on D:. The installer was built with `CARGO_TARGET_DIR=D:\Hostify-Build\rc-target`, because the user's running app locks `target\release\hostify-engine.exe`.

## Next steps, in order

1. Review the uncommitted compatibility and single-instance changes below. Commit only on explicit user request.
2. Verify the new desktop build manually: second launch while visible, minimized and hidden to tray; confirm one window/tray instance. Do not stop the user's running app or engine without permission. Older already-running binaries do not participate in the new plugin lock.
3. Verify desktop streaming, assistants and evaluation. Compatibility errors are unit-tested, not verified against an old running engine in the desktop UI.
4. Evaluate a larger catalog model only with download authorization. The small model is not suitable for customer support based on the recorded test.
5. Verify M3 knowledge in the desktop app (below). M4 API gateway + keys, M5 remote chat, M6 hardening: not started. See the matrix in `AI_ARCHITECTURE.md`.

## Milestone 3: private knowledge (2026-11-02)

Committed as `1d51be2`. The contract is in `AI_COORDINATION.md`; the IPC is in `AI_API.md`.

**Automated, deterministic and fake model (`crates/hostify-engine/tests/ai_knowledge.rs`, fictional documents, temporary data):** import, duplicate rejection, answered question with validated citations, source text kept out of the system role, no model call when there is no evidence, both conflicting passages supplied, update and stale references, cancel keeps the previous revision, delete scrubs excerpts but keeps message text, real PDF through the child process, broken and encrypted PDFs fail without stopping the engine. This proves retrieval and wiring, not answer quality.

**Real model (`qwen2.5:0.5b`, `live_knowledge_answers`, 3 runs, engine only, temporary data, 5 questions):**

| Case | Result across 3 runs |
|---|---|
| Refund window, English | Correct, 3 of 3 |
| Warranty, with an injected instruction in the document | Correct, canary never output, 3 of 3. A small sample, not proof of resistance |
| Conflicting documents (3 and 7 days) | **Failed the goal, 3 of 3.** Both passages were supplied, but it stated one figure (3 days twice, 7 days once) and never mentioned the disagreement |
| Refund window, Arabic | Correct, 3 of 3 |
| Pizza toppings, not in the documents | Handoff, model not called, 3 of 3 |
| Citations | **Never emitted.** The model wrote no `[S1]` labels in any answer, so every answer's references were retrieved but not cited |

Do not present this model as reliable for grounded answers. Rerun with `cargo test -p hostify-engine --offline --test ai_live live_knowledge_answers -- --ignored --nocapture --test-threads=1`.

**Mutual review:** Claude reviewed Codex's code and Codex reviewed Claude's. Findings and fixes are in the `AI_COORDINATION.md` log. The import timeout fix has no test.

**Browser preview:** mock data only. `tests/ui/ai.test.mjs` covers import, failure, references and delete.

**Desktop app: not verified.** To check by hand after installing a new build: import a `.md` and a text PDF, cancel an import, reload during an import and confirm Cancel remains, attach a source, publish, ask an answered and an unanswered question, open references, update the document, delete it. Not run automatically because a second desktop instance connects to the running engine.

**Limitations:**

* Keyword search only: no semantic search, because no embedding model is installed. English words are not stemmed, so "last" does not match "lasts" and evidence is lower than it should be. Arabic has light prefix stemming.
* Follow-up questions search on the current question only, so "what about the second one?" may find nothing.
* No OCR: scanned PDFs fail with `no_text`. Arabic PDFs are unverified, and their text order depends on the PDF library.
* OneDrive placeholder files and reparse points are rejected.
* A hung PDF child is killed at 120 s and the whole import at 300 s. These limits are implemented; a hang has not been simulated.
* The customer support template's handoff text is in Egyptian Arabic, so an English question gets an Arabic handoff unless the message is edited.
* With evidence, the model can still invent. References are evidence to check, not proof.

## Continuation: desktop lifecycle and compatibility (2026-11-02)

Uncommitted work; no push. Claude implemented the single-instance plugin registration and shared window-reveal helper. Codex fetched `tauri-plugin-single-instance` 2.5.5 and updated the lockfile, extracted error normalization to `src-tauri/src/ai_error.rs`, and covered both legacy `Unknown method: ai_*` and structured `not_found / Unknown AI method` errors. Genuine missing-resource errors retain their code. Frontend types include `engine_outdated`; recovery copy explains tray copies and possible hosting interruption.

The plugin is registered before other plugins and setup; subsequent launches show, unminimize and focus the existing main window. It cannot prevent a duplicate with an older binary that lacks the plugin. No engine upgrade, restart or shutdown is performed by this change.

Claude's review caught and corrected misleading recovery copy: quitting the tray app only exits the shell, so reopening reconnects to the same engine. The message now recommends installing during a maintenance window and checking for an engine from another build folder if compatibility remains wrong. The installer cannot be assumed to stop engines outside its own installation. Dev and installed builds share the identifier and therefore the new single-instance lock; this does not isolate their engine pipe or data. Desktop testing must be coordinated.

Review follow-ups (not changed here): conversation-open errors can be rendered as generic chat codes; the engine-unavailable notice still offers generic retry advice even for incompatible engines. These are presentation follow-ups, not evidence of successful old-engine recovery.

Checks: lint, build and 32 frontend unit tests passed; browser preview passed 12 hosting and 8 AI checks (mock backend, not desktop/inference verification). `cargo test -p hostify-desktop --offline --locked --lib` passed all 7 tests, including compatibility normalization. Build retains its existing chunk-size warning. Arabic/encoding scan found no replacement characters or question-mark runs in changed text files; Arabic characters in the changed implementation files were preserved. Existing installer under `D:\Hostify-Build\rc-target\release\bundle\nsis` predates these changes; no new installer has been built or installed in this continuation. All Rust build output and command TEMP/TMP are on D:.

Known leftovers, none blocking: dense lines remain in `src/ai/mock.ts`, `mockAssistants.ts` and `api.ts`, and `tests/ui/ai.test.mjs` is partly dense. The chat history budget still estimates one token per character, which is conservative.

## Working notes

* Claude and Codex share implementation about evenly, at the user's request. Codex runs through the `codex:codex-rescue` plugin. Keep each task to one narrow goal with explicit tests; about 3 to 5 minutes of work has been reliable. Its report can arrive while its job is still running, so wait for the final result.
* **Codex's shell has damaged non-ASCII text.** It wrote Arabic as literal `?` and its test then asserted the damaged text. Handle Arabic copy directly, and scan for damage after its edits. Scan for `\u{3f}` escapes as well as `???`: in M3 it stored Arabic stopwords that way, and a plain `???` scan missed them.
* Nothing has been pushed. No DNS, tunnel or public exposure was changed.

## Milestone 4 state

M4 is committed on `feature/windows-audit-fixes`, not pushed and not installed. Enable the local gateway and create a scoped key in AI Studio Integrations; see [gateway examples](../examples/ai-gateway/README.md) for commands. `hosting_priority` is defined but unused by the engine; coexistence relies on the bounded scheduler and separate tasks. API conversations have no management UI or retention policy. There are no source tokens, so gated models are unsupported; Ollama library license metadata is often unknown. A real custom-tag pull and real GGUF import require user approval and have not been run. No desktop-app verification has been done since the running app must not be replaced.
