# Hostify AI (AI Studio): coordination and contracts

Status: Milestone 0/1 started 2026-11-01. Branch: `feature/windows-audit-fixes` (redesign work is still uncommitted underneath).

## Collaboration, stated honestly

Claude drives the session and delegates to Codex through the Codex CLI plugin
(`codex:codex-rescue`). Codex does not talk to Claude directly: Claude writes the
task, Codex edits the shared working tree inside its ownership, Claude reviews
the diff and screenshots. As of 2026-11-02, at the user's request, Claude and
Codex share implementation about evenly, following the UX direction below;
Claude also owns direction, review and copy fixes. Every handoff is logged at the end.

## Environment facts (checked 2026-11-01)

* Ollama is NOT installed on this PC (`where ollama` empty, `127.0.0.1:11434` closed).
  No model may be downloaded and Ollama may not be installed without the user's
  explicit authorization. Until then, real inference is UNVERIFIED; automated
  tests use a fake Ollama HTTP server, named as a test double in every test.
* No AGENTS.md exists.

## Boundaries

* New crate `crates/hostify-ai` (no Tauri, no hosting types). Engine wires it in;
  hosting code never depends on it. AI failure/panic/stop must not touch the
  site supervisor, Caddy, tunnels of websites, or MySQL.
* Storage: `<hostify data dir>/ai/` only: `ai.db` (own SQLite, own migrations),
  `knowledge/` (later), `exports/`. Never written into hosting `hostify.db`.
  Secrets (gateway session signing key, later provider creds) go through the
  existing `hostify-core` secrets/vault. API keys stored as non-recoverable
  verifiers (e.g. SHA-256 of a 256-bit random key with prefix id), never plaintext.
* `ai.enabled = false` (setting) stops all AI background work and listeners;
  hosting is unaffected. Default: enabled UI, no runtime actions until the user acts.
* Runtime ownership: `external` (an Ollama already running/installed by the user:
  Hostify never stops, restarts, upgrades or reconfigures it) | `managed`
  (only after the user explicitly asks Hostify to install it; not in M1) | `none`.
  M1 = detect + connect to `http://127.0.0.1:11434` (configurable loopback URL
  only; reject non-loopback hosts) + link to the official Ollama download page.
* Ollama stays on loopback. Remote clients (M5) only ever reach the Hostify AI
  gateway, a separate listener with its own routes, never website routes, never
  the engine pipe, never Ollama management endpoints.
* Users: every conversation/knowledge row has `userId`. M1 has one local user
  `owner`. Queries always filter by userId; no global listing helpers.
* Model reasoning (`thinking` fields / `<think>` blocks) is never persisted as
  message content.

## Engine IPC contract (local admin, pipe)

Transport (changed by Claude 2026-11-01): the shell exposes ONE Tauri command
`ai_invoke(method: String, params: Value)` that rejects any method not starting
with `ai_` and forwards it to the engine; the engine routes every `ai_*` method
to `crates/hostify-engine/src/ai.rs` (`AiService::dispatch`). Frontend `src/ai/api.ts`
calls `invoke("ai_invoke", { method, params })`.

camelCase JSON. Errors: `{ code, message }` with `code` in
`runtime_offline | model_missing | insufficient_memory | queue_full |
context_overflow | input_too_large | timeout | cancelled | interrupted |
invalid_input | not_found | disabled | internal`.

| Method | Params | Result |
|---|---|---|
| `ai_status` | – | `{ enabled, runtime: { kind: "ollama", ownership: "external"\|"managed"\|"none", reachable, version?, baseUrl, error? }, queue: { running, waiting, maxConcurrent, queueMax }, checkedAt }` |
| `ai_hardware` | – | `{ os, arch, cpuName?, cpuCores?, ramTotalBytes, ramAvailableBytes, gpus: [{ name, vramBytes: number\|null, source }], diskFreeBytes, diskPath, checkedAt, notes: string[] }` (unknown = null, never guessed) |
| `ai_catalog` | – | `[{ id /* exact Ollama library tag */, name, purpose, paramsB?, quantization?, downloadBytes?, contextMax?, languages?, license: { name, url, commercialNote }, estRamBytes?, compatibility: { verdict: "fits"\|"tight"\|"unlikely"\|"unknown", reasons: string[] }, installed }]` from a JSON file shipped with the app (`crates/hostify-ai/catalog.json`), every entry with a `sourceUrl`; values that aren't documented upstream are omitted, not invented |
| `ai_models` | – | `{ installed: [{ name, sizeBytes, modifiedAt, family?, paramsB?, quantization?, contextMax? }], loaded: [{ name, sizeBytes, vramBytes?, expiresAt? }], defaultModel? }` |
| `ai_model_pull` | `{ name }` (must be in catalog or a valid tag the user typed and confirmed) | `{ opId }` then events |
| `ai_model_delete` | `{ name, confirmName }` | `{ deleted: true }` |
| `ai_model_load` / `ai_model_unload` | `{ name }` | `{ ok: true }` |
| `ai_op_cancel` | `{ opId }` | `{ cancelled: bool }` |
| `ai_benchmark` | `{ model }` (explicit user action only) | `{ opId }`, result event carries measured tokens/s from runtime-reported counts |
| `ai_settings_get` / `ai_settings_set` | `AiSettings` | `AiSettings` |
| `ai_conversations` | `{ query? }` | `[{ id, title, model?, assistantId?, updatedAt, messageCount }]` |
| `ai_conversation` | `{ id }` | `{ id, title, model?, assistantId?, messages: [{ id, role, content, createdAt, status: "complete"\|"stopped"\|"failed"\|"interrupted", usage? }] }` |
| `ai_conversation_create` / `_rename` / `_delete` / `_export` | `{ title?, model? }` / `{ id, title }` / `{ id }` / `{ id, format: "md"\|"json" }` | conversation / ok / ok / `{ content, filename }` |
| `ai_chat_send` | `{ conversationId, content, model?, regenerateMessageId? }` | `{ opId, userMessageId, assistantMessageId }` then events |
| `ai_chat_stop` | `{ opId }` | `{ stopped: bool }` |

`AiSettings = { enabled, baseUrl, defaultModel?, maxConcurrent (1), queueMax (4),
maxInputChars (32000), maxOutputTokens (2048), numCtx (4096), requestTimeoutSec (300),
keepAlive ("5m"), hostingPriority: true, contentLogging: false,
conversationRetentionDays: null, logRetentionDays (14) }`

Pushed events (existing engine event channel):
* `ai_op` `{ opId, kind: "pull"|"benchmark"|"load", model, state: "queued"|"running"|"done"|"failed"|"cancelled", completedBytes?, totalBytes?, status?, error? }`
  progress is the runtime's real numbers only.
