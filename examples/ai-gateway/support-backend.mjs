// Sample customer-support backend for the Hostify AI gateway. Node 20 or newer, no packages.
//
//   HOSTIFY_API_KEY=...       required, a key scoped to one assistant
//   HOSTIFY_ASSISTANT_ID=...  required
//   HOSTIFY_URL=...           default http://127.0.0.1:18434
//   HOSTIFY_TIMEOUT_MS=...    default 120000
//   PORT=...                  default 3900, 0 picks a free port
//
// The browser talks to this server. Only this server holds the key, so the key never reaches
// browser code, a URL or a log line. The conversation is chosen from the customer ID that this
// server has already authenticated. Hostify's externalId is a label, not authorization.
import { createServer } from 'node:http';

const { HOSTIFY_API_KEY: key, HOSTIFY_ASSISTANT_ID: assistantId } = process.env;
const hostify = process.env.HOSTIFY_URL ?? 'http://127.0.0.1:18434';
const timeoutMs = Number(process.env.HOSTIFY_TIMEOUT_MS ?? 120_000);
if (!key || !assistantId) {
  console.error('Set HOSTIFY_API_KEY and HOSTIFY_ASSISTANT_ID.');
  process.exit(1);
}

/** Customer ID to Hostify conversation. A real backend would store this in its own database. */
const conversations = new Map();
/** Waiting for a person. Hostify does not notify anyone, so the handoff is this backend's job. */
const handoffs = [];

class Unavailable extends Error {
  constructor(status, body) {
    super(body.status);
    Object.assign(this, { httpStatus: status, body });
  }
}

/** Turns every gateway outcome into something a customer can be told. */
async function callHostify(path, body) {
  let response;
  try {
    response = await fetch(`${hostify}${path}`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${key}`, 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(timeoutMs),
    });
  } catch (error) {
    if (error.name === 'TimeoutError') {
      throw new Unavailable(504, { status: 'timeout', message: 'The assistant took too long. Please try again.' });
    }
    throw new Unavailable(503, { status: 'unavailable', message: 'The assistant is not available right now.' });
  }
  const data = await response.json();
  if (response.ok) return data;
  const code = data.error?.code ?? 'unknown';
  const requestId = data.error?.requestId;
  if (response.status === 429 || code === 'queue_full') {
    const retryAfter = Number(response.headers.get('retry-after') ?? 1);
    throw new Unavailable(503, { status: 'busy', retryAfter, message: 'The assistant is busy. Please try again shortly.' });
  }
  if (response.status === 504) {
    throw new Unavailable(504, { status: 'timeout', message: 'The assistant took too long. Please try again.' });
  }
  // A wrong key, a removed assistant or a missing model needs the operator, not the customer.
  console.error(`Hostify refused a request: ${code} (${requestId})`);
  throw new Unavailable(503, { status: 'unavailable', message: 'The assistant is not available right now.' });
}

async function reply(customerId, message) {
  let conversationId = conversations.get(customerId);
  if (!conversationId) {
    const created = await callHostify('/v1/conversations', { assistantId, externalId: customerId });
    conversationId = created.id;
    conversations.set(customerId, conversationId);
  }
  const answer = await callHostify(`/v1/conversations/${conversationId}/messages`, { content: message });
  const kind = answer.result?.kind ?? 'answer';
  if (kind === 'handoff') {
    handoffs.push({ customerId, reason: answer.result.reason ?? null, requestId: answer.requestId });
  }
  return {
    status: answer.status,
    kind,
    reply: answer.content,
    // Only passages the reply cited, with no internal IDs.
    sources: answer.references.filter(item => item.cited).map(({ label, sourceName, page, heading }) => ({ label, sourceName, page, heading })),
    evidence: answer.evidence,
    waitingForPerson: kind === 'handoff',
  };
}

const page = `<!doctype html><meta charset="utf-8"><title>Support</title>
<input id="m" aria-label="Your question" dir="auto"><button id="s">Send</button><pre id="o" dir="auto"></pre>
<script>document.getElementById('s').onclick=async()=>{
const r=await fetch('/support/demo-customer/messages',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({message:document.getElementById('m').value})});
document.getElementById('o').textContent=JSON.stringify(await r.json(),null,2)}</script>`;

const send = (res, status, body) => {
  res.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8' });
  res.end(JSON.stringify(body));
};

const server = createServer(async (req, res) => {
  if (req.method === 'GET' && req.url === '/') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    return res.end(page);
  }
  if (req.method === 'GET' && req.url === '/handoffs') return send(res, 200, handoffs);
  const route = req.url.match(/^\/support\/([\w-]{1,64})\/messages$/);
  if (req.method !== 'POST' || !route) return send(res, 404, { status: 'not_found' });
  let raw = '';
  for await (const chunk of req) {
    raw += chunk;
    if (raw.length > 64 * 1024) return send(res, 413, { status: 'too_large' });
  }
  let message;
  try {
    message = JSON.parse(raw).message;
  } catch {
    message = undefined;
  }
  if (typeof message !== 'string' || !message.trim()) return send(res, 400, { status: 'invalid', message: 'Send a message.' });
  try {
    send(res, 200, await reply(route[1], message));
  } catch (error) {
    if (error instanceof Unavailable) return send(res, error.httpStatus, error.body);
    console.error('Unexpected failure:', error.name);
    send(res, 500, { status: 'error', message: 'Something went wrong.' });
  }
});

server.listen(Number(process.env.PORT ?? 3900), '127.0.0.1', () => {
  console.log(`listening ${server.address().port}`);
});
