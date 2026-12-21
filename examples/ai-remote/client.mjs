// Node 20+. Backend-only client; never ship HOSTIFY_API_KEY to a browser.
const base = new URL(process.env.HOSTIFY_REMOTE_URL ?? '');
if (base.protocol !== 'https:' || base.username || base.password || base.search || base.hash || base.pathname !== '/') {
  throw new Error('HOSTIFY_REMOTE_URL must be an approved HTTPS origin, without credentials, a path, or query.');
}
const key = process.env.HOSTIFY_API_KEY;
const assistantId = process.env.HOSTIFY_ASSISTANT_ID;
if (!key || !assistantId) throw new Error('Set HOSTIFY_API_KEY and HOSTIFY_ASSISTANT_ID on the backend.');
const question = process.argv[2] ?? 'What information can you help with?';

async function call(path, body) {
  const response = await fetch(new URL(path, base), {
    method: body === undefined ? 'GET' : 'POST',
    redirect: 'error', // Never forward credentials through an unexpected redirect.
    signal: AbortSignal.timeout(120_000),
    headers: { Authorization: `Bearer ${key}`, ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const value = await response.json();
  if (!response.ok) {
    // Log codes and request identifiers, not response bodies, keys or customer text.
    throw new Error(`Hostify request failed: ${response.status} ${value.error?.code ?? 'unknown'}; request=${response.headers.get('x-request-id') ?? 'unknown'}`);
  }
  return value;
}

try {
  const conversation = await call('/v1/conversations', { assistantId });
  const reply = await call(`/v1/conversations/${encodeURIComponent(conversation.id)}/messages`, { content: question, stream: false });
  console.log(reply.content);
  if (reply.result?.kind === 'handoff') console.error('Human handoff requested. Your backend must arrange it; no person was notified.');
  else if (reply.result?.kind === 'fallback') console.error('The assistant could not provide a supported answer.');
} catch (error) {
  if (error instanceof Error && ['TimeoutError', 'AbortError'].includes(error.name)) console.error('The request timed out. Do not automatically replay a possibly completed message.');
  else if (error instanceof TypeError) console.error('The host could not be reached or the response was invalid. Check host availability and TLS.');
  else console.error(error instanceof Error ? error.message : 'The request failed.');
  process.exitCode = 1;
}
