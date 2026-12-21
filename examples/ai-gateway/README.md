# Local AI gateway examples

`support-backend.mjs` is a Node 20+ example backend; `client.py` is a Python 3.9+ standard-library streaming client. The gateway listens on loopback only and is not full OpenAI compatibility. In AI Studio, publish an assistant, open API & integrations, enable the gateway and create a key scoped to that assistant. Copy its secret when shown; it cannot be retrieved later. Never put the key in a browser or URL. The backend owns customer authentication: `externalId` is a label, not authorization. A handoff is data and notifies nobody; your backend must arrange notification. `qwen2.5:0.5b` is a small test model, not recommended for customer support.

PowerShell example, using a key stored securely on the backend:

```powershell
$env:HOSTIFY_API_KEY = '<secret>'
$env:HOSTIFY_ASSISTANT_ID = '<published assistant id>'
$env:HOSTIFY_URL = 'http://127.0.0.1:18434' # optional
$env:HOSTIFY_TIMEOUT_MS = '120000'          # Node, optional
$env:PORT = '3900'                         # Node, optional; 0 chooses a port
node examples/ai-gateway/support-backend.mjs
# In another backend shell with the key and assistant ID set:
$env:HOSTIFY_TIMEOUT_SECONDS = '120'       # Python, optional
python examples/ai-gateway/client.py 'Hello'
```

The example web page and `/handoffs` endpoint are demonstrations, not customer authentication or a production handoff queue.

## Routes

Examples below use curl in a shell with `$HOSTIFY_API_KEY`, `$ASSISTANT`, `$CONVERSATION`, and `$REQUEST` set. Health endpoints need no key. Keep secrets out of shell history and logs.

```sh
curl http://127.0.0.1:18434/healthz
curl http://127.0.0.1:18434/readyz
curl -H "Authorization: Bearer $HOSTIFY_API_KEY" http://127.0.0.1:18434/v1/assistants
curl -X POST -H "Authorization: Bearer $HOSTIFY_API_KEY" -H 'Content-Type: application/json' -d "{\"assistantId\":\"$ASSISTANT\",\"externalId\":\"customer-label\"}" http://127.0.0.1:18434/v1/conversations
curl -H "Authorization: Bearer $HOSTIFY_API_KEY" "http://127.0.0.1:18434/v1/conversations/$CONVERSATION"
curl -X POST -H "Authorization: Bearer $HOSTIFY_API_KEY" -H 'Content-Type: application/json' -d '{"content":"Hello"}' "http://127.0.0.1:18434/v1/conversations/$CONVERSATION/messages"
curl -N -X POST -H "Authorization: Bearer $HOSTIFY_API_KEY" -H 'Content-Type: application/json' -d '{"content":"Hello","stream":true}' "http://127.0.0.1:18434/v1/conversations/$CONVERSATION/messages"
curl -X POST -H "Authorization: Bearer $HOSTIFY_API_KEY" "http://127.0.0.1:18434/v1/requests/$REQUEST/cancel"
curl -X POST -H "Authorization: Bearer $HOSTIFY_API_KEY" -H 'Content-Type: application/json' -d "{\"model\":\"assistant:$ASSISTANT\",\"messages\":[{\"role\":\"user\",\"content\":\"Hello\"}]}" http://127.0.0.1:18434/v1/chat/completions
```

Shapes (illustrative values): health `{"status":"ok"}`; readiness `{"status":"ready"}` or `{"status":"not_ready"}`; assistants `{"data":[{"id":"a","name":"Support","description":"Help","publishedVersion":1}]}`; created conversation `{"id":"c","assistantId":"a","externalId":"customer-label","createdAt":"..."}`; conversation `{"id":"c","assistantId":"a","externalId":"customer-label","messages":[{"id":"m","role":"user","content":"Hello","status":"complete","createdAt":"..."}]}`; cancellation `{"cancelled":true}`.

A native reply and `done` event have `requestId`, `conversationId`, `messageId`, `assistantId`, `assistantVersion`, `model`, `status`, `content`, `result` (with `kind`: `answer`, `fallback` or `handoff`), `evidence`, `references`, and optional `usage`. References contain `label`, `sourceName`, `revisionNumber`, `page`, `heading`, `lineStart`, `lineEnd`, `excerpt`, `cited`, `deleted`, and `stale`. Native SSE events are `start` (`requestId`, `conversationId`, `assistantVersion`), `delta` (`text`), `done` (reply), and `error` (error envelope). Headers wait for first text or final result: failures before text return an HTTP error; later failures are stream errors. Until the first event or `X-Request-Id` header reaches the client, cancel a waiting request by disconnecting.

Example reply, captured from a real run against `qwen2.5:0.5b` with a one-page test policy (IDs shortened):

```json
{"assistantId":"14fe71a4","assistantVersion":1,"content":"14 days","conversationId":"d5e8f346","evidence":"matched","messageId":"83db3460","model":"qwen2.5:0.5b","references":[{"cited":false,"deleted":false,"excerpt":"# Returns\n\nNorthwind accepts refund requests within 14 days of delivery.","heading":"Returns","label":"S1","lineEnd":3,"lineStart":1,"page":null,"revisionNumber":1,"sourceName":"policy.md","stale":false}],"requestId":"req_16baf370","result":{"kind":"answer"},"status":"complete","usage":{"evalCount":4,"promptEvalCount":420}}
```

`references` lists what was retrieved. `cited` is true only when the reply really cited that passage; this small model did not. With nothing relevant in a sources-only assistant, the model is not called and the same run returned `"evidence":"none"` and `"result":{"kind":"handoff","reason":"unknown answer","handoff":{"reason":"unknown answer","summary":""}}`.

Compatible replies have `id`, `object: "chat.completion"`, `created`, `model`, `choices` containing `message` and `finish_reason`, and `x_hostify` containing the Hostify result, evidence, references and request ID; usage appears when reported. Streaming uses `chat.completion.chunk` data and ends with `[DONE]` only on completion. A mid-stream error is an error object and closes without `[DONE]`. Accepted fields and roles are limited; see `docs/AI_COORDINATION.md`.

Errors use `{"error":{"code":"...","message":"...","type":"...","requestId":"..."}}` and `X-Request-Id`.

| Code | HTTP | Caller action |
|---|---:|---|
| invalid_host | 421 | Use the loopback host and port. |
| origin_not_allowed | 403 | Configure the origin or call from the backend. |
| invalid_api_key | 401 | Replace or rotate the key. |
| assistant_not_permitted, model_not_permitted | 403 | Correct the key scope. An invalid model prefix returns 400. |
| not_found, assistant_unavailable, model_missing | 404 | Check the ID, published assistant or installed model. |
| method_not_allowed | 405 | Use the `Allow` method. |
| invalid_json, invalid_input, input_too_large, context_overflow, unsupported_field | 400 | Correct or shorten the request. |
| request_timeout | 408 | Send the body promptly and retry. |
| body_too_large | 413 | Reduce the body. |
| unsupported_media_type | 415 | Send JSON with the appropriate content type. |
| rate_limited, key_busy | 429 | Back off; honor `Retry-After` when present. |
| disabled, queue_full, runtime_offline, insufficient_memory, model_load_failed | 503 | Retry later or ask the operator to restore capacity/runtime. |
| timeout | 504 | Retry or reduce the work. |
| internal | 500 | Report the request ID to the operator. |
| stream_stalled | stream event | Reconnect and consume output promptly. |

The gateway limits request bodies to 1 MiB, header/body reads to 10 seconds, and connections to 64. Key rate and concurrency and the global scheduler impose further limits.
