import { mockAssistant, mockPublishedSources, stopMockAssistant } from './mockAssistants';
import { mockGateway } from './mockGateway';
import { mockKnowledge, mockRetrieve } from './mockKnowledge';
import { mockRemote } from './mockRemote';
import catalogData from './catalog.json' with { type: 'json' };
import type { Settings, Status, Hardware, CatalogModel, Models, Conversation, Op, ChatEvent } from './types';
const mode = new URLSearchParams(typeof location === 'undefined' ? '' : location.search).get('ai');
const ready = mode === 'ready' || mode === 'partial';
const now = () => new Date().toISOString();
let settings: Settings = { enabled: true, baseUrl: 'http://127.0.0.1:11434', maxConcurrent: 1, queueMax: 4, maxInputChars: 32000, maxOutputTokens: 2048, numCtx: 4096, requestTimeoutSec: 300, keepAlive: '5m', hostingPriority: true, contentLogging: false, conversationRetentionDays: null, logRetentionDays: 14 };
let installed = ready ? ['qwen2.5:0.5b'] : [] as string[];
let loaded: string[] = mode === 'ready' ? ['qwen2.5:0.5b'] : [];
type PreviewConversation = Conversation & {
    updatedAt: string;
    messageCount: number;
};
let conversations: PreviewConversation[] = [];
const listeners = new Map<string, Set<(data: never) => void>>();
const cancelled = new Set<string>();
function emit(event: string, data: unknown) { listeners.get(event)?.forEach(cb => cb(data as never)); }
export function mockListen<T>(event: string, cb: (data: T) => void) {
    const set = listeners.get(event) ?? new Set();
    set.add(cb as (data: never) => void);
    listeners.set(event, set);
    if (event === 'ai_op' && mode === 'ready')
        queueMicrotask(() => emit('ai_op', { opId: 'preview-download', kind: 'pull', model: 'qwen2.5:1.5b', state: 'running' } satisfies Op));
    return () => { set.delete(cb as (data: never) => void); };
}
const catalog: CatalogModel[] = catalogData.map(entry => ({
    ...entry,
    compatibility: { verdict: 'unknown', reasons: ['Hardware compatibility has not been measured.'] },
    installed: false,
}));
export async function mock<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    const id = String(args.id ?? '');
    const name = String(args.name ?? '');
    let result: unknown;
    if (mode === 'offline' && !['ai_settings_get', 'ai_settings_set'].includes(cmd))
        throw { code: 'runtime_offline', message: 'Preview runtime is offline.' };
    if (cmd.startsWith('ai_remote_')) return structuredClone(mockRemote(cmd, args)) as T;
    if (cmd.startsWith('ai_knowledge_')) return structuredClone(mockKnowledge(cmd, args, emit)) as T;
    if (cmd.startsWith('ai_gateway_') || cmd.startsWith('ai_api_') || cmd === 'ai_model_inspect' || cmd === 'ai_model_search') return structuredClone(mockGateway(cmd, args)) as T;
    if (cmd === 'ai_model_import') {
        const opId = crypto.randomUUID();
        setTimeout(() => {
            installed = [...new Set([...installed, name])];
            emit('ai_op', { opId, kind: 'import', model: name, state: 'done' } satisfies Op);
        }, 300);
        return { opId } as T;
    }
    if (cmd.startsWith('ai_assistant') || cmd.startsWith('ai_eval_')) return structuredClone(mockAssistant(cmd, args, emit, installed, settings.maxOutputTokens, settings.numCtx)) as T; 
    switch (cmd) {
        case 'ai_settings_get':
            result = settings;
            break;
        case 'ai_settings_set':
            settings = { ...settings, ...args };
            result = settings;
            break;
        case 'ai_status':
            result = { enabled: settings.enabled, runtime: { kind: 'ollama', ownership: ready ? 'external' : 'none', reachable: ready, baseUrl: settings.baseUrl }, queue: { running: 0, waiting: 0, maxConcurrent: settings.maxConcurrent, queueMax: settings.queueMax }, checkedAt: now() } satisfies Status;
            break;
        case 'ai_hardware':
            if (mode === 'partial')
                throw { code: 'internal', message: 'Hardware check unavailable in this preview.' };
            result = { os: 'Windows', arch: 'x64', ramTotalBytes: 16e9, ramAvailableBytes: 8e9, gpus: [], diskFreeBytes: 80e9, diskPath: 'C:', checkedAt: now(), notes: ['Preview values are sample data.'] } satisfies Hardware;
            break;
        case 'ai_catalog':
            result = catalog.map(x => ({ ...x, installed: installed.includes(x.id) }));
            break;
        case 'ai_models':
            result = { installed: installed.map(name => ({ name, modifiedAt: now(), capabilities: { declared: name.includes('embed') ? ['embedding'] : ['completion'], tested: {} } })), loaded: loaded.map(name => ({ name })), defaultModel: settings.defaultModel } satisfies Models;
            break;
        case 'ai_model_pull': {
            const opId = crypto.randomUUID();
            let n = 0;
            const tick = () => {
                if (cancelled.has(opId)) {
                    emit('ai_op', { opId, kind: 'pull', model: name, state: 'cancelled' } satisfies Op);
                    return;
                }
                n += 1;
                const done = n >= 10;
                if (done)
                    installed = [...new Set([...installed, name])];
                emit('ai_op', { opId, kind: 'pull', model: name, state: done ? 'done' : 'running' } satisfies Op);
                if (!done)
                    setTimeout(tick, 450);
            };
            setTimeout(tick, 300);
            result = { opId };
            break;
        }
        case 'ai_op_cancel':
            stopMockAssistant(String(args.opId));
            cancelled.add(String(args.opId));
            if (args.opId === 'preview-download')
                emit('ai_op', { opId: 'preview-download', kind: 'pull', model: 'qwen2.5:1.5b', state: 'cancelled' } satisfies Op);
            result = { cancelled: true };
            break;
        case 'ai_model_delete':
            installed = installed.filter(x => x !== name);
            loaded = loaded.filter(x => x !== name);
            result = { deleted: true };
            break;
        case 'ai_model_load':
            loaded = [...new Set([...loaded, name])];
            result = { ok: true };
            break;
        case 'ai_model_unload':
            loaded = loaded.filter(x => x !== name);
            result = { ok: true };
            break;
        case 'ai_benchmark': throw { code: 'runtime_offline', message: 'Benchmark is not available in preview.' };
        case 'ai_conversations':
            result = conversations.filter(c => c.title.toLowerCase().includes(String(args.query ?? '').toLowerCase())).map(({ messages: _messages, ...summary }) => summary);
            break;
        case 'ai_conversation':
            result = conversations.find(c => c.id === id);
            break;
        case 'ai_conversation_create': {
            const c: PreviewConversation = { id: crypto.randomUUID(), title: String(args.title || 'New conversation'), model: String(args.model || ''), updatedAt: now(), messageCount: 0, messages: [] };
            conversations = [c, ...conversations];
            result = c;
            break;
        }
        case 'ai_conversation_rename':
            conversations = conversations.map(c => c.id === id ? { ...c, title: String(args.title) } : c);
            result = { ok: true };
            break;
        case 'ai_conversation_delete':
            conversations = conversations.filter(c => c.id !== id);
            result = { ok: true };
            break;
        case 'ai_conversation_export': {
            const c = conversations.find(c => c.id === id);
            result = { filename: `conversation.${args.format}`, content: args.format === 'json' ? JSON.stringify(c, null, 2) : c?.messages.map(m => `## ${m.role}\n\n${m.content}`).join('\n\n') };
            break;
        }
        case 'ai_chat_send': {
            const c = conversations.find(c => c.id === String(args.conversationId));
            if (!c)
                throw { code: 'not_found', message: 'Conversation not found' };
            if (!ready)
                throw { code: 'runtime_offline', message: 'Ollama is offline' };
            const opId = crypto.randomUUID(), userMessageId = crypto.randomUUID();
            const regenerated = args.regenerateMessageId && c.messages[c.messages.length - 1]?.id === args.regenerateMessageId && c.messages[c.messages.length - 1]?.role === 'assistant' ? c.messages.pop() : undefined;
            const assistantMessageId = regenerated?.id ?? crypto.randomUUID();
            if (!regenerated) c.messages.push({ id: userMessageId, role: 'user', content: String(args.content), createdAt: now(), status: 'complete' });
            c.messages.push({ id: assistantMessageId, role: 'assistant', content: '', createdAt: now(), status: 'complete' });
            if (!c.assistantId && args.assistantId) { c.assistantId = String(args.assistantId); c.assistantVersion = 1; }
            c.messageCount = c.messages.length;
            const sourceIds = c.assistantId ? mockPublishedSources(c.assistantId) : [];
            const retrieval = sourceIds.length ? mockRetrieve(sourceIds, String(args.content)) : undefined;
            const cited = retrieval?.passages[0];
            const chunks = cited
                ? [`${cited.excerpt} `, `[${cited.label}]`]
                : ['This is a sample response. ', 'It is generated by the preview, ', 'not by a model.'];
            if (retrieval)
                c.messages[c.messages.length - 1].retrieval = retrieval;
            let i = 0;
            const tick = () => {
                const m = c.messages.find(x => x.id === assistantMessageId)!;
                if (cancelled.has(opId)) {
                    m.status = 'stopped';
                    emit('ai_chat', { opId, conversationId: c.id, messageId: m.id, done: true, status: 'stopped' } satisfies ChatEvent);
                    return;
                }
                if (i < chunks.length) {
                    const delta = chunks[i++];
                    m.content += delta;
                    emit('ai_chat', { opId, conversationId: c.id, messageId: m.id, delta } satisfies ChatEvent);
                    setTimeout(tick, 500);
                }
                else {
                    if (m.retrieval)
                        m.retrieval = { ...m.retrieval, passages: m.retrieval.passages.map((passage, index) => ({ ...passage, cited: index === 0 })) };
                    emit('ai_chat', { opId, conversationId: c.id, messageId: m.id, done: true, status: 'complete', retrieval: m.retrieval } satisfies ChatEvent);
                }
            };
            if (retrieval)
                setTimeout(() => emit('ai_chat', { opId, conversationId: c.id, messageId: assistantMessageId, retrieval } satisfies ChatEvent), 100);
            setTimeout(tick, 300);
            result = { opId, userMessageId, assistantMessageId };
            break;
        }
        case 'ai_chat_stop':
            stopMockAssistant(String(args.opId));
            cancelled.add(String(args.opId));
            result = { stopped: true };
            break;
        default: throw { code: 'internal', message: `Preview command unavailable: ${cmd}` };
    }
    return structuredClone(result) as T;
}

