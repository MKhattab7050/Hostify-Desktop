# Hostify AI architecture and verification baseline

This document includes historical baseline entries below; use the latest [AI_HANDOFF.md](AI_HANDOFF.md) for current verification evidence. Ollama and a small model have been exercised through the engine. M5 remote integration is compile/build checked only, not runtime-verified. The binding IPC contract is in [AI_COORDINATION.md](AI_COORDINATION.md).

## M5 remote integration modules

`remote_gateway.rs` provides the separate loopback-bound HTTP origin, secure browser sessions, CSRF, bounded login hashing and web/API routing. `ai_remote_turn.rs` runs owner-scoped web turns with duplicate protection, shared conversation admission and disconnect survival. `ai_remote_admin.rs` handles desktop-only configuration, password reset, revocation, status and lifecycle dispatch. `remote_host.rs` adapts Engine credentials and supervision to `remote_tunnel.rs`, whose plan/activate/disable/verify/recover flow journals ownership and fails closed on conflicting resources. Supervisor workers use `ai-remote:` rather than website `tunnel:` keys.

The remote browser bundle is built separately into `dist-remote` and embedded by the engine build script. It does not import desktop IPC. AI disablement stops the remote origin and dedicated connector without modifying DNS; startup recovery reuses only previously saved activation resources and requires fresh verification.

No real activation, DNS changes, public exposure or runtime security verification occurred in this continuation. Public checks are scoped to this PC, not an independent network. Behavioral/security tests were not run at the user's instruction. See the latest handoff for limitations and installer status.

## Module map

- Runtime adapter (partial): `hostify-ai` owns an abstract runtime and loopback-only Ollama HTTP implementation. It must never manage the lifetime or configuration of an external Ollama. Official API: https://github.com/ollama/ollama/blob/main/docs/api.md. `/api/tags` lists installed models, `/api/ps` loaded models, `/api/pull` and `/api/chat` stream NDJSON, `/api/show` returns model information; an empty chat with `keep_alive: 0` unloads. Ignore `message.thinking` and filter `<think>` blocks across chunk boundaries before any persistence or event.
- Orchestration (partial): bounded scheduler, timeouts, cancellation, durable operation states and per-user conversation access inside `hostify-ai`. AI jobs must be spawned independently of pipe handling and site supervision.
- Knowledge (M3): `hostify-ai/src/knowledge` holds extraction, chunking, normalization, FTS5 BM25 retrieval behind a `Retriever` trait, and revision storage. `hostify-engine/src/ai_knowledge.rs` runs the bounded import queue and extracts PDFs in a child process inside a job object, because release builds use `panic = "abort"` and a parser panic in the engine would stop hosting. Data stays under `ai/knowledge` and `ai/ai.db`, scoped to the owner. Search is keyword only. Documents never retrain the model.
- Policy/auth (later): user-scoped authorization and nonrecoverable API-key verifiers. Secret material belongs in the existing credential store or vault, not SQLite plaintext.
- Gateway (later): a distinct listener and routes, never the engine pipe, website routes or Ollama management API. `hostify-control` account HTTP code is local-development-only and explicitly lacks production TLS, MFA and rate limiting; it is a reference, not an Internet-ready gateway.
- UI: job B owns `src/ai` and workspace integration. IPC and event payloads are the boundary; there is no Tauri dependency in the AI crate.

## Storage and lifetime

`HostifyPaths` resolves the data root (`--data-dir`, environment, then LocalAppData); existing hosting state is `hostify.db`. The new isolated `ai/ai.db` uses its own `user_version` migration, with settings, conversation, message and operation tables. On opening, streaming messages become interrupted without dropping partial content, and queued/running operations are interrupted. User-scoped conversation and operation APIs are implemented; chat orchestration is partial. Future knowledge and exports belong under `ai/knowledge` and `ai/exports`. `hostify-core::secrets` wraps Windows Credential Manager; `vault` is user-scoped DPAPI. Neither is currently wired to AI.

## States and transport

The intended operation transitions are `queued -> running -> done|failed|cancelled`; restart marks unfinished work interrupted. Message transitions are streaming to complete, stopped, failed, or interrupted, retaining safe partial text. Cancellation and timeouts must release scheduler capacity. The existing engine pipe is a bounded local named-pipe transport, detaches dispatched work on client disconnect, and streams `Store.events` to subscribers. The supervisor independently owns site processes and must not depend on AI. Chat, pull and benchmark work is spawned and emits events.

## Reuse map

