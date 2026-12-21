import { test } from 'node:test';
import assert from 'node:assert/strict';

const calls: { command: string; args: unknown }[] = [];
Object.defineProperty(globalThis, 'window', {
  value: { __TAURI_INTERNALS__: { invoke: async (command: string, args: unknown) => { calls.push({ command, args }); } } },
  configurable: true,
});
const api = await import('../../src/ai/api.ts');

test('every AI wrapper uses the ai_invoke transport', async () => {
  const settings = { enabled: true, baseUrl: 'http://127.0.0.1:11434', maxConcurrent: 1, queueMax: 4, maxInputChars: 32000, maxOutputTokens: 2048, numCtx: 4096, requestTimeoutSec: 300, keepAlive: '5m', hostingPriority: true, contentLogging: false, conversationRetentionDays: null, logRetentionDays: 14 };
  const cases: [() => Promise<unknown>, string, unknown][] = [
    [api.aiStatus, 'ai_status', {}], [api.aiHardware, 'ai_hardware', {}],
    [api.aiCatalog, 'ai_catalog', {}], [api.aiModels, 'ai_models', {}],
    [() => api.aiModelPull('m'), 'ai_model_pull', { name: 'm' }],
    [() => api.aiModelDelete('m', 'm'), 'ai_model_delete', { name: 'm', confirmName: 'm' }],
    [() => api.aiModelLoad('m'), 'ai_model_load', { name: 'm' }],
    [() => api.aiModelUnload('m'), 'ai_model_unload', { name: 'm' }],
    [() => api.aiOpCancel('o'), 'ai_op_cancel', { opId: 'o' }],
    [() => api.aiBenchmark('m'), 'ai_benchmark', { model: 'm' }],
    [api.aiSettingsGet, 'ai_settings_get', {}], [() => api.aiSettingsSet(settings), 'ai_settings_set', settings],
    [() => api.aiConversations('q'), 'ai_conversations', { query: 'q' }],
    [() => api.aiConversation('c'), 'ai_conversation', { id: 'c' }],
    [() => api.aiConversationCreate('t', 'm'), 'ai_conversation_create', { title: 't', model: 'm' }],
    [() => api.aiConversationRename('c', 't'), 'ai_conversation_rename', { id: 'c', title: 't' }],
    [() => api.aiConversationDelete('c'), 'ai_conversation_delete', { id: 'c' }],
    [() => api.aiConversationExport('c', 'md'), 'ai_conversation_export', { id: 'c', format: 'md' }],
    [() => api.aiChatSend({ conversationId: 'c', content: 'hello' }), 'ai_chat_send', { conversationId: 'c', content: 'hello' }],
    [() => api.aiChatStop('o'), 'ai_chat_stop', { opId: 'o' }],
  ];
  for (const [run, method, params] of cases) {
    await run();
    assert.deepEqual(calls.pop(), { command: 'ai_invoke', args: { method, params } });
  }
});
