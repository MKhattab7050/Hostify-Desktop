import { isTauri, listen } from '../lib/api';
import { mock, mockListen } from './mock';
import type { AiStatus, AiHardware, CatalogEntry, AiModels, AiSettings, Conversation, ConversationSummary, AiOpEvent, AiChatEvent } from './types';
export { errorText, chatError } from './errors';
/** Low-level bridge used for commands and by the preview implementation. */
export async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
    if (!isTauri)
        return mock<T>(cmd, args);
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<T>('ai_invoke', { method: cmd, params: args ?? {} });
}
export function subscribe<T>(event: string, cb: (data: T) => void): Promise<() => void> {
    return isTauri ? listen(event, cb) : Promise.resolve(mockListen(event, cb));
}
export const onAiConversationChanged = (cb: (event: { conversationId: string }) => void) => subscribe('ai_conversation_changed', cb);
export const aiStatus = () => call<AiStatus>('ai_status');
export const aiHardware = () => call<AiHardware>('ai_hardware');
export const aiCatalog = () => call<CatalogEntry[]>('ai_catalog');
export const aiModels = () => call<AiModels>('ai_models');
export const aiModelPull = (name: string) => call<{
    opId: string;
}>('ai_model_pull', { name });
export const aiModelDelete = (name: string, confirmName: string) => call<{
    deleted: true;
}>('ai_model_delete', { name, confirmName });
export const aiModelLoad = (name: string) => call<{
    ok: true;
}>('ai_model_load', { name });
export const aiModelUnload = (name: string) => call<{
    ok: true;
}>('ai_model_unload', { name });
export const aiOpCancel = (opId: string) => call<{
    cancelled: boolean;
}>('ai_op_cancel', { opId });
export const aiBenchmark = (model: string) => call<{
    opId: string;
}>('ai_benchmark', { model });
export const aiSettingsGet = () => call<AiSettings>('ai_settings_get');
export const aiSettingsSet = (settings: AiSettings) => call<AiSettings>('ai_settings_set', { ...settings });
export const aiConversations = (query?: string) => call<ConversationSummary[]>('ai_conversations', { query });
export const aiConversation = (id: string) => call<Conversation>('ai_conversation', { id });
export const aiConversationCreate = (title?: string, model?: string) => call<Conversation>('ai_conversation_create', { title, model });
export const aiConversationRename = (id: string, title: string) => call<{
    ok: true;
}>('ai_conversation_rename', { id, title });
export const aiConversationDelete = (id: string) => call<{
    ok: true;
}>('ai_conversation_delete', { id });
export const aiConversationExport = (id: string, format: 'md' | 'json') => call<{
    content: string;
    filename: string;
}>('ai_conversation_export', { id, format });
export const aiChatSend = (args: {
    conversationId: string;
    content: string;
    model?: string;
    regenerateMessageId?: string;
}) => call<{
    opId: string;
    userMessageId: string;
    assistantMessageId: string;
}>('ai_chat_send', args);
export const aiChatStop = (opId: string) => call<{
    stopped: boolean;
}>('ai_chat_stop', { opId });
export const onAiOp = (cb: (event: AiOpEvent) => void) => subscribe('ai_op', cb);
export const onAiChat = (cb: (event: AiChatEvent) => void) => subscribe('ai_chat', cb);

/** Native file picker in the app; a fixed sample path in the browser preview. */
export async function pickKnowledgeFile(): Promise<string | null> {
    if (!isTauri)
        return (window as unknown as { __hostifyMockPath?: string }).__hostifyMockPath ?? 'C:\\Users\\you\\Documents\\returns-policy.md';
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<string | null>('pick_path', { kind: 'knowledge' });
}
export const aiKnowledgeSources = (query?: string) => call<import('./types').KnowledgeSource[]>('ai_knowledge_sources', { query });
export const aiKnowledgeImport = (path: string, onDuplicate?: 'reject' | 'keep_both') => call<import('./types').KnowledgeOp>('ai_knowledge_import', { path, onDuplicate });
export const aiKnowledgeReplace = (id: string, path: string) => call<import('./types').KnowledgeOp | { unchanged: true }>('ai_knowledge_replace', { id, path });
export const aiKnowledgeReindex = (id: string) => call<import('./types').KnowledgeOp>('ai_knowledge_reindex', { id });
export const aiKnowledgeDelete = (id: string, confirmName: string) => call<{ ok: true; draftsUpdated: number }>('ai_knowledge_delete', { id, confirmName });
export const aiKnowledgePreview = (id: string, offset = 0, limit = 20) => call<{ revision: import('./types').KnowledgeRevision; total: number; chunks: import('./types').KnowledgeChunk[] }>('ai_knowledge_preview', { id, offset, limit });
export const aiKnowledgeSearch = (query: string, sourceIds?: string[]) => call<Pick<import('./types').RetrievalInfo, 'mode' | 'evidence' | 'passages'>>('ai_knowledge_search', { query, sourceIds });
export const onAiKnowledge = (cb: (event: import('./types').KnowledgeEvent) => void) => subscribe('ai_knowledge', cb);