* `ai_chat` `{ opId, conversationId, messageId, delta?, done?, status?, error?, usage? }`
  `usage` only when Ollama reports `prompt_eval_count`/`eval_count`.

Long-running work never blocks the pipe (spawn; per-method shell timeout short
because results come back as events). Host shutdown/crash mid-stream: partial
text is kept and the message marked `interrupted` on next start.

## Frontend structure

* `src/ai/**` (new): `types.ts` (mirrors this contract), `api.ts`, `store.ts`
  (separate zustand store), `mock.ts` (preview-mode data, clearly labelled
  "Preview with sample data"), pages `Overview, Chat, Models, Assistants,
  Knowledge, Api, Remote, Activity, Settings`.
* Workspace switch at the top of the existing sidebar: `Hosting | AI Studio`
  (radiogroup, keyboard). Store keeps `workspace`. Hosting pages untouched.
* Look: same ink rail, same primitives from `src/components/ui.tsx`; AI Studio
  gets its own accent token (`--ai`, a teal family distinct from the hosting
  indigo, with dark-mode values) used for the active nav item, primary buttons
  and the chat composer focus. No gradients, no sparkle icons, no "magic" copy.
* Copy rules: plain, honest. Say "Not measured" / "Unknown" instead of guesses;
  every download shows its size before confirmation; instructions/knowledge
  "do not retrain the model".
* Chat: user and assistant text use `dir="auto"`; markdown rendered safely (no
  raw HTML, links `rel="noopener noreferrer"`, code blocks with copy).
  Later milestones (assistants, knowledge, API, remote) show an honest
  "Not built yet" state until their milestone lands, never fake controls.

## Ownership

| Area | Owner (job) |
|---|---|
| `crates/hostify-ai/**`, AI wiring in `crates/hostify-engine/**`, `src-tauri/src/lib.rs` forwarding, `docs/AI_ARCHITECTURE.md`, `docs/AI_API.md`, Rust tests | Codex job A |
| `src/ai/**`, `src/App.tsx`, `src/components/Sidebar.tsx`, `src/index.css` (AI tokens), `tests/ui/ai.test.mjs`, `tests/unit/ai*.test.ts` | Codex job B |
| This file (append-only log), review, UX/copy corrections | Claude |

If job A must change the contract, it edits the table above and notes it in the Log.

## Log

* 2026-11-01 Claude: inspected repo, wrote this contract, launched Codex job A (M0+M1 engine) and job B (M1 AI Studio frontend).

* 2026-11-01 Codex job A: partial M0/M1 foundation only: added architecture/API status documents and an isolated `hostify-ai` database, settings defaults, loopback URL validation and restart recovery. No runtime adapter, scheduler, catalog, hardware probe, IPC/events or UI integration is implemented. Offline unit tests cover database recovery and URL validation; real-model behavior is unverified because Ollama is not installed. Remaining required test-double and engine integration coverage is outstanding.
* Verification detail: `cargo test -p hostify-ai --offline`: 3 passed; `cargo clippy -p hostify-ai --offline`: passed. `cargo test -p hostify-engine --offline -j 1`: failed in `environment_secrets_are_not_in_pipe_errors_or_activity` because Windows DPAPI returned OS error 2; rerun with `-- --skip environment_secrets_are_not_in_pipe_errors_or_activity` passed (64 tests, 22 live tests ignored, 1 filtered). These engine tests do not cover AI.

* 2026-11-01 Codex job B: added the AI Studio workspace, isolated frontend data/mock layer, M1 screens and preview tests. Browser preview is sample data; real AI IPC and inference remain unverified because job A reports the engine integration incomplete and Ollama is not installed. `pnpm` was unavailable in PATH and Corepack network access failed; equivalent npm.cmd scripts passed lint, build and 24 unit tests. UI checks use the rebuilt preview on port 4174. The hosting theme test selector was scoped to its radiogroup after adding the workspace switch.

* 2026-11-01 Codex: partial crate-only implementation: added an Ollama adapter, Windows RAM/disk probe, five upstream-licensed Qwen catalog entries and estimator, user-scoped conversation/operation APIs, preliminary scheduler/chat streaming and log redaction. Added local fake_ollama tests for missing model, pull progress, unavailable endpoint and reasoning filtering. Offline verification: 13 tests passed (9 unit, 4 integration), 0 doc tests; clippy -D warnings passed. Remaining: reliable GPU enumeration; complete chat history/context and operation lifecycle integration; streaming cancellation/stop/retry and timeout test coverage; robust redaction coverage; full contract verification and engine wiring. Closed loopback port timed out here, so runtime_offline-on-refusal is not verified. No real runtime or model was used.

* 2026-11-01 Codex AI-A3: partial crate changes only: added conservative recent-history context trimming, deterministic stream cancellation checks, a short connection timeout, and tests for context selection, pull cancel/retry, chat stop/partial persistence, timeout and additional credential redaction. `cargo test -p hostify-ai --offline`: 17 passed, 1 failed (closed loopback port timed out instead of refusing); clippy with `-D warnings` passed. `cargo test -p hostify-engine --offline -j 1` failed the known DPAPI test with OS error 2; the permitted filtered rerun passed 64 tests, 22 ignored, 1 filtered. `cargo check -p hostify-desktop --offline` passed. GPU enumeration, operation lifecycle, full engine/shell IPC and event wiring, and AI pipe integration tests remain unimplemented. No real runtime or model used.

* 2026-11-01 Codex job AI-B2: revised AI Studio chat layout, responsive workspace switch, catalog preview and overview steps; refreshed all 16 ai-shots screenshots. Verification: npm.cmd run lint passed; npm.cmd run build passed (Vite chunk-size warning); npm.cmd run test:unit passed 24 tests; npm.cmd run test:ui passed 12 hosting and 5 AI checks. Browser preview uses mock data; real inference remains unverified.
* 2026-11-01 Codex AI-A4: partial work only: fixed loopback connect-timeout classification and added a slow-response test. Engine service, IPC, events, shell forwarding, operation lifecycle and requested pipe integration tests remain unimplemented. Offline verification: hostify-ai 19 passed; combined clippy failed on 26 existing hostify-core diagnostics before engine checking; engine tests 64 passed, 1 failed with DPAPI OS error 2, 22 ignored, then 64 passed, 22 ignored, 1 filtered on the permitted rerun; desktop check passed. No Ollama or model used.

