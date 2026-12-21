# Hostify AI API implementation status

## M5 desktop and remote integration (2026-11-02)

Desktop pipe dispatch now implements `ai_remote_status`, `ai_remote_owner_set`, `ai_remote_configure`, `ai_remote_sessions`, `ai_remote_session_revoke`, `ai_remote_sessions_revoke_all`, `ai_remote_login_unlock`, `ai_remote_audit`, `ai_remote_plan`, `ai_remote_activate`, `ai_remote_verify` and `ai_remote_disable`. HTTP listeners never route these administration methods. Configuration, planning and lifecycle mutations are serialized by the engine operations lock. Status and revocation remain available with AI disabled.

The full web route/session/turn contract is in `AI_COORDINATION.md` under Milestone 5. Web turns survive browser disconnect and are recovered through saved conversation polling; API-key disconnect cancellation retains the M4 policy. Desktop shells receive `ai_conversation_changed` after web turn start/end. Remote shutdown cancels only that listener's web/API work, not the local API gateway or hosted sites.

Planning makes read-only Cloudflare requests and returns exact changes plus expiry/hash. Activation revalidates before mutation and requires plan ID/hash and confirmed hostname. Verification reports `scope: from_this_pc` and `independentExternalNetwork: false`; it must not be represented as a successful probe from another network. No actual public activation or runtime behavior was verified in the integration continuation; builds/compile only, tests stopped at user request. See `examples/ai-remote/README.md` for the backend example.

Everything here is implemented in the engine and covered by automated tests against a local fake Ollama. Most of it has also run against a real model through the engine (`crates/hostify-engine/tests/ai_live.rs`); handoff and fallback markers and the desktop UI have not.

The Tauri `ai_invoke` command forwards `ai_*` calls to the engine. Pushed events reach the UI only if they are listed in `is_forwarded_event` in `src-tauri/src/engine.rs`; `ai_chat`, `ai_op` and `ai_eval` are listed.

All AI methods act as the fixed local user `owner`. Clients cannot choose a user.

The desktop shell normalizes missing AI capabilities to `engine_outdated`, for both legacy `Unknown method: ai_*` strings and `not_found / Unknown AI method` responses from AI-aware engines. Ordinary `not_found` resources keep their original code. This is a compatibility hint, not a version handshake; it never restarts or upgrades the connected engine.

## Status, models and settings

The engine implements status, hardware, catalog, models, settings, and owner-scoped conversation CRUD and export. `ai_model_delete` requires an exact `confirmName`. Model load and unload use Ollama's keep-alive API.

On Windows, `ai_hardware` enumerates display adapters from the registry. VRAM is null when unavailable; a DWORD fallback can be truncated, as noted in `notes`.

## Chat

`ai_chat_send` accepts `conversationId`, `content`, and optional `model`, `assistantId` and `regenerateMessageId`. It returns `opId`, `userMessageId` and `assistantMessageId` after saving the messages. Validation and queue admission errors are returned synchronously and save nothing. Runtime failures arrive as a final `ai_chat` event with `status: "failed"`.

Model choice: the assistant's model, then `model`, then `defaultModel`.

Assistant choice:

* An explicit `assistantId` uses that assistant's latest published version. No published version returns `not_found`.
* Without `assistantId`, a conversation that already has an assistant keeps using its latest published version. If that assistant was deleted or has no published version, the send continues as plain chat.
* The conversation stores `assistantId` and `assistantVersion`.
* Limits are clamped to the lower of the version's params and the current settings. The system prompt counts against the context budget.

Regeneration: `regenerateMessageId` must be the last message and have role `assistant`, otherwise `invalid_input` (`not_found` for an unknown id). `content` is ignored and the preceding user message is used. The old reply is deleted and no new user message is added. `userMessageId` is the existing user message.

`ai_chat` events contain `opId`, `conversationId`, `messageId` and either a `delta` or `done: true` with `status` (`complete`, `stopped`, `failed`), optional `error`, optional `usage`, and `result` for assistant replies. `ai_chat_stop` accepts `opId` and returns `{stopped: bool}`; partial text is kept.

## Assistant replies

Replies stream as they arrive. A line that could still become a marker is held back until it is complete, so `[[HANDOFF: reason]]` and `[[FALLBACK]]` are never shown or saved. Markers inside fenced code stay as text, and only the first marker counts.

`result` is `{ kind: "answer" | "fallback" | "handoff", reason?, handoff?: { reason, summary } }`.

* A reply that is only a marker shows the configured `fallback.message` or `handoff.message`.
* With handoff disabled, the prompt does not offer the handoff marker, and a marker the model emits anyway is reported as `fallback`.
* A stopped or failed reply keeps only released text and has no `result`.
* Model output never authorizes an action.

## Assistants

`ai_assistants`, `ai_assistant {id}`, `ai_assistant_create {name, description?, template?}` (`template`: `customer_support`, `internal_knowledge`, `coding`, `writing`, `blank`), `ai_assistant_update_draft {id, draft, name?, description?}`, `ai_assistant_publish {id, note?}`, `ai_assistant_version {id, version}` returning `{version, config, createdAt, note}`, `ai_assistant_restore {id, version}`, `ai_assistant_delete {id, confirmName}`.

An assistant includes `draftHasChanges`, and `versions` newest first. Publishing requires the model to be installed; a name without a tag means `:latest`. Published versions are immutable.

## Testing an assistant

