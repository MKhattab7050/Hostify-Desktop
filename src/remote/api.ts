export interface ApiError { code: string; message: string; retryAfter?: number }
export interface Session { id: string; deviceLabel: string; createdAt: string; lastSeenAt: string; expiresAt: string; current?: boolean }
export interface Assistant { id: string; name: string; description: string; publishedVersion: number }
export interface Summary { id: string; title: string; updatedAt: string }
export interface Passage { label: string; sourceName: string; revisionNumber: number; page?: number; heading?: string; lineStart?: number; lineEnd?: number; excerpt?: string; cited: boolean; deleted?: boolean; stale?: boolean }
export interface Retrieval { evidence: string; passages: Passage[]; omittedPassages?: number; unavailableSources?: { name?: string }[]; invalidCitations?: string[] }
export interface Message { id: string; role: 'user' | 'assistant'; content: string; status: string; retrieval?: Retrieval; references?: Passage[]; evidence?: string; result?: { kind: string }; requestId?: string }
export interface Conversation { id: string; title: string; messages: Message[]; truncated?: boolean; canSend: boolean; sendBlockedReason?: string; activeRequestId?: string | null }
export interface StreamEvent { requestId?: string; messageId?: string; content?: string; delta?: string; text?: string; result?: { kind: string }; error?: { code: string; message: string } }
let csrf = '';
export function clearSession() { csrf = ''; }
async function request(path: string, body?: object, signal?: AbortSignal): Promise<Response> {
  let response: Response;
  try { response = await fetch(path, body === undefined ? { credentials: 'same-origin', signal } : { method: 'POST', credentials: 'same-origin', signal, headers: { 'Content-Type': 'application/json', 'X-Hostify-CSRF': csrf }, body: JSON.stringify(body) }); }
  catch { throw { code: 'network', message: 'The host cannot be reached. It may be off or offline.' } satisfies ApiError; }
  if (!response.ok) {
    let value: { error?: { code?: string; message?: string; retryAfter?: number }; code?: string; message?: string; retryAfter?: number } = {};
    try { value = await response.json(); } catch { /* Use the status if there is no envelope. */ }
    const error = value.error ?? value;
    const header = response.headers.get('Retry-After');
    throw { code: error.code ?? (response.status === 401 ? 'session_required' : 'unknown'), message: error.message ?? 'Something went wrong.', retryAfter: error.retryAfter ?? (header && Number.isFinite(Number(header)) ? Number(header) : undefined) } satisfies ApiError;
  }
  return response;
}
async function get<T>(path: string): Promise<T> { return (await request(path)).json() as Promise<T>; }
async function post<T>(path: string, body: object = {}): Promise<T> { return (await request(path, body)).json() as Promise<T>; }
function list<T>(value: T[] | { data?: T[]; sessions?: T[]; conversations?: T[]; assistants?: T[] }): T[] { return Array.isArray(value) ? value : value.data ?? value.sessions ?? value.conversations ?? value.assistants ?? []; }
export const api = {
  async session() { const value = await get<{ csrfToken: string; session: Session }>('/web/api/session'); csrf = value.csrfToken; return value; },
  async login(password: string) { const value = await post<{ csrfToken: string; session: Session }>('/web/api/login', { password }); csrf = value.csrfToken; return value; },
  async logout() { await post('/web/api/logout'); clearSession(); },
  async sessions() { return list(await get<Session[] | { data?: Session[]; sessions?: Session[] }>('/web/api/sessions')); },
  revoke(id: string) { return post(`/web/api/sessions/${encodeURIComponent(id)}/revoke`); },
  revokeAll() { return post('/web/api/sessions/revoke-all'); },
  async assistants() { return list(await get<Assistant[] | { data?: Assistant[]; assistants?: Assistant[] }>('/web/api/assistants')); },
  async conversations(query: string) { return list(await get<Summary[] | { data?: Summary[]; conversations?: Summary[] }>(`/web/api/conversations?query=${encodeURIComponent(query)}&limit=100`)); },
  create(assistantId?: string) { return post<Conversation>('/web/api/conversations', assistantId ? { assistantId } : {}); },
  conversation(id: string) { return get<Conversation>(`/web/api/conversations/${encodeURIComponent(id)}`); },
  cancel(id: string) { return post(`/web/api/requests/${encodeURIComponent(id)}/cancel`); },
  send(id: string, body: { content: string; clientMessageId: string; regenerateMessageId?: string }, signal?: AbortSignal) { return request(`/web/api/conversations/${encodeURIComponent(id)}/messages`, body, signal); },
};
export async function readEvents(response: Response, onEvent: (name: string, data: StreamEvent) => void): Promise<boolean> {
  if (!response.body) return false;
  const reader = response.body.getReader(); const decoder = new TextDecoder(); let buffer = ''; let done = false;
  const dispatch = (block: string) => {
    let name = 'message'; const data: string[] = [];
    for (const line of block.split(/\r?\n/)) { if (line.startsWith('event:')) name = line.slice(6).trim(); else if (line.startsWith('data:')) data.push(line.slice(5).trimStart()); }
    if (!data.length) return;
    let parsed: StreamEvent;
    try { parsed = JSON.parse(data.join('\n')) as StreamEvent; } catch { return; }
    onEvent(name, parsed); if (name === 'done') done = true;
  };
  try { while (true) { const chunk = await reader.read(); buffer += decoder.decode(chunk.value, { stream: !chunk.done }); if (buffer.length > 1048576) { await reader.cancel(); return false; } const blocks = buffer.split(/\r?\n\r?\n/); buffer = blocks.pop() ?? ''; blocks.forEach(dispatch); if (chunk.done) break; } if (buffer.trim()) dispatch(buffer); } finally { reader.releaseLock(); }
  return done;
}
