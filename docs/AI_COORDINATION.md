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


## Log for M3

* 2026-11-02 Codex review of Claude's code, read-only, findings not reproduced by Codex. Claude confirmed all four by reading the code and fixed them: a reply finishing after a delete could save its excerpt again; the import timeout dropped a running job, so a late activation could be marked failed (the timeout now cancels the job instead); delete could leave files while a PDF child still held them (the job now removes them after the child exits, and startup sweeps any leftovers); two simultaneous updates could both pass admission (the queue place and source are now reserved together before preparation). The deleted-excerpt fix, delete during import and simultaneous updates have tests. The timeout fix has none, because it would need a 300 s wait or a test-only timer.

* 2026-11-02 Claude: the ownership table above was the plan, not what happened. Codex's sandbox could not finish the engine side, so Claude wrote `ai_knowledge.rs`, the `ai.rs` wiring, prompt assembly, citations and the engine tests as well as the frontend. Codex wrote the schema, extraction, chunking, normalization, retrieval and revision storage. Claude's share was more than half. Claude's review found Codex's Arabic stopwords stored as `\u{3f}` escapes, which is literal `?` that a `???` scan misses, and replaced them with real Arabic. Contract corrected: PDF output goes to a file, not stdout.

* 2026-11-02 Codex K1c: updated knowledge chunking, extraction, normalization and retrieval; offline hostify-ai tests passed (27 unit, 8 integration, 0 doc tests).

* 2026-11-02 Codex K1: partial only: added v4 schema, FTS triggers, connection WAL/busy timeout, revision interruption recovery, grounding config and assistant draft/publish source checks. Knowledge extraction, path safety, chunking, normalization, retrieval, knowledge repository and filesystem cleanup remain undone; engine error mapping and grounding behavior remain unwired. Rust test counts: 0 run, 0 passed, 0 failed; cargo test and engine check were blocked before compilation by access denied to D:\Hostify-Build\rc-target. System SQLite 3.45.3 schema/FTS smoke check passed, not bundled SQLite verification; rustfmt check passed. pdf-extract 0.12 fetch failed due to network restriction and is unavailable offline. No contract change requested; engine must map source_unavailable during later wiring. No commit or push.

* 2026-11-02 Codex K1b: partial knowledge modules compile; added extraction and path checks, normalization, basic chunking, lexical retrieval and revision storage, plus one combined isolation/Arabic/injection/replacement/deletion test. Offline hostify-ai tests: 23 unit and 8 integration passed; engine check passed with existing hostify-core unused Write warning. Remaining: extraction tests, encrypted-PDF verification, paragraph/sentence chunking, near-duplicate detection, complete Unicode case folding, retrieval unavailable sources, SHA-256 content hashing, storage metadata and cleanup integration, and full deletion/retrieval safety review. No commit or push.
