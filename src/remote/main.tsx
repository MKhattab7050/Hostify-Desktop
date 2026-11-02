import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { createRoot } from 'react-dom/client';
import { ArrowLeft, Copy, LogOut, MessageSquarePlus, MonitorSmartphone, RefreshCw, Send, Square } from 'lucide-react';
import { SafeMarkdown } from '../ai/markdown';
import { api, clearSession, readEvents, type ApiError, type Assistant, type Conversation, type Message, type Passage, type Session, type Summary } from './api';
import './remote.css';

type Pending = { content: string; clientMessageId: string; regenerateMessageId?: string };
const lost = 'Connection lost. Your reply may still be generating.';
function errorText(error: ApiError): string {
  const wait = error.retryAfter != null ? ` Try again in ${Math.max(1, Math.ceil(error.retryAfter))} seconds.` : ' Please try again later.';
  switch (error.code) {
    case 'invalid_credentials': return 'That password is not correct.';
    case 'login_limited': return `Too many sign-in attempts.${wait}`;
    case 'login_busy': return `Sign-in is busy.${wait}`;
    case 'conversation_busy': return 'Another device is generating a reply in this conversation.';
    case 'queue_full': return `The host is busy.${wait}`;
    case 'session_busy': return `This device has too many replies in progress.${wait}`;
    case 'too_many_requests': return `Too many requests.${wait}`;
    case 'runtime_offline': return 'The model is not running on the host.';
    case 'not_permitted': return 'This assistant or action is not permitted by the host.';
    case 'csrf_failed': return 'The session could not be verified. Reload the page and sign in again.';
    case 'remote_disabled': return 'Remote access is disabled on the host.';
    case 'model_missing': return 'The selected model is not installed on the host.';
    case 'network': return 'The host cannot be reached. It may be off or offline.';
    default: return 'Something went wrong. Please try again.';
  }
}
function References({ message }: { message: Message }) {
  const retrieval = message.retrieval;
  const passages: Passage[] = retrieval?.passages ?? message.references ?? [];
  if (!retrieval && !message.references) return null;
  return <section className="references" aria-label="References"><strong>References (keyword search)</strong>
    {(retrieval?.evidence ?? message.evidence) === 'none' && <p>No matching passages were found in this assistant's sources.</p>}
    {(retrieval?.evidence ?? message.evidence) === 'weak' && <p>Only a few words matched these passages. They may not answer the question.</p>}
    {passages.map(p => <details key={p.label}><summary dir="auto">[{p.label}] {p.sourceName} · Revision {p.revisionNumber}{p.page != null ? ` · Page ${p.page}` : ''}{p.heading ? ` · ${p.heading}` : ''} · {p.cited ? 'Cited in answer' : 'Supplied only'}</summary><p dir="auto">{p.deleted ? 'This source was deleted, so its excerpt was removed.' : p.excerpt}</p>{p.stale && !p.deleted && <p>The source has been updated since this reply.</p>}</details>)}
    {!!retrieval?.omittedPassages && <p>{retrieval.omittedPassages} more matching passages did not fit in the model's context.</p>}
    {!!retrieval?.unavailableSources?.length && <p>Some sources were unavailable and were skipped.</p>}
    {!!retrieval?.invalidCitations?.length && <p>Some citations do not match the passages provided.</p>}
    {!!passages.length && <p>References show what the model was given. They do not prove the answer is correct.</p>}
  </section>;
}
function App() {
  const [signedIn, setSignedIn] = useState<boolean | null>(null); const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false); const [notice, setNotice] = useState('');
  const [list, setList] = useState<Summary[]>([]); const [assistants, setAssistants] = useState<Assistant[]>([]); const [query, setQuery] = useState('');
  const [conversation, setConversation] = useState<Conversation | null>(null); const [page, setPage] = useState<'list' | 'chat' | 'devices' | 'new'>('list');
  const [devices, setDevices] = useState<Session[]>([]); const [draft, setDraft] = useState(''); const [sending, setSending] = useState(false);
  const [requestId, setRequestId] = useState<string | null>(null); const [pending, setPending] = useState<Pending | null>(null); const [streamText, setStreamText] = useState('');
  const [loading, setLoading] = useState(false); const [results, setResults] = useState<Record<string, string>>({}); const current = useRef<string | null>(null); const pollVersion = useRef(0); const activeStream = useRef<AbortController | null>(null);
  const leaveStream = useCallback(() => { pollVersion.current++; activeStream.current?.abort(); activeStream.current = null; setSending(false); setRequestId(null); }, []);
  const handleError = useCallback((e: unknown) => { const err = e as ApiError; if (err.code === 'session_required') { clearSession(); leaveStream(); current.current = null; setSignedIn(false); setConversation(null); setList([]); setDraft(''); setPending(null); setStreamText(''); setResults({}); setPage('list'); setNotice('Your session has ended. Please sign in again.'); } else setNotice(errorText(err)); }, [leaveStream]);
  const refreshList = useCallback(async (q: string) => { try { setList(await api.conversations(q)); } catch (e) { handleError(e); } }, [handleError]);
  const loadConversation = useCallback(async (id: string) => { const value = await api.conversation(id); if (current.current === id) { setConversation(value); setRequestId(value.activeRequestId ?? null); } return value; }, []);
  useEffect(() => { api.session().then(() => setSignedIn(true)).catch(e => { if ((e as ApiError).code !== 'session_required') handleError(e); setSignedIn(false); }); }, [handleError]);
  useEffect(() => { if (!signedIn) return; const timer = window.setTimeout(() => void refreshList(query), 250); return () => clearTimeout(timer); }, [signedIn, query, refreshList]);
  useEffect(() => {
    if (!signedIn || page !== 'chat' || sending || !conversation?.id) return;
    const id = conversation.id;
    const refresh = () => { if (!document.hidden && current.current === id) void loadConversation(id).catch(handleError); };
    const timer = window.setInterval(refresh, 5000);
    window.addEventListener('focus', refresh);
    return () => { window.clearInterval(timer); window.removeEventListener('focus', refresh); };
  }, [signedIn, page, sending, conversation?.id, loadConversation, handleError]);
  useEffect(() => () => { pollVersion.current++; activeStream.current?.abort(); }, []);
  async function login(e: FormEvent) { e.preventDefault(); setBusy(true); setNotice(''); try { await api.login(password); setPassword(''); setSignedIn(true); } catch (err) { handleError(err); } finally { setBusy(false); } }
  async function openConversation(id: string) { leaveStream(); current.current = id; setPage('chat'); setConversation(null); setNotice(''); setPending(null); setStreamText(''); setLoading(true); try { const value = await loadConversation(id); if (current.current !== id) return; if (value.activeRequestId || value.messages[value.messages.length - 1]?.status === 'streaming') { setSending(true); void recover(id, pollVersion.current); } } catch (e) { handleError(e); } finally { setLoading(false); } }
  async function openNew() { leaveStream(); setPage('new'); setNotice(''); setLoading(true); try { setAssistants(await api.assistants()); } catch (e) { handleError(e); } finally { setLoading(false); } }
  async function create(assistantId?: string) { setBusy(true); setNotice(''); try { const value = await api.create(assistantId); await refreshList(query); await openConversation(value.id); } catch (e) { handleError(e); } finally { setBusy(false); } }
  async function openDevices() { leaveStream(); setPage('devices'); setNotice(''); setLoading(true); try { setDevices(await api.sessions()); } catch (e) { handleError(e); } finally { setLoading(false); } }
  async function logout(all = false) { setBusy(true); try { if (all) await api.revokeAll(); else await api.logout(); clearSession(); leaveStream(); current.current = null; setSignedIn(false); setConversation(null); setList([]); setDraft(''); setPending(null); setStreamText(''); setResults({}); setPage('list'); setNotice(all ? 'Signed out everywhere.' : 'Signed out.'); } catch (e) { handleError(e); } finally { setBusy(false); } }
  async function revoke(device: Session) { setBusy(true); try { await api.revoke(device.id); if (device.current) { clearSession(); leaveStream(); current.current = null; setSignedIn(false); setConversation(null); setList([]); setDraft(''); setPending(null); setStreamText(''); setResults({}); setPage('list'); setNotice('Signed out.'); } else setDevices(await api.sessions()); } catch (e) { handleError(e); } finally { setBusy(false); } }
  async function recover(id: string, version: number) {
    setNotice(lost); const deadline = Date.now() + 300000;
    while (Date.now() < deadline && version === pollVersion.current) {
      await new Promise(resolve => window.setTimeout(resolve, 2000)); if (version !== pollVersion.current) return;
      try { const value = await loadConversation(id); const last = value.messages[value.messages.length - 1]; if (!value.activeRequestId && last?.status !== 'streaming') { setNotice(''); setPending(null); setStreamText(''); setSending(false); void refreshList(query); return; } }
      catch (e) { if ((e as ApiError).code === 'session_required') { handleError(e); setSending(false); return; } }
    }
    if (version === pollVersion.current) { setSending(false); setNotice('The reply could not be confirmed. Refresh the conversation before retrying.'); }
  }
  async function send(body: Pending) {
    if (!conversation || sending) return; const id = conversation.id; const version = ++pollVersion.current; setSending(true); setRequestId(null); setNotice(''); setPending(body); setStreamText('');
    try {
      const controller = new AbortController(); activeStream.current = controller;
      const response = await api.send(id, body, controller.signal);
      if (version !== pollVersion.current) { controller.abort(); return; }
      if (response.headers.get('content-type')?.includes('application/json')) { const result = await response.json() as { duplicate?: boolean }; if (result.duplicate) { const value = await loadConversation(id); setStreamText(''); if (value.messages[value.messages.length - 1]?.status === 'streaming') { await recover(id, version); return; } setPending(null); setSending(false); return; } }
      let failed = ''; const complete = await readEvents(response, (name, data) => { if (version !== pollVersion.current) return; if (name === 'start' && data.requestId) setRequestId(data.requestId); if (name === 'delta') setStreamText(text => text + (data.delta ?? data.text ?? data.content ?? '')); if (name === 'done' && data.result?.kind && data.messageId) setResults(previous => ({ ...previous, [data.messageId!]: data.result!.kind })); if (name === 'done' && data.error) failed = data.error.message; if (name === 'error') setNotice(lost); });
      if (version !== pollVersion.current) return;
      if (!complete) { await recover(id, version); return; }
      await loadConversation(id); setPending(null); setStreamText(''); setSending(false); setNotice(failed); void refreshList(query);
    } catch (e) {
      if (version !== pollVersion.current) return;
      const err = e as ApiError;
      if (err.code === 'network' || !err.code) { await recover(id, version); return; }
      setSending(false); handleError(e); if (err.code === 'conversation_busy') { try { await loadConversation(id); } catch (failure) { handleError(failure); } } else if (!['queue_full', 'session_busy', 'too_many_requests'].includes(err.code)) setPending(null);
    }
  }
  function submit(e: FormEvent) { e.preventDefault(); const content = draft.trim(); if (!content || !conversation?.canSend || sending) return; setDraft(''); void send({ content, clientMessageId: crypto.randomUUID() }); }
  async function stop() { if (!requestId) return; try { await api.cancel(requestId); } catch (e) { handleError(e); } }
  const lastAssistant = conversation?.messages.filter(m => m.role === 'assistant').slice(-1)[0];
  if (signedIn === null) return <main className="center"><p role="status">Loading Hostify Chat…</p></main>;
  if (!signedIn) return <main className="center"><section className="login"><div className="brand"><span className="mark">H</span><span>Hostify <small>Chat</small></span></div><h1>Sign in</h1><p>Connect to your host's assistant conversations.</p><form onSubmit={login}><label htmlFor="password">Password</label><input id="password" type="password" autoComplete="current-password" required value={password} onChange={e => setPassword(e.target.value)} /><button className="primary" disabled={busy}>{busy ? 'Signing in…' : 'Sign in'}</button></form>{notice && <p className="notice" role="alert">{notice}</p>}<p className="hint">Repeated sign-in attempts can temporarily prevent new sign-ins.</p></section></main>;
  return <main className={`app ${page === 'chat' ? 'show-chat' : ''}`}><aside className="sidebar"><header className="side-head"><div className="brand"><span className="mark">H</span><span>Hostify <small>Chat</small></span></div><button className="icon" aria-label="New conversation" onClick={() => void openNew()}><MessageSquarePlus size={20}/></button></header><div className="side-body"><h1>Conversations</h1><label className="sr-only" htmlFor="search">Search conversations</label><input id="search" type="search" placeholder="Search conversations" value={query} onChange={e => setQuery(e.target.value)} /><div className="conversation-list">{list.length === 0 ? <p className="muted">{query ? 'No conversations match your search.' : 'No conversations yet. Start one to begin.'}</p> : list.map(item => <button className={`conversation-item ${conversation?.id === item.id && page === 'chat' ? 'selected' : ''}`} key={item.id} onClick={() => void openConversation(item.id)}><span dir="auto">{item.title || 'New conversation'}</span><small>{item.updatedAt ? new Date(item.updatedAt).toLocaleDateString() : ''}</small></button>)}</div></div><footer className="side-footer"><button className="text-button" onClick={() => void openDevices()}><MonitorSmartphone size={18}/> Signed-in devices</button><button className="icon" aria-label="Log out" onClick={() => void logout()}><LogOut size={19}/></button></footer></aside>
  <section className={`workspace ${page !== 'list' ? 'visible' : ''}`}><header className="workspace-head"><button className="icon back" aria-label="Back to conversations" onClick={() => { setPage('list'); leaveStream(); }}><ArrowLeft size={20}/></button><div><span className="eyebrow">HOSTIFY CHAT</span><h2 dir="auto">{page === 'chat' ? conversation?.title || 'Conversation' : page === 'devices' ? 'Signed-in devices' : page === 'new' ? 'New conversation' : 'Your conversations'}</h2></div></header>
  {notice && <div className="banner" role="status">{notice}{pending && !sending && <button onClick={() => void send(pending)}>Retry message</button>}</div>}
  {page === 'list' && <div className="empty"><h2>Pick up where you left off</h2><p>Choose a conversation or start a new one.</p><button className="primary" onClick={() => void openNew()}>New conversation</button></div>}
  {page === 'new' && <div className="content"><h2>Choose an assistant</h2><p className="muted">Choose how you want to start this conversation.</p>{loading ? <p>Loading assistants…</p> : <div className="choices">{assistants.map(a => <button key={a.id} disabled={busy} onClick={() => void create(a.id)}><strong dir="auto">{a.name}</strong><span dir="auto">{a.description || 'Start a conversation with this assistant.'}</span></button>)}<button disabled={busy} onClick={() => void create()}><strong>Plain chat</strong><span>Start without an assistant, if allowed by the host.</span></button></div>}</div>}
  {page === 'devices' && <div className="content"><p className="muted">Manage devices signed in to this host.</p>{loading ? <p>Loading devices…</p> : devices.length === 0 ? <p>No signed-in devices found.</p> : <div className="devices">{devices.map(device => <div className="device" key={device.id}><div><strong dir="auto">{device.deviceLabel}</strong>{device.current && <span className="badge">This device</span>}<p>Last active {device.lastSeenAt ? new Date(device.lastSeenAt).toLocaleString() : 'unknown'}</p></div><button disabled={busy} onClick={() => void revoke(device)}>Sign out</button></div>)}</div>}<button className="danger" disabled={busy} onClick={() => void logout(true)}>Sign out everywhere</button></div>}
  {page === 'chat' && <><div className="messages" aria-live="polite">{loading ? <p>Loading conversation…</p> : !conversation ? <p>Could not load this conversation. Choose it again to retry.</p> : <>{conversation.truncated && <p className="system-note">Older messages are on the host.</p>}{conversation.messages.length === 0 && !sending && <div className="empty compact"><h2>Start the conversation</h2><p>Write a message below to begin.</p></div>}{conversation.messages.map(message => <article className={`message ${message.role}`} key={message.id}><div className="message-label">{message.role === 'user' ? 'You' : 'Assistant'} {message.status !== 'complete' && <span>· {message.status}</span>}</div><div dir="auto">{message.role === 'assistant' ? <SafeMarkdown text={message.content}/> : <p className="user-text">{message.content}</p>}</div>{(message.result?.kind ?? results[message.id]) === 'fallback' && <p className="result-label">Fallback response</p>}{(message.result?.kind ?? results[message.id]) === 'handoff' && <p className="result-label">Handoff · This does not notify anyone.</p>}{message.role === 'assistant' && <><References message={message}/><div className="message-actions"><button onClick={() => void navigator.clipboard.writeText(message.content)}><Copy size={16}/> Copy</button>{lastAssistant?.id === message.id && <button disabled={sending || !conversation.canSend} onClick={() => void send({ content: '', clientMessageId: crypto.randomUUID(), regenerateMessageId: message.id })}><RefreshCw size={16}/> Regenerate</button>}</div></>}</article>)}{sending && streamText && <article className="message assistant"><div className="message-label">Assistant · generating</div><div dir="auto"><SafeMarkdown text={streamText}/></div></article>}</>}</div><form className="composer" onSubmit={submit}>{conversation && !conversation.canSend && <p className="system-note">This conversation is read-only. {conversation.sendBlockedReason ? 'The assistant is unavailable or no longer permitted.' : 'Sending is unavailable.'}</p>}<div className="compose-box"><label className="sr-only" htmlFor="message">Message</label><textarea id="message" dir="auto" placeholder="Write a message…" value={draft} onChange={e => setDraft(e.target.value)} disabled={!conversation?.canSend || sending} rows={2}/>{sending ? <button type="button" className="send-button" onClick={() => void stop()} disabled={!requestId} aria-label="Stop generating"><Square size={18}/></button> : <button type="submit" className="send-button" disabled={!conversation?.canSend || !draft.trim()} aria-label="Send message"><Send size={19}/></button>}</div><p className="composer-hint">Replies are generated on your host.</p></form></>}
  </section></main>;
}

createRoot(document.getElementById('root')!).render(<App/>);