`ai_assistant_test {id, target: "draft" | number, messages}` returns `{opId}` and saves nothing. The last message must have role `user`; the oldest messages are dropped to fit the context. It emits `ai_chat` events with `conversationId` and `messageId` set to null. Stop it with `ai_chat_stop`.

## Evaluation

`ai_eval_cases {assistantId}`, `ai_eval_case_upsert {assistantId, case}` (a blank or missing `id` creates a case), `ai_eval_case_delete {assistantId, id}`.

`ai_eval_run {assistantId, target}` returns `{opId}` and emits `ai_eval` events:

* After each case: `{opId, caseId, index, total, result}`
* At the end: `{opId, done: true, status: "complete" | "stopped" | "failed", results, error?}`

A result is `{caseId, passed, checks: [{name, passed, detail}], output}`. Finished results are kept when a run stops or fails. A case too large for the context fails its `input` check and the run continues. Checks only look for words and markers; they do not prove an answer is correct.

## Knowledge

Keyword search only, on `.txt`, `.md` and PDFs with a text layer. Documents do not retrain the model. Types and limits are in `docs/AI_COORDINATION.md`, "Milestone 3 contract".

`ai_knowledge_sources {query?}`, `ai_knowledge_source {id}`, `ai_knowledge_preview {id, offset?, limit?}`, `ai_knowledge_search {query, sourceIds?}`.

`ai_knowledge_import {path, onDuplicate?}`, `ai_knowledge_replace {id, path}` and `ai_knowledge_reindex {id}` return `{opId, sourceId, revisionId}`. Replacing with identical content returns `{unchanged: true}`. `ai_knowledge_delete {id, confirmName}` returns `{ok: true, draftsUpdated}`. `ai_op_cancel` also cancels imports.

Progress arrives as `ai_knowledge` events: `{opId, sourceId, revisionId, phase, chunksDone?, chunksTotal?, error?}`, with `phase` one of `queued`, `extracting`, `chunking`, `indexing`, `ready`, `failed`, `cancelled`, `deleted`. A failed or cancelled update leaves the previous revision in use.

Error codes include `duplicate`, `unsupported_format`, `extraction_failed`, `encrypted_pdf`, `no_text`, `content_too_large`, `extraction_timeout`, `queue_full` and `source_unavailable`.

An assistant draft selects sources with `knowledgeSourceIds` and sets `grounding: "off" | "sources_only"`. A chat or test run adds `retrieval` to its events, once before the reply and again on the final event:

`{mode, evidence: "none" | "weak" | "matched", passages, omittedPassages, invalidCitations, unavailableSources}`. A passage has source name, revision number, location, excerpt and `cited`. Saved passages also report `stale` and `deleted`. `ai_conversation` returns the same object on each reply.

`evidence` measures how many distinct question words were found. It is not confidence or proof that the answer is right. With `sources_only` and no evidence, the server does not call the model and returns the configured handoff or fallback. With evidence, the model can still answer wrongly.

## Pull and benchmark

`ai_model_pull` accepts a catalog `name` and returns `{opId}`; other names return `invalid_input`. Progress is emitted as `ai_op` events with `opId`, `kind: "pull"`, `model`, `state: "running"`, optional `completedBytes` and `totalBytes`, and optional runtime `status`. A final event has state `done`, `failed` or `cancelled`. Operation states are saved in the AI database. `ai_op_cancel` accepts `opId` and returns `{cancelled: bool}`; it cancels pulls, chats, assistant tests and evaluations.

`ai_benchmark` accepts `{model}` and returns `{opId}`. It sends a fixed short prompt without saving a conversation. A final `ai_op` event has `kind: "benchmark"`, `model`, and `state: "done"` or `"failed"`. `promptTokens` and `outputTokens` appear only when Ollama reports them. `tokensPerSecond` comes from `eval_count` and a nonzero `eval_duration`, and is omitted otherwise. Benchmarks are not saved or cancellable.

## Milestone 4: local gateway and admin IPC

The loopback-only gateway is disabled by default. Its routes, request and response examples, errors and limits are documented in [the gateway examples](../examples/ai-gateway/README.md). `GET /healthz` and `/readyz` need no key; all `/v1` routes require a bearer key. It offers assistant listing, conversation creation and retrieval, messages (including SSE), cancellation, and a bounded OpenAI-style chat completions subset. See `AI_COORDINATION.md` for the full contract. The 1 MiB body limit, 10-second header and body read limits, 64 connections, per-key rate/concurrency and global scheduler bounds apply. Stream headers wait for first text or final result; cancel waiting requests by disconnecting. A handoff is data, not a notification.

Desktop-only `ai_invoke` admin methods: `ai_gateway_status`, `ai_gateway_configure {enabled, port, corsOrigins}`, `ai_api_keys`, `ai_api_key_create {name, assistantIds, rawModels?, expiresAt?, ratePerMinute?, maxConcurrent?}`, `ai_api_key_update {id, ...}`, `ai_api_key_revoke {id}`, `ai_api_key_rotate {id, graceSeconds?}`, `ai_api_usage {id?, days?}`, `ai_model_inspect {name}`, `ai_model_search {query}`, `ai_model_import {path, name}`, and `ai_eval_runs {assistantId}`. Create and rotate return `{key, secret}` once. Inspect adds engine-filled destination, disk space, estimated RAM and compatibility; search has no capability filter and unknown `runnable` and `gated` values are null. These methods are not gateway routes.