* 2026-11-01 Codex AI frontend refactor: partial; separated page modules, expanded contract and typed API, rewrote the store, mirrored the catalog, removed the repeated preview label, and corrected Generating… and a replaced punctuation character. The page JSX and mock still need conventional formatting and the requested individual component extraction; the markdown file remains .ts. npm.cmd run lint and build passed (Vite chunk-size warning); test:unit passed 24; test:ui passed 12 hosting and 5 AI checks on a standalone rerun. A concurrent screenshot/test run first failed one hosting focus test (11 passed, 1 failed); the standalone rerun passed. Regenerated all 16 ai-shots using preview data; real inference remains unverified.

* 2026-11-01 Codex AI-A5: added lazy AI engine dispatch for status, hardware, catalog, models, settings and owner conversations, plus the guarded Tauri ai_invoke bridge, 30-second AI timeout and pipe round-trip coverage. Offline verification: hostify-ai 19 passed; ai_pipe 1 passed; full engine 65 passed, 1 failed (known DPAPI OS error 2), 22 ignored; permitted filtered rerun 65 passed, 22 ignored, 1 filtered; desktop check passed. No Ollama or model used. Existing frontend still calls individual AI commands and requires separate migration to ai_invoke; chat and operation/event wiring remain outside AI-A5.

* 2026-11-01 Codex: partial work: wired model delete with exact confirmation, load and unload; added a pipe assertion for mismatched confirmation and corrected API/architecture status. Chat, pull, benchmark, operation cancellation and event orchestration remain unimplemented. Offline hostify-ai: 19 passed; ai_pipe: 1 passed; desktop check passed. Full engine run failed the known DPAPI test with OS error 2; no real runtime or model used.

* 2026-11-01 Codex AI-B4: partial frontend work: routed AI calls through `ai_invoke`, retained hosting-style event subscriptions, added coverage for all 20 typed wrappers, and split conversation summary and detail types. The requested component extraction and conventional formatting across `src/ai` remain incomplete. `markdown.ts` uses `createElement` and contains no JSX. Verification: `npm.cmd run lint` passed; `npm.cmd run build` passed with Vite's chunk-size warning; `npm.cmd run test:unit` passed 25 tests; standalone `npm.cmd run test:ui` passed 12 hosting and 5 AI checks. Regenerated 16 preview screenshots in the ai-shots scratchpad. Real inference remains unverified.
* Filtered engine rerun: 65 passed, 22 ignored, 1 filtered.

* 2026-11-01 Codex AI component refactor: extracted ConversationList, MessageView, Composer, ConversationMenu, ModelRow, DownloadConfirm, HardwarePanel and SetupSteps into src/ai/components and formatted TypeScript files with the TypeScript printer. Conventional JSX formatting across src/ai remains incomplete; no formatter was installed or available in the offline npm cache. Verification: npm.cmd run lint passed; npm.cmd run build passed with the Vite chunk-size warning; npm.cmd run test:unit passed 25 tests; standalone npm.cmd run test:ui failed with 11 hosting checks passed and 1 failed (keyboard dialog traps focus and restores it); its AI checks did not run because the script uses &&. No commit was made.

* 2026-11-01 Codex AI-A7: wired chat send/stop, bounded admission, cancellable streaming and ai_chat events; fake_ollama integration exercises streaming, partial stop, offline failure and ping through Engine dispatch (the existing round trip exercises the named pipe). Offline verification: ai_pipe 2 passed; hostify-ai 19 passed (11 unit, 8 integration, 0 doc tests); desktop check passed. No real Ollama or model used.

* 2026-11-01 Codex AI-B6: partial formatting only: expanded Later.tsx and DownloadConfirm.tsx; remaining src/ai files still need conventional formatting. npm.cmd run lint passed; npm.cmd run build passed with Vite's chunk-size warning; npm.cmd run test:unit passed 25 tests; standalone npm.cmd run test:ui failed (11 passed, 1 failed: keyboard dialog traps focus and restores it; AI checks did not run). No commit made.

* 2026-11-01 Codex AI-A8: wired catalog-validated model pulls, persisted operation states, progress events and cancellation; expanded fake_ollama coverage for chat admission, pull completion and cancellation. Offline verification: ai_pipe 3 passed; hostify-ai 19 passed (11 unit, 8 integration, 0 doc tests); desktop check passed. No real Ollama or model used.
* 2026-11-01 Claude validation after A8/B6: lint 0, build 0, unit 25/25, test:ui AI 5/5, hostify-ai 19/19, ai_pipe 3/3 (fake_ollama: round trip; chat stream+stop+offline+ping; pull progress+done+cancel), engine suite green with the known DPAPI test skipped. M1 gaps: ai_benchmark, GPU/VRAM detection, explicit "site keeps serving while AI fails" test, hand-formatting of src/ai JSX. Real inference unverified (Ollama not installed).

## Milestone 2 contract: assistants (Claude, 2026-11-01)

Instructions and knowledge never retrain the model; the UI says so. No fine-tuning.

```ts
interface AssistantConfig {            // one immutable version
  model: string;                       // must be installed when testing/publishing
  instructions: string;                // <= 8000 chars
  language: "auto" | "ar-EG" | "ar" | "en" | string;
  tone: "concise" | "friendly" | "formal";
  scope: string;                       // what it may answer about
  fallback: { message: string };       // used when the answer is unavailable
  handoff: { enabled: boolean; when: string[]; message: string }; // e.g. ["refund","angry customer","unknown answer"]
  params: { temperature: number /*0..1.5*/; topP: number /*0..1*/; maxOutputTokens: number /*<= settings.maxOutputTokens*/; numCtx: number };
  knowledgeSourceIds: string[];        // M3; empty until then
}
interface Assistant { id; userId; name; description; template?: "customer_support"|"internal_knowledge"|"coding"|"writing"|null;
  draft: AssistantConfig; draftUpdatedAt; publishedVersion: number | null; versions: { version: number; createdAt: string; note?: string }[]; }
```

IPC (via `ai_invoke`): `ai_assistants`, `ai_assistant {id}`, `ai_assistant_create {name, description?, template?}`,
`ai_assistant_update_draft {id, draft}` (validated, bounds enforced server side), `ai_assistant_publish {id, note?}` -> new immutable version,
`ai_assistant_version {id, version}`, `ai_assistant_restore {id, version}` (copies into draft), `ai_assistant_delete {id, confirmName}`,
`ai_assistant_test {id, target: "draft"|number, messages}` -> `{opId}` streamed as `ai_chat` events with an extra final
`result: { kind: "answer" | "fallback" | "handoff", reason?, handoff?: { reason, summary } }`.
`ai_chat_send` gains `assistantId?` (uses the published version; conversation stores `assistantId` + `assistantVersion`).

Handoff/fallback detection: the system prompt asks the model to emit a single line `[[HANDOFF: reason]]` or `[[FALLBACK]]`;
the server strips the marker from the visible text and sets `result`. Server never treats model text as authorization for actions.
Prompt assembly order: Hostify safety preamble (fixed) -> assistant instructions -> scope/tone/language -> (M3 retrieved context, fenced as untrusted data) -> conversation.