| Existing module | Reuse or boundary |
|---|---|
| `hostify-core::paths` | Data root resolution; keep AI database separate. |
| `hostify-core::{secrets,vault}` | Future credentials and signing secrets. |
| `hostify-engine::{pipe,state}` | Existing dispatch and event envelope; add spawned AI work. |
| `hostify-engine::supervisor` | Isolation boundary; never call it from AI. |
| `hostify-control::accounts_http`, `hostify-core::network_auth` | Reference for later identity work; not a production gateway. |
| `src-tauri/src/{lib,engine}` | Future command forwarding, timeout and event allowlist. |

## Feature and verification matrix

Status columns mean independently demonstrated, not merely designed. Test-double verification refers to the local fake Ollama server; its coverage is partial. On 2026-11-02 runtime status, benchmark, chat, regenerate, stop, and assistant publish, chat, test and evaluation were run through the engine against Ollama 0.40.13 with `qwen2.5:0.5b` (`crates/hostify-engine/tests/ai_live.rs`). The "No" entries below are older and do not reflect that run. Handoff and fallback markers and the desktop UI have not been verified with a real model.

| Feature group | Milestone | Implemented | Verified (automated, test double) | Verified (real model) | Externally blocked |
|---|---:|---|---|---|---|
| Architecture and boundary inventory | 0 | Partial | No | N/A | No |
| Runtime discovery and connection | 1 | Partial adapter | Partial: missing model, closed loopback port, and slow response | No | Real runtime unavailable |
| Hardware readiness | 1 | Windows memory, disk and registry GPU/VRAM | Registry memory parser unit test | N/A | No |
| Catalog and compatibility | 1 | Five Qwen tags and estimator | Estimator unit test | No | Real runtime unavailable |
| Model management and benchmark | 1 | Delete, load, unload, pull and benchmark wired | Fake pull and benchmark metrics; pipe rejects mismatched delete confirmation | No | Real runtime unavailable |
| Chat and conversation storage | 1 | Partial repository and streaming service | Partial: isolation, recovery, reasoning filter, stop and timeout | No | Real runtime unavailable |
| Scheduler, cancellation and limits | 1 | Partial | Queue saturation, input limits, chat stop and timeout | No | Real runtime unavailable |
| Settings, privacy and operational logs | 1 | Settings and partial redaction | Unit tests | N/A | No |
| Assistants and instructions | 2 | Engine: storage, immutable versions, assistant chat, test and evaluation runs. Desktop UI connected, not yet driven end to end | Engine through dispatch: streaming, markers, versions, stop, limits, evaluation. Frontend against mock data only | No | Real runtime unavailable |
| Knowledge and retrieval | 3 | Engine and UI: txt, md, text PDF, keyword search, revisions, references, delete. No semantic search or OCR. Desktop UI not driven end to end | Engine through dispatch: import, PDF child process, grounding, citations, update, cancel, delete. Frontend against mock data only | Partial: `live_knowledge_answers` with `qwen2.5:0.5b`, 3 runs. Conflicting sources not disclosed and no citations emitted | No |
| API gateway and keys | 4 | No | No | No | Real runtime unavailable |
| Remote access, administration and hardening | 5-6 | No | No | No | Real runtime unavailable |

The local fake_ollama test double covers model missing, pull progress and cancellation, chat reasoning filtering, stop, and timeout. Closed-loopback connection failures and connect timeouts map to runtime_offline; slow responses after connecting map to timeout. Registry VRAM can be unavailable or truncated for the DWORD fallback. Running-site coexistence with fake runtime failures is tested. Recent complete history is trimmed conservatively to the context estimate. Chat and operation events are wired; real inference remains unverified.


## Milestone 4 module map and model sources

`gateway.rs` owns the loopback listener, HTTP routing, auth, limits and SSE; `ai_gateway_turn.rs` runs principal-scoped turns and shapes results; `ai_admin.rs` implements desktop administration; `hostify-ai/src/api_keys.rs` stores key verifiers and scopes; `hostify-ai/src/model_source.rs` validates identifiers and inspects fixed metadata sources. Each key has an isolated `apikey:<principalId>` principal. Rotation retains that principal; assistants and knowledge remain owner-owned and are accessed only within key scope. Each turn resolves the currently published assistant version at its start and records it; drafts are not exposed.

| Source/runtime | Support | Capability evidence |
|---|---|---|
| Ollama library tag | Validated tag, inspect and pull through Ollama | Runtime `/api/show` capabilities are declared; only recorded chat checks are tested. License metadata is often unknown. |
| Hugging Face GGUF via `hf.co` | Public GGUF metadata and pull through Ollama | Metadata is declared, not proof of successful inference; runtime and recorded chat tests provide separate evidence. |
| Local GGUF import | Validated regular GGUF file copied into Ollama | Runtime declarations and recorded chat tests are separate; import alone does not prove chat works. |
| Gated/private repos, non-GGUF, custom code | Unsupported; no source tokens or repository code execution | No capability claim. |
| Other registries or runtimes | Unsupported | No capability claim. |
