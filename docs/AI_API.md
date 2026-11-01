# Hostify AI API implementation status

The Tauri `ai_invoke` command forwards `ai_*` calls to the engine. The engine implements status, hardware, catalog, models, settings, owner-scoped conversation CRUD and export, and chat send/stop. `ai_model_delete` requires an exact `confirmName`; model load and unload use Ollama's keep-alive API.

`ai_chat_send` accepts `conversationId`, `content`, optional `model` and optional `regenerateMessageId`; it returns `opId`, `userMessageId` and `assistantMessageId` after persisting the user and streaming assistant messages. The model falls back to `defaultModel`. A regeneration ID must identify an assistant message in the conversation; a new user and assistant pair is appended. Validation and queue admission errors are returned synchronously. Runtime connection failures arrive asynchronously as a final `ai_chat` event with `status: "failed"` and error code `runtime_offline`.

`ai_chat` events contain `opId`, `conversationId`, `messageId` and either a coalesced `delta` or `done: true` with `status` (`complete`, `stopped`, or `failed`), optional `error`, and optional `usage`. `ai_chat_stop` accepts `opId` and returns `{stopped: bool}`; partial assistant text is retained. Queue settings take effect when existing chat operations have drained.

`ai_model_pull` accepts a catalog `name` and returns `{opId}`; names outside the catalog return `invalid_input`. Pull progress is emitted as `ai_op` events with `opId`, `kind: "pull"`, `model`, `state: "running"`, optional numeric `completedBytes` and `totalBytes`, and optional runtime `status`. A final event has state `done`, `failed`, or `cancelled`; failures include an `error`. Operation states are persisted in the AI database. `ai_op_cancel` accepts `opId` and returns `{cancelled: bool}` for active pull operations.

`ai_benchmark` accepts `{model}` and returns `{opId}` immediately. It sends a fixed short prompt through Ollama chat without saving a conversation. A final `ai_op` event has `kind: "benchmark"`, `model`, and `state: "done"` or `"failed"` (with `error`). On success, `promptTokens` and `outputTokens` appear only when Ollama reports their counts; `tokensPerSecond` is calculated from `eval_count` and nonzero `eval_duration` in nanoseconds and omitted if unavailable. Benchmark operations are not persisted or cancellable.

On Windows, `ai_hardware` enumerates display adapters from the registry. VRAM is null when unavailable; a DWORD fallback can be truncated, as noted in `notes`. Real inference has not been verified.

Milestone 2 is not wired: `ai_assistant_*` and `ai_eval_*` methods and assistant-aware chat are unavailable. The crate contains standalone assistant configuration defaults and bounds validation, prompt assembly, and marker parsing, covered by unit tests; these helpers do not yet affect runtime requests or persisted messages.