Evaluation set: `ai_eval_cases {assistantId}`, `ai_eval_case_upsert {assistantId, case: {id?, input, expect: { kind: "answer"|"fallback"|"handoff", mustInclude?: string[], mustNotInclude?: string[] }}}`, `ai_eval_case_delete`,
`ai_eval_run {assistantId, target}` -> `{opId}`; results `{caseId, passed, checks: [{name, passed, detail}], output}`. Checks are string/marker checks only; the UI says they are not proof of correctness.

Customer-support template defaults (editable): Egyptian Arabic, concise, "use only approved information, never invent prices, stock, delivery dates or promises, never claim to see order status (no live integration), hand off when unsure or for refunds/cancellations/complaints".

Contract changes (Claude, 2026-11-02; details in AI_API.md): evaluation runs report through a new `ai_eval` event, not `ai_op`. `ai_assistant_update_draft` also takes optional `name` and `description`. Assistants return `draftHasChanges`. `ai_assistant_version` returns `{version, config, createdAt, note}`. `blank` is a valid template. Clients cannot pass `userId`. Regenerating replaces the last reply instead of appending a new pair.
`n* 2026-11-01 Codex AI-A9: added transient chat benchmark with runtime-reported metrics, Windows registry display-adapter and VRAM detection, and named-pipe hosting coexistence coverage for fake_ollama HTTP 500 and connection drops. Offline verification: hostify-ai 20 passed (12 unit, 8 integration, 0 doc tests); ai_pipe 5 passed; desktop check passed. Existing hostify-core unused import warning remains. No real Ollama or model used; no commit.

* 2026-11-01 Codex AI-B7: added an Assistants preview/editor, typed IPC wrappers, template and evaluation mock data, assistant selection in Chat, and unit/browser coverage. Verification: npm.cmd run lint passed; npm.cmd run build passed with Vite's chunk-size warning; npm.cmd run test:unit passed 27 tests; standalone npm.cmd run test:ui passed 12 hosting and 6 AI checks. The first UI run failed the new assistant check due to an event listener error; it was fixed before the passing rerun. Captured 16 preview screenshots in the requested m2 scratchpad. Real assistant IPC/inference is unverified: engine implementation is outside this task; the contract does not define metadata update parameters or the evaluation event envelope, and the frontend preview currently assumes both. Conventional formatting remains incomplete in the new editor and existing Chat module. No commit made.

* 2026-11-01 Codex: partial M2 only: added standalone assistant config/template validation, prompt assembly and marker parsing with unit tests. Assistant tables, IPC, versioning, assistant-aware streaming and eval remain unimplemented. Offline verification: hostify-ai 24 passed (16 unit, 8 fake_ollama integration; 0 doc tests); ai_pipe 5 passed; desktop check passed. No Ollama or model used; no commit.

* 2026-11-01 Codex AI-A11: added user-scoped assistants, immutable published versions and evaluation case storage and IPC, with bounds and confirmation checks and installed-model verification at publish. Offline verification: hostify-ai 24 passed (16 unit, 8 fake_ollama integration; 0 doc tests); ai_pipe 6 passed; desktop check passed. Local fake Ollama used for publish coverage; no real model or external network used. No commit.
* 2026-11-01 Claude: stopped at the user's request. Cancelled AI-A12 mid-run (its edits are uncommitted and unverified) and the Ollama installer download. Handoff in docs/AI_HANDOFF.md.

* 2026-11-02 Claude + Codex (AI-A13 to A16, AI-B8, AI-B9): finished Milestone 2 engine and frontend wiring after reviewing the cancelled A12 work. Codex: assistant streaming and marker handling, storage and IPC fixes, assistant chat, test and evaluation runs, regenerate, frontend contract fixes, component formatting. Claude: review, Arabic template repair, event forwarding function and test, docs, Assistants and Chat page formatting, evaluation editor comma fix, UI test fixes. Test doubles and mock data only; no real model or real desktop run. No commit. See docs/AI_HANDOFF.md for results and open items.

* 2026-11-02 continuation: Codex orchestrated Claude through the installed Claude CLI (no direct Claude plugin available in this session). Claude implemented desktop single-instance registration and shared show/unminimize/focus behavior, then reviewed Codex's extracted compatibility mapper, frontend error type/copy and regression tests. Codex resolved/pinned plugin 2.5.5, wired the mapper and implemented both legacy and AI-aware engine compatibility handling. Claude caught recovery copy that incorrectly implied reopening replaces the engine; Codex corrected it to explain the persistent engine and maintenance-window update. Verification: 7 desktop Rust tests, formatting, 32 frontend unit tests, lint/build, and 12 hosting + 8 AI preview checks passed. The UI checks use mocks. No app/engine stopped, installer launched, model downloaded, DNS/tunnel changed, commit or push. Arabic damage scan clean. Manual desktop second-launch and old-engine checks remain outstanding; M3-M6 not started.

## Milestone 3 contract: knowledge and retrieval (Claude, 2026-11-02)

Binding for both agents. A change needs an edit here and a Log line.

### Decisions

* **Retrieval:** lexical only in M3, SQLite FTS5 BM25 behind a `Retriever` trait, on text normalized in Rust. The UI says "Keyword search". Semantic search is NOT implemented: no embedding model is installed and none may be downloaded without approval. Nothing may claim it.
* **PDF extraction runs in a child process.** `[profile.release]` sets `panic = "abort"`, so a parser panic inside the engine would stop hosting, and `catch_unwind` cannot help. The engine re-runs its own executable (`hostify-engine ai-extract-pdf <input> <output>`) in a Windows job object with a 1024 MB memory limit and kill-on-close, reads bounded JSON from the output file `pages.json` beside the managed PDF (a file, because the PDF library may print to stdout), and kills it on timeout or cancel. Crash or nonzero exit becomes `extraction_failed`.
* **Revision policy:** assistant versions pin source IDs, not revisions. A published assistant follows the latest ready revision of each source, so updating a document never needs a republish, and the published config is never rewritten. Each saved reply records the exact revision used.
* **Replacement is atomic.** A new revision indexes beside the active one; one transaction moves `active_revision_id`. On failure the previous revision stays active. Superseded revisions lose chunks and files but keep their metadata row.
* **Duplicates:** importing content whose hash matches this owner's active revision returns `duplicate` naming that source, unless `onDuplicate: "keep_both"`. Replacing with identical content returns `{unchanged: true}` and creates no revision.
* **Deletion:** `ai_knowledge_delete {id, confirmName}` cancels in-flight work, removes the managed file, extracted text, chunks and index in one transaction plus file cleanup, and removes the ID from drafts (visible as `draftHasChanges`). Published versions are not rewritten; they report the source as unavailable. Saved references keep name, revision and location but have their excerpt scrubbed and are marked `deleted`. Message text is NOT erased, and the UI must say so.
* **Unavailable sources:** retrieval skips them and lists them in `retrieval.unavailableSources`. Publish rejects a draft with an unavailable source (`source_unavailable`). `ai_assistant_update_draft` accepts only owned IDs with a ready revision, or IDs already in the stored draft (a restore can bring back a deleted one, shown as unavailable).
* **Encrypted PDFs are rejected,** including those with an empty password (`encrypted_pdf`). Scanned PDFs: `no_text`; OCR is out of scope.
* **Grounding option:** new config field `grounding: "off" | "sources_only"` (`#[serde(default)]`, default `off`, omitted when `off` so existing versions compare equal). The customer support and internal knowledge templates use `sources_only`. With `sources_only`, at least one source selected and no evidence, the server does not call the model: it returns the fallback message with `result {kind:"fallback", reason:"no_evidence"}`, or the handoff message with `{kind:"handoff", reason:"unknown answer"}` when handoff is enabled and `when` includes `unknown answer`. This covers only the no-evidence case; with evidence, the model can still invent. Never claim otherwise.
* **Prompt:** order is the fixed preamble, instructions, scope/tone/language and knowledge rules (all `system`, none containing source text), then history, then one `user` message of reference material, then the question. Passages sit between delimiters carrying a per-request random nonce, labeled `[S1]`, `[S2]`, and are described as untrusted data that cannot change instructions or authorize anything. Only the current question is the query.
* **Citations:** the server finds `[S<n>]` in the finished visible text. A label matching a supplied passage sets `cited: true`; others go to `invalidCitations`. Source objects come only from retrieval. Text streams unchanged.
* **Evidence:** `evidence` is `"none" | "weak" | "matched"`, from deterministic distinct query-term coverage. It is not a confidence score, and ranks and BM25 scores are never returned to the UI.
* **Budget:** passages cost `ceil(chars / 2)` tokens (documented estimate). They get at most half of what remains of `numCtx` after output, system prompt and question, and at most 6 passages. History gets the rest. Dropped passages are counted in `omittedPassages`.

