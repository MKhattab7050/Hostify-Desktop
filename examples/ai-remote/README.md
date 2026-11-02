# Remote AI backend client

This Node 20+ example uses the existing M4 `/v1` API through an explicitly approved HTTPS remote origin. It does not enable remote access, create DNS, or configure a tunnel. Do not run it until remote activation has been approved and verified. No live request was run while writing this example.

Set `HOSTIFY_REMOTE_URL` to the approved origin (for example `https://ai.example.com`), `HOSTIFY_API_KEY` to a key scoped to a published assistant, and `HOSTIFY_ASSISTANT_ID` to that assistant's ID. Then run:

```powershell
node examples/ai-remote/client.mjs 'What is your returns policy?'
```

Keep the key on your backend, never in public JavaScript, a URL, or a mobile binary. The example starts a new conversation each run. In a real customer-support backend, authenticate the customer yourself, store the returned conversation ID server-side against that customer, and authorize every lookup. An external customer label is not authentication. Browser chat sessions and API-key conversations are intentionally separate.

The client refuses redirects, uses a bounded timeout, and does not automatically retry a message that may already have completed. It reports errors without logging response bodies or credentials. A handoff result does not notify an employee; integrate your own queue. Use `examples/ai-gateway/` for the full local API contract and streaming examples. The host must remain powered on and online. A tunnel does not make the local model more capable or reliable.