/** Native file picker in the app; a fixed sample path in the browser preview. */
export async function pickModelFile(): Promise<string | null> {
    if (!isTauri)
        return (window as unknown as { __hostifyMockPath?: string }).__hostifyMockPath ?? 'D:\\Models\\sample-model.Q4_K_M.gguf';
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<string | null>('pick_path', { kind: 'gguf' });
}
export const aiModelInspect = (name: string) => call<import('./types').ModelInfo>('ai_model_inspect', { name });
export const aiModelSearch = (query: string) => call<import('./types').ModelInfo[]>('ai_model_search', { query });
export const aiModelImport = (path: string, name: string) => call<{ opId: string }>('ai_model_import', { path, name });

export const aiGatewayStatus = () => call<import('./types').GatewayStatus>('ai_gateway_status');
export const aiGatewayConfigure = (config: import('./types').GatewayConfig) => call<import('./types').GatewayStatus>('ai_gateway_configure', { ...config });
export const aiApiKeys = () => call<import('./types').ApiKey[]>('ai_api_keys');
export const aiApiKeyCreate = (input: import('./types').ApiKeyInput) => call<{ key: import('./types').ApiKey; secret: string }>('ai_api_key_create', { ...input });
export const aiApiKeyRevoke = (id: string) => call<import('./types').ApiKey>('ai_api_key_revoke', { id });
export const aiApiKeyRotate = (id: string, graceSeconds?: number) => call<{ key: import('./types').ApiKey; secret: string }>('ai_api_key_rotate', { id, graceSeconds });
export const aiApiUsage = (days = 30) => call<import('./types').ApiUsageRow[]>('ai_api_usage', { days });
export const aiRemoteStatus = () => call<import('./types').RemoteStatus>('ai_remote_status');
export const aiRemoteOwnerSet = (password: string) => call<{ ok: boolean }>('ai_remote_owner_set', { password });
export const aiRemoteConfigure = (config: { port?: number; webAssistantIds?: string[]; plainChat?: boolean }) => call<import('./types').RemoteStatus>('ai_remote_configure', config);
export const aiRemoteSessions = () => call<import('./types').RemoteSession[]>('ai_remote_sessions');
export const aiRemoteSessionRevoke = (id: string) => call<{ ok: boolean }>('ai_remote_session_revoke', { id });
export const aiRemoteSessionsRevokeAll = () => call<{ ok: boolean }>('ai_remote_sessions_revoke_all');
export const aiRemoteLoginUnlock = () => call<{ ok: boolean }>('ai_remote_login_unlock');
export const aiRemotePlan = (hostname: string) => call<import('./types').RemotePlan>('ai_remote_plan', { hostname });
export const aiRemoteActivate = (planId: string, planHash: string, confirmHostname: string) => call<import('./types').RemoteStatus>('ai_remote_activate', { planId, planHash, confirmHostname });
export const aiRemoteVerify = () => call<import('./types').RemoteStatus>('ai_remote_verify');
export const aiRemoteDisable = (cleanup: boolean) => call<import('./types').RemoteStatus>('ai_remote_disable', { cleanup });
export const aiRemoteAudit = (limit = 50) => call<import('./types').RemoteAuditEvent[]>('ai_remote_audit', { limit });
export const aiEvalRuns = (assistantId: string) => call<import('./types').EvalRun[]>('ai_eval_runs', { assistantId });

export const aiAssistants = () => call<import('./types').Assistant[]>('ai_assistants');
export const aiAssistant = (id: string) => call<import('./types').Assistant>('ai_assistant', { id });
export const aiAssistantCreate = (name: string, description?: string, template?: string) => call<import('./types').Assistant>('ai_assistant_create', { name, description, template });
export const aiAssistantUpdateDraft = (id: string, draft: import('./types').AssistantConfig, name?: string, description?: string) => call<import('./types').Assistant>('ai_assistant_update_draft', { id, draft, name, description });
export const aiAssistantPublish = (id: string, note?: string) => call<import('./types').Assistant>('ai_assistant_publish', { id, note });
export const aiAssistantVersion = (id: string, version: number) => call<{ version: number; config: import('./types').AssistantConfig; createdAt: string; note?: string | null }>('ai_assistant_version', { id, version });
export const aiAssistantRestore = (id: string, version: number) => call<import('./types').Assistant>('ai_assistant_restore', { id, version });
export const aiAssistantDelete = (id: string, confirmName: string) => call<{ ok: boolean }>('ai_assistant_delete', { id, confirmName });
export const aiAssistantTest = (id: string, target: 'draft' | number, messages: { role: string; content: string }[]) => call<{ opId: string }>('ai_assistant_test', { id, target, messages });
export const aiEvalCases = (assistantId: string) => call<import('./types').EvalCase[]>('ai_eval_cases', { assistantId });
export const aiEvalCaseUpsert = (assistantId: string, testCase: Partial<import('./types').EvalCase>) => call<import('./types').EvalCase>('ai_eval_case_upsert', { assistantId, case: testCase });
export const aiEvalCaseDelete = (assistantId: string, id: string) => call<{ ok: boolean }>('ai_eval_case_delete', { assistantId, id });
export const aiEvalRun = (assistantId: string, target: 'draft' | number, model?: string) => call<{ opId: string }>('ai_eval_run', { assistantId, target, model });