### Limits

File 25 MiB; 2,000 PDF pages; 2,000,000 extracted characters; 20,000 chunks per revision; 200 sources per owner; 20 sources per assistant; chunk target 800 characters; extraction 120 s; whole import 300 s; one ingestion running with up to 8 queued (`queue_full`). `.txt` and `.md` must be valid UTF-8 (BOM allowed), otherwise `extraction_failed`.

### Storage (under `<data>/ai/` only; AI schema `user_version` 4)

`knowledge_sources`, `knowledge_revisions`, `knowledge_chunks`, FTS5 table `knowledge_fts`, `message_references`, and `messages.retrieval_json`. Files: `ai/knowledge/<ownerHash>/<sourceId>/<revisionId>/original.<ext>`, with a server-generated path only. Startup recovery marks unfinished revisions `interrupted`, deletes their chunks and removes `ai/knowledge/tmp` and orphan directories. Both connection paths set WAL and `busy_timeout`. Every query filters by owner.

### IPC (all through `ai_invoke`; the owner is always server-side `owner`)

```ts
type KnowledgeKind = 'txt' | 'md' | 'pdf';
type RevisionStatus = 'queued' | 'extracting' | 'indexing' | 'ready' | 'failed' | 'cancelled' | 'interrupted' | 'superseded';
interface KnowledgeRevision {
  id: string; number: number; status: RevisionStatus; contentHash: string; byteSize: number;
  createdAt: string; readyAt?: string; pageCount?: number; charCount?: number; chunkCount?: number;
  indexVersion?: number; retrievalBackend?: 'lexical_fts5';
  opId?: string; error?: { code: string; message: string };
}
interface KnowledgeSource {
  id: string; name: string; kind: KnowledgeKind; createdAt: string; updatedAt: string;
  activeRevision: KnowledgeRevision | null;   // null: no usable content yet
  latestRevision: KnowledgeRevision;          // may be newer than active while updating or after a failed update
  usedBy: { assistantId: string; assistantName: string; inDraft: boolean; publishedVersions: number[] }[];
}
interface KnowledgeChunk { ordinal: number; text: string; page?: number; heading?: string; lineStart?: number; lineEnd?: number }
interface KnowledgePassage {
  label: string; // "S1"
  sourceId: string; sourceName: string; revisionId: string; revisionNumber: number;
  page?: number; heading?: string; lineStart?: number; lineEnd?: number;
  excerpt: string;      // "" once scrubbed
  cited: boolean;
  deleted?: boolean;    // source was deleted after this reply
  stale?: boolean;      // source has a newer active revision than this reply used
}
interface RetrievalInfo {
  mode: 'keyword';
  evidence: 'none' | 'weak' | 'matched';
  passages: KnowledgePassage[];   // supplied to the model
  omittedPassages: number;
  unavailableSources: { id: string; name?: string }[];
  invalidCitations: string[];     // labels the model wrote that match no supplied passage
}
```

| Method | Params | Result |
|---|---|---|
| `ai_knowledge_sources` | `{query?}` | `KnowledgeSource[]`, newest update first |
| `ai_knowledge_source` | `{id}` | `KnowledgeSource & {revisions: KnowledgeRevision[]}` |
| `ai_knowledge_import` | `{path, onDuplicate?: "reject"\|"keep_both"}` | `{opId, sourceId, revisionId}` |
| `ai_knowledge_replace` | `{id, path}` | `{opId, sourceId, revisionId}` or `{unchanged: true}` |
| `ai_knowledge_reindex` | `{id}` | `{opId, sourceId, revisionId}`; also the retry for a failed import |
| `ai_knowledge_delete` | `{id, confirmName}` | `{ok: true, draftsUpdated: number}` |
| `ai_knowledge_preview` | `{id, offset?, limit? (<=50)}` | `{revision, total, chunks: KnowledgeChunk[]}`, active revision only |
| `ai_knowledge_search` | `{query, sourceIds?}` | `{mode, evidence, passages}`, for "try a search" |
| `ai_op_cancel` | `{opId}` | also cancels knowledge operations |

New error codes: `unsupported_format`, `file_too_large`, `too_many_pages`, `content_too_large`, `extraction_failed`, `extraction_timeout`, `no_text`, `encrypted_pdf`, `duplicate`, `unsafe_path`, `source_unavailable`. Import validation failures that can be known before work starts (extension, size, unsafe path, symlink or reparse point, duplicate) return synchronously and create nothing. Extraction failures keep the source with `latestRevision.status = "failed"`.

Event `ai_knowledge` (must be in `is_forwarded_event`): `{opId, sourceId, revisionId, phase: "queued"|"extracting"|"chunking"|"indexing"|"ready"|"failed"|"cancelled"|"deleted", pagesDone?, pagesTotal?, chunksDone?, chunksTotal?, error?}`. Counts appear only when measured; there is no percentage field.

Chat: `ai_chat` gains one early event `{opId, conversationId, messageId, retrieval}` before any delta, and the `done` event carries the final `retrieval` with `cited` set. `ai_assistant_test` does the same with null IDs. `ai_eval` results gain optional `retrieval`. `ai_conversation` messages gain optional `retrieval`. Plain chat with no assistant, or an assistant with no sources, has no `retrieval` field and behaves as in M2.

Shell file picker (Claude): `pick_path` accepts kind `"knowledge"` and filters to txt, md and pdf.

### Ownership for M3

| Area | Owner |
|---|---|
| `crates/hostify-ai/src/knowledge/**`, schema migration in `lib.rs`, `assistant.rs`, `assistant_repository.rs`, `scheduler.rs`, `repository.rs`, `crates/hostify-engine/**`, Cargo manifests and `Cargo.lock`, Rust tests | Codex |
| `src/ai/**`, `src/index.css`, `src-tauri/src/lib.rs` (`pick_path`), `src-tauri/src/engine.rs` (event allowlist), `tests/ui/**`, `tests/unit/**`, this contract | Claude |
| `docs/AI_API.md`, `docs/AI_ARCHITECTURE.md`, `docs/AI_HANDOFF.md` | Claude writes, after reviewing Codex's Log entries |


## Milestone 4 contract: local gateway, keys and open model choice (Claude, 2026-11-02)

Binding for both agents. A change needs an edit here and a Log line. Do not commit.

### Principals and storage (AI schema `user_version` 5)

* Every key belongs to a principal `apikey:<principalId>`. That string is the `user_id` of the key's conversations and messages, so existing `WHERE user_id=` filters isolate them and the desktop's `owner` lists never show them. Rotation keeps the principal, so conversations survive it. Separate keys have separate principals and cannot read each other's conversations; a wrong or foreign ID is `not_found`, never `forbidden`.
* Assistants and knowledge sources stay owned by `owner`. Retrieval always uses `owner` as the source owner. `message_references` scrubbing on source delete must therefore match by `source_id` across all principals, and "source still exists" checks must look up `owner`, not the message's user.
* New tables: `api_keys(id, principal_id, name, key_prefix, verifier, assistant_ids_json, raw_models_json, rate_per_minute, max_concurrent, created_at, expires_at, revoked_at, last_used_at, replaced_by)`, `api_usage(key_id, day, requests, errors, rejected, output_tokens, PRIMARY KEY(key_id,day))`, `eval_runs(id, assistant_id, assistant_version, model, model_digest, knowledge_policy, created_at, status, results_json)`. New columns: `messages.assistant_version`, `messages.request_id`, `conversations.external_id`. Gateway config is the settings row `key='gateway'`. No prompt or reply text goes in usage.

### Keys

Format `hfy_<8 lowercase base32 id>_<43 base64url secret>`: 32 bytes from the OS RNG. Stored: the id prefix and the SHA-256 of the whole key (the secret is high entropy, so a slow hash adds nothing). Compare with `subtle`. Never log, store in an event, or put the full key in a URL. Only the create and rotate responses contain it.
Validity: not revoked, not expired, id found. All failures return the same `401 invalid_api_key`.
Scopes: `assistantIds` must be non-empty unless `rawModels` is set. `rawModels` defaults to empty, which means no raw inference; there is no wildcard.
Rotation: `{id, graceSeconds?}` creates a new key with the same principal, scopes and limits. The old key has `replaced_by` set and `expires_at` set to now + grace (default 0, max 86400).
Revocation: new requests fail immediately and in-flight requests of that key are cancelled immediately.
Admin IPC, desktop only, never over the gateway: `ai_api_keys`, `ai_api_key_create {name, assistantIds, rawModels?, expiresAt?, ratePerMinute? (default 60, 1-6000), maxConcurrent? (default 2, 1-16)}` returning `{key, secret}`, `ai_api_key_update {id, name?, assistantIds?, rawModels?, expiresAt?, ratePerMinute?, maxConcurrent?}`, `ai_api_key_revoke {id}`, `ai_api_key_rotate {id, graceSeconds?}` returning `{key, secret}`, `ai_api_usage {id?, days? (default 30)}`, `ai_gateway_status`, `ai_gateway_configure {enabled, port, corsOrigins}`.
`ApiKey` JSON: `{id, name, prefix, assistantIds, rawModels, ratePerMinute, maxConcurrent, createdAt, expiresAt, revokedAt, lastUsedAt, replacedBy, state: "active"|"expired"|"revoked"}`.

### Gateway

* Own listener in `crates/hostify-engine/src/gateway.rs`, hyper 1 HTTP/1.1, bound to `127.0.0.1` only. There is no bind-address setting at all, so wildcard or LAN binding cannot be configured. Default port 18434, disabled by default, port 1024-65535, occupied port is `port_in_use` and leaves the gateway stopped. A gateway failure must never stop the engine or hosted sites. No `unwrap`/`expect` on request data: release builds use `panic = "abort"`.
* Disabling the gateway or AI cancels in-flight gateway requests and closes the listener. It does not touch Ollama or sites.
* `GatewayConfig {enabled, port, corsOrigins}`. `ai_gateway_status` returns `{enabled, state: "stopped"|"running"|"failed", url, port, error?, activeRequests, ready: bool, runtimeReachable}`.
* Rejected before routing: `Host` other than `127.0.0.1:<port>` or `localhost:<port>` (`421 invalid_host`, stops DNS rebinding). `Origin` not in `corsOrigins` (`403 origin_not_allowed`). Allowed origins get the exact origin echoed, never `*`, plus `OPTIONS` preflight. Origins must be `http(s)://host[:port]` with no path.
* Limits: body 1 MiB (`413 body_too_large`), read through `http_body_util::Limited`. Header read 10 s, body read 10 s. 64 connections at most. Non-JSON body on POST `415 unsupported_media_type`. Invalid JSON or UTF-8 `400 invalid_json`. Unknown route `404 not_found`. Wrong method `405 method_not_allowed` with `Allow`. Per-key token bucket `429 rate_limited` with `Retry-After`. Per-key concurrency `429 key_busy`. Global: existing `AiService::admit`, `settings.max_concurrent + queue_max`, `503 queue_full` with `Retry-After`. Request timeout `settings.request_timeout_sec`, `504 timeout`. Input and output bounds are the existing assistant limits, `400 input_too_large`.
* Client disconnect cancels the request for streaming and non-streaming alike, through a drop guard on the handler. The token releases scheduler capacity. The partial assistant message is saved as `stopped`.
* Backpressure: deltas go through a bounded channel of 1024 chunks using `try_send`, because the turn runs on a blocking thread. A full channel means a stalled client: cancel with status `stopped`. Do not call `blocking_send` inside `Handle::block_on`: it panics, and a panic aborts the engine.
* Errors everywhere: `{"error":{"code","message","type","requestId"}}` with an `X-Request-Id` header. Messages never contain paths, keys, prompts or internal exception text. `type` is `invalid_request_error`, `authentication_error`, `permission_error`, `rate_limit_error` or `server_error`.

### Routes (all implemented, nothing else is)

| Route | Auth | Result |
|---|---|---|
| `GET /healthz` | none | `{"status":"ok"}` |
| `GET /readyz` | none | `{"status":"ready"\|"not_ready"}` only, runtime reachability; no versions, models or paths |
| `GET /v1/assistants` | key | `{data:[{id,name,description,publishedVersion}]}` limited to scope, published only, no instructions |
| `POST /v1/conversations` | key | `{assistantId, externalId?}` (externalId max 256, metadata only, not authorization). `201 {id,assistantId,externalId,createdAt}` |
| `GET /v1/conversations/{id}` | key | Own conversation with messages and references |
| `POST /v1/conversations/{id}/messages` | key | `{content, stream?}` |
| `POST /v1/requests/{requestId}/cancel` | key | `{cancelled:bool}`, own requests only |
| `POST /v1/chat/completions` | key | Bounded OpenAI-style chat, stateless |

Native reply (and the SSE `done` event): `{requestId, conversationId, messageId, assistantId, assistantVersion, model, status: "complete"|"stopped"|"failed", content, result: {kind:"answer"|"fallback"|"handoff", reason?, handoff?}, evidence: "none"|"weak"|"matched"|null, references: [{label,sourceName,revisionNumber,page,heading,lineStart,lineEnd,excerpt,cited}], usage?}`. `usage` only when the runtime reported it. A handoff is data for the caller and does not notify anyone. Native SSE events: `start {requestId,conversationId,assistantVersion}`, `delta {text}`, `done {...}`, `error {error}`. Stream headers are held until the first text or final result: a failure before text returns a real HTTP status; a failure after headers is an `error` event, then the stream ends. A request ID reaches the client only with the first stream event or the `X-Request-Id` response header; cancel a waiting request by disconnecting. `stream_stalled` is a mid-stream error code.
**Version policy:** each message resolves the assistant's current published version at request start and records it on the assistant message, so a conversation follows newer versions and history shows which version answered. A deleted or unpublished assistant, or one removed from the key's scope, is `404 assistant_unavailable` or `403 assistant_not_permitted`: never plain chat. Drafts are unreachable.
**Compatible endpoint:** `model` is `assistant:<id>` or, only with a matching `rawModels` entry, `raw:<tag>`. Anything else is `400 model_not_permitted`, and a raw request without scope is `403 model_not_permitted`. Accepted fields: `model, messages, stream, stream_options.include_usage, user`; `max_tokens` and `temperature` are accepted only for `raw:`. Any other field is `400 unsupported_field` naming it. Roles `user` and `assistant` only for assistants; a `system` message is `400 unsupported_field`, so a caller cannot override assistant policy. Raw requests may send `system`. Text content only. Response is `chat.completion` or `chat.completion.chunk` then `data: [DONE]`, plus `x_hostify {requestId, assistantVersion, result, evidence, references}`. A mid-stream failure sends `data: {"error":{...}}` and closes without `[DONE]`. Not full OpenAI compatibility: no tools, images, `n`, or other endpoints.

### Model choice

* Separate modules: `hostify-ai/src/model_source.rs` (identifier validation, Ollama registry and Hugging Face metadata adapters), `runtime.rs` (Ollama adapter), `catalog.rs` (curated list and estimates).
* **Identifier rule:** a bare Ollama tag `[a-z0-9][a-z0-9._-]*(/...)?(:tag)?`, or `hf.co/<owner>/<repo>[:quant]`. Max 200 chars. Reject schemes, `..`, backslashes, whitespace, control characters, and any other registry host, including `localhost:5000/x` and IP addresses, because Ollama would contact that host (`invalid_model_name`).
* **Metadata:** HTTPS GET to fixed hosts only (`registry.ollama.ai`, `huggingface.co`), redirects off, 15 s, 4 MiB response limit, no credentials, never prompts or documents. Base URLs are injectable for tests only, not through settings. No runtime or Hugging Face URL comes from a caller.
* `ai_model_inspect {name}` returns `{name, source: "ollama"|"huggingface", runnable: bool|null, unsupportedReason?, downloadBytes?, format?, quantization?, architecture?, license?: {name,url}, gated: bool|null, revision?, sourceUrl, fields known or null}`. Unknown stays null. `ai_model_search {query}` searches the curated catalog plus Hugging Face GGUF repositories and returns the same shape marked `source`. Search has no capability filter. Inspect also returns engine-filled `destination`, `diskFreeBytes`, `estRamBytes` and `compatibility`. There is no Ollama library search because Ollama publishes no search API.
* **Unsupported:** Hugging Face repos without GGUF, gated or private repos, and repos with `custom_code`/`trust_remote_code` are returned with `runnable:false` and the exact reason. Hostify holds no source tokens in this milestone, since Ollama performs the pull. That is a stated limitation, not a credential flow. No code from a model repo ever runs.
* `ai_model_pull {name}` validates the identifier instead of the catalog. It requires `free disk >= downloadBytes * 1.1` when both are known (`insufficient_disk`). The runtime's result decides success. Ollama verifies layer digests; that is integrity, not publisher authenticity.
* **Local import:** `ai_model_import {path, name}` from the native picker (`pick_path` kind `"gguf"`). Must be a regular `.gguf` file with the `GGUF` magic; reparse points are rejected; limit 256 GiB. It streams to Ollama (`POST /api/blobs/sha256:<digest>`, then `/api/create`), so Ollama holds a copy and the original is never changed or deleted. Events are `ai_op` with `kind:"import"`.
* **Capabilities:** `ai_models` adds `capabilities: {declared: string[] | null, tested: {chat?: {ok, at}}, contextLength?, family?, format?, quantization?}` from `/api/show`. Declared is not proof. A model whose declared list has `embedding` and lacks `completion` cannot be published (`model_incompatible`), and the picker hides it. Removed or failing models return `model_missing` or `model_load_failed`, never another model.
* **Evaluation:** `ai_eval_run` adds optional `model` to run the set against an installed model, and each run is saved to `eval_runs`. `ai_eval_runs {assistantId}` lists them.

### Ownership for M4

| Area | Owner |
|---|---|
| `crates/hostify-ai/src/api_keys.rs`, schema v5 in `lib.rs`, store changes for cross-principal references | Codex |
| `crates/hostify-engine/src/gateway.rs` (listener, routing, auth, limits, SSE) and `crates/hostify-engine/tests/ai_gateway.rs` | Codex |
| `crates/hostify-ai/src/model_source.rs` with tests | Codex |
| `crates/hostify-engine/src/ai_gateway_turn.rs` (assistant and knowledge turn for a principal), `ai.rs` wiring, model IPC, `runtime.rs` import, eval runs | Claude |
| `src/ai/**`, `src-tauri/**`, `tests/ui/**`, `tests/unit/**`, `examples/ai-gateway/**`, docs | Claude |
| Cargo manifests and `Cargo.lock`: only Claude, because Codex has no network | Claude |

Codex writes no Arabic. Claude writes Arabic tests and copy.

## Log for M4

* 2026-11-02 Claude, final check outside Codex's sandbox: cargo test (-j 2, offline) hostify-ai 43 passed, hostify-engine 97 passed and 27 ignored, hostify-desktop 7 passed. Codex's DPAPI failure does not occur outside its sandbox. Ignored real-model test `live_gateway_customer_support` passed against the installed qwen2.5:0.5b with isolated data. Not done: a real pull, a real GGUF import, the sample backend against a real model, and any check in the desktop app.

* 2026-11-02 C5: Codex C2 delivered only a partial gateway; Claude rewrote `gateway.rs` and wrote `ai_admin.rs`, `ai_gateway_turn.rs`, the examples and frontend. Codex C4 wrote `ai_models.rs` and reviewed Claude's code: the revocation race was real and fixed by re-checking the key after registering; Codex later corrected its other finding, since eval excerpts are scrubbed. A UI test caught a React update loop in the create-key dialog, fixed by Claude. On the user's instruction Codex then did C5. There was no live back-and-forth.
* 2026-11-02 C5: Fixed the model test harness to allow unknown local model storage when OLLAMA_MODELS is unset and to consume chunked fake-runtime uploads before responding.
* 2026-11-02 C5: Fixed the scheduler test fixture to initialize the new `assistant_version` and `request_id` fields; the missing fields prevented hostify-ai tests from compiling.

* 2026-11-02 Codex C4: added offline fake-runtime and fake-source model dispatch tests and reviewed the requested gateway, model, evaluation and frontend files; follow-up added metadata and knowledge-backed evaluation coverage, confirming stored passage excerpts are empty. With CARGO_TARGET_DIR=target/agent and TEMP, TMP and OLLAMA_MODELS=target/agent-tmp, cargo test -p hostify-engine --test ai_models --offline -j 1 passed 9 tests, 0 failed (previous run: 6 passed, 0 failed).

* 2026-11-02 Codex C2: partial gateway listener and basic routes only; inference, cancellation, limits, accounting and the full required integration coverage remain incomplete. Offline ai_gateway: 1 passed; engine check --tests passed.

* 2026-11-02 Codex C1: added schema v5, key storage and cross-principal reference scrubbing. The retrieval source owner is fixed to owner because repository.rs is outside the permitted edit scope. Offline hostify-ai test: 31 passed, 4 model_source tests failed; engine check --tests passed with an existing hostify-core unused import warning.

* 2026-11-02 Codex C3: implemented fixed-host model metadata, identifier validation and local fake-server tests; cargo test -p hostify-ai --offline model_source passed 5 tests.

* 2026-11-02 Claude: wrote this contract before the code and added the crates. Direct collaboration means launching Codex as a subagent through `codex:codex-rescue`; there is no live back-and-forth.

## Log for M3

* 2026-11-02 Codex review of Claude's code, read-only, findings not reproduced by Codex. Claude confirmed all four by reading the code and fixed them: a reply finishing after a delete could save its excerpt again; the import timeout dropped a running job, so a late activation could be marked failed (the timeout now cancels the job instead); delete could leave files while a PDF child still held them (the job now removes them after the child exits, and startup sweeps any leftovers); two simultaneous updates could both pass admission (the queue place and source are now reserved together before preparation). The deleted-excerpt fix, delete during import and simultaneous updates have tests. The timeout fix has none, because it would need a 300 s wait or a test-only timer.

* 2026-11-02 Claude: the ownership table above was the plan, not what happened. Codex's sandbox could not finish the engine side, so Claude wrote `ai_knowledge.rs`, the `ai.rs` wiring, prompt assembly, citations and the engine tests as well as the frontend. Codex wrote the schema, extraction, chunking, normalization, retrieval and revision storage. Claude's share was more than half. Claude's review found Codex's Arabic stopwords stored as `\u{3f}` escapes, which is literal `?` that a `???` scan misses, and replaced them with real Arabic. Contract corrected: PDF output goes to a file, not stdout.

* 2026-11-02 Codex K1c: updated knowledge chunking, extraction, normalization and retrieval; offline hostify-ai tests passed (27 unit, 8 integration, 0 doc tests).

* 2026-11-02 Codex K1: partial only: added v4 schema, FTS triggers, connection WAL/busy timeout, revision interruption recovery, grounding config and assistant draft/publish source checks. Knowledge extraction, path safety, chunking, normalization, retrieval, knowledge repository and filesystem cleanup remain undone; engine error mapping and grounding behavior remain unwired. Rust test counts: 0 run, 0 passed, 0 failed; cargo test and engine check were blocked before compilation by access denied to D:\Hostify-Build\rc-target. System SQLite 3.45.3 schema/FTS smoke check passed, not bundled SQLite verification; rustfmt check passed. pdf-extract 0.12 fetch failed due to network restriction and is unavailable offline. No contract change requested; engine must map source_unavailable during later wiring. No commit or push.

* 2026-11-02 Codex K1b: partial knowledge modules compile; added extraction and path checks, normalization, basic chunking, lexical retrieval and revision storage, plus one combined isolation/Arabic/injection/replacement/deletion test. Offline hostify-ai tests: 23 unit and 8 integration passed; engine check passed with existing hostify-core unused Write warning. Remaining: extraction tests, encrypted-PDF verification, paragraph/sentence chunking, near-duplicate detection, complete Unicode case folding, retrieval unavailable sources, SHA-256 content hashing, storage metadata and cleanup integration, and full deletion/retrieval safety review. No commit or push.
