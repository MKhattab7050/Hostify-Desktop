/** Codes returned by the AI engine. */
export type AiErrorCode = 'runtime_offline' | 'model_missing' | 'insufficient_memory' | 'queue_full' | 'context_overflow' | 'input_too_large' | 'timeout' | 'cancelled' | 'interrupted' | 'invalid_input' | 'not_found' | 'disabled' | 'engine_outdated' | 'internal' | 'unsupported_format' | 'file_too_large' | 'too_many_pages' | 'content_too_large' | 'extraction_failed' | 'extraction_timeout' | 'no_text' | 'encrypted_pdf' | 'duplicate' | 'unsafe_path' | 'source_unavailable' | 'port_in_use' | 'invalid_model_name' | 'model_not_found' | 'source_invalid_response' | 'insufficient_disk' | 'model_incompatible' | 'model_load_failed';
export interface AiError {
    code: AiErrorCode;
    message: string;
}
/** Runtime connectivity and scheduler state at checkedAt. */
export interface AiStatus {
    enabled: boolean;
    runtime: {
        kind: 'ollama';
        ownership: 'external' | 'managed' | 'none';
        reachable: boolean;
        version?: string;
        baseUrl: string;
        error?: string;
    };
    queue: {
        running: number;
        waiting: number;
        maxConcurrent: number;
        queueMax: number;
    };
    checkedAt: string;
}
/** Locally detected hardware; null means the value is unknown. */
export interface AiHardware {
    os: string;
    arch: string;
    cpuName?: string;
    cpuCores?: number;
    ramTotalBytes: number | null;
    ramAvailableBytes: number | null;
    gpus: {
        name: string;
        vramBytes: number | null;
        source: string;
    }[];
    diskFreeBytes: number | null;
    diskPath: string;
    checkedAt: string;
    notes: string[];
}
/** A catalog entry with compatibility estimated on this computer. */
export interface CatalogEntry {
    id: string;
    name: string;
    purpose: string;
    paramsB?: number;
    quantization?: string;
    downloadBytes?: number;
    contextMax?: number;
    languages?: string[];
    sourceUrl: string;
    license: {
        name: string;
        url: string;
        commercialNote: string;
    };
    estRamBytes?: number;
    compatibility: {
        verdict: 'fits' | 'tight' | 'unlikely' | 'unknown';
        reasons: string[];
    };
    installed: boolean;
}
/** Models installed and loaded by the runtime. */
export interface AiModels {
    installed: {
        name: string;
        sizeBytes?: number;
        modifiedAt: string;
        family?: string;
        paramsB?: number;
        quantization?: string;
        contextMax?: number;
        capabilities?: ModelCapabilities;
    }[];
    loaded: {
        name: string;
        sizeBytes?: number;
        vramBytes?: number;
        expiresAt?: string;
    }[];
    defaultModel?: string;
}
/** AI-only runtime, queue, retention, and privacy settings. */
export interface AiSettings {
    enabled: boolean;
    baseUrl: string;
    defaultModel?: string;
    maxConcurrent: number;
    queueMax: number;
    maxInputChars: number;
    maxOutputTokens: number;
    numCtx: number;
    requestTimeoutSec: number;
    keepAlive: string;
    hostingPriority: boolean;
    contentLogging: boolean;
    conversationRetentionDays: number | null;
    logRetentionDays: number;
}
/** Runtime-reported token counts, when available. */
export interface AiUsage {
    promptEvalCount?: number;
    evalCount?: number;
}
/** A persisted message and its completion state. */
export interface Message {
    id: string;
    role: 'user' | 'assistant';
    content: string;
    createdAt: string;
    status: 'complete' | 'stopped' | 'failed' | 'interrupted';
    usage?: AiUsage;
    retrieval?: RetrievalInfo;
}
/** Conversation metadata returned by the list endpoint. */
export interface ConversationSummary {
    id: string;
    title: string;
    model?: string;
    assistantId?: string;
    assistantVersion?: number | null;
    updatedAt: string;
    messageCount: number;
}
/** Conversation detail returned with its messages. */
export interface Conversation {
    id: string;
    title: string;
    model?: string;
    assistantId?: string;
    assistantVersion?: number | null;
    messages: Message[];
}
/** Progress and terminal state of a model operation. */
export interface AiOpEvent {
    opId: string;
    kind: 'pull' | 'benchmark' | 'load' | 'import';
    model: string;
    state: 'queued' | 'running' | 'done' | 'failed' | 'cancelled';
    completedBytes?: number;
    totalBytes?: number;
    status?: string;
    error?: AiError;
}
/** Incremental assistant output and its terminal state. */
export interface AiChatEvent {
    opId: string;
    conversationId: string | null;
    messageId: string | null;
    delta?: string;
    done?: boolean;
    status?: Message['status'];
    error?: AiError;
    usage?: AiUsage;
    result?: AssistantResult;
    retrieval?: RetrievalInfo;
}
export interface AiEvalEvent {
    opId: string;
    caseId?: string;
    index?: number;
    total?: number;
    result?: EvalResult;
    done?: boolean;
    status?: 'complete' | 'stopped' | 'failed';
    results?: EvalResult[];
    error?: AiError;
}
// Short names retained for existing callers.
export type Settings = AiSettings;
export type Status = AiStatus;
export type Hardware = AiHardware;
export type CatalogModel = CatalogEntry;
export type Models = AiModels;
export type Op = AiOpEvent;
export type ChatEvent = AiChatEvent;

export interface GatewayConfig {
  enabled: boolean;
  port: number;
  corsOrigins: string[];
}
export interface GatewayStatus extends GatewayConfig {
  state: 'stopped' | 'running' | 'failed';
  url: string;
  error?: { code: string; message: string } | null;
  activeRequests: number;
  ready: boolean;
  runtimeReachable: boolean;
}
export type RemoteState = 'disabled' | 'local_only' | 'prepared' | 'activating' | 'unverified' | 'active' | 'disabling' | 'error';
export interface RemoteStatus {
  state: RemoteState;
  ownerSet: boolean;
  hostname: string | null;
  /** Only in unverified or active. */
  publicUrl: string | null;
  apiBaseUrl: string | null;
  port: number;
  webAssistantIds: string[];
  plainChat: boolean;
  listenerRunning: boolean;
  connectorConnected: boolean | null;
  webAssetsPresent: boolean;
  activeSessions: number;
  activeRequests: number;
  loginLocked: boolean;
  verification: {
    verifiedAt: string | null;
    lastCheckedAt: string | null;
    checks: { name: string; passed: boolean; detail: string }[];
  } | null;
  ownedResources: { tunnelId?: string; tunnelCreated: boolean; dnsId?: string; dnsCreated: boolean } | null;
  error: { code: string; message: string } | null;
}
export interface RemotePlan {
  planId: string;
  planHash: string;
  hostname: string;
  expiresAt: string;
  account: { name: string };
  zone: { name: string };
  tunnel: { name: string; action: 'create' | 'reuse_owned' | 'conflict' };
  ingress: { service: string };
  dns: { action: 'create' | 'reuse' | 'update_own' | 'conflict'; existing?: { kind: string; content: string } };
  auth: string;
  exposure: { reachable: string[]; private: string[] };
  cleanup: string[];
  blockers: { code: string; message: string }[];
}
export interface RemoteSession {
  id: string;
  deviceLabel: string;
  createdAt: string;
  lastSeenAt: string;
  expiresAt: string;
}
export interface RemoteAuditEvent {
  id: number;
  at: string;
  event: string;
  detail: string;
}
export interface ApiKey {
  id: string;
  name: string;
  /** Identifies the key. The secret part is never returned after creation. */
  prefix: string;
  assistantIds: string[];
  rawModels: string[];
  ratePerMinute: number;
  maxConcurrent: number;
  createdAt: string;
  expiresAt?: string | null;
  revokedAt?: string | null;
  lastUsedAt?: string | null;
  replacedBy?: string | null;
  state: 'active' | 'expired' | 'revoked';
}
export interface ApiKeyInput {
  name: string;
  assistantIds: string[];
  rawModels?: string[];
  expiresAt?: string | null;
  ratePerMinute?: number;
  maxConcurrent?: number;
}
export interface ApiUsageRow {
  keyId: string;
  day: string;
  requests: number;
  errors: number;
  rejected: number;
  /** Only what the runtime reported. */
  outputTokens: number;
}
/** What a source reports about a model. Null means unknown, never zero. */
export interface ModelInfo {
  name: string;
  source: 'ollama' | 'huggingface' | 'catalog';
  /** Null until the source has been asked about this exact model. */
  runnable: boolean | null;
  unsupportedReason?: string | null;
  downloadBytes?: number | null;
  format?: string | null;
  quantization?: string | null;
  architecture?: string | null;
  license?: { name: string; url?: string | null } | null;
  gated: boolean | null;
  revision?: string | null;
  sourceUrl: string;
  ggufFiles?: { name: string; bytes?: number | null }[] | null;
  /** Filled by the engine for this computer. */
  destination?: string | null;
  diskFreeBytes?: number | null;
  estRamBytes?: number | null;
  compatibility?: CatalogEntry['compatibility'] | null;
}
export interface ModelCapabilities {
  /** As declared by the runtime. Not proof of behavior. Null when the runtime reports nothing. */
  declared: string[] | null;
  tested: { chat?: { ok: boolean; at: string } };
  contextLength?: number | null;
  family?: string | null;
  format?: string | null;
  quantization?: string | null;
}
export interface EvalRun {
  id: string;
  assistantId: string;
  assistantVersion: number | null;
  model: string;
  modelDigest?: string | null;
  knowledgePolicy: string;
  createdAt: string;
  status: 'complete' | 'stopped' | 'failed';
  results: EvalResult[];
}

export interface AssistantConfig {
  model: string;
  instructions: string;
  language: string;
  tone: 'concise' | 'friendly' | 'formal';
  scope: string;
  fallback: { message: string };
  handoff: { enabled: boolean; when: string[]; message: string };
  params: { temperature: number; topP: number; maxOutputTokens: number; numCtx: number };
  knowledgeSourceIds: string[];
  /** Omitted means off. */
  grounding?: 'off' | 'sources_only';
}
export type KnowledgeKind = 'txt' | 'md' | 'pdf';
export type RevisionStatus = 'queued' | 'extracting' | 'indexing' | 'ready' | 'failed' | 'cancelled' | 'interrupted' | 'superseded';
export interface KnowledgeRevision {
  id: string;
  number: number;
  status: RevisionStatus;
  contentHash: string;
  byteSize: number;
  createdAt: string;
  readyAt?: string;
  pageCount?: number;
  charCount?: number;
  chunkCount?: number;
  indexVersion?: number;
  retrievalBackend?: 'lexical_fts5';
  opId?: string;
  error?: { code: string; message: string };
}
export interface KnowledgeSource {
  id: string;
  name: string;
  kind: KnowledgeKind;
  createdAt: string;
  updatedAt: string;
  /** Null until a revision has finished indexing. */
  activeRevision: KnowledgeRevision | null;
  /** Newer than the active revision while updating or after a failed update. */
  latestRevision: KnowledgeRevision;
  usedBy: { assistantId: string; assistantName: string; inDraft: boolean; publishedVersions: number[] }[];
}
export interface KnowledgeChunk {
  ordinal: number;
  text: string;
  page?: number;
  heading?: string;
  lineStart?: number;
  lineEnd?: number;
}
export interface KnowledgePassage {
  label: string;
  sourceId: string;
  sourceName: string;
  revisionId: string;
  revisionNumber: number;
  page?: number;
  heading?: string;
  lineStart?: number;
  lineEnd?: number;
  /** Empty once the source has been deleted. */
  excerpt: string;
  cited: boolean;
  deleted?: boolean;
  stale?: boolean;
}
export interface RetrievalInfo {
  mode: 'keyword';
  evidence: 'none' | 'weak' | 'matched';
  passages: KnowledgePassage[];
  omittedPassages: number;
  unavailableSources: { id: string; name?: string }[];
  invalidCitations: string[];
}
export interface KnowledgeEvent {
  opId: string;
  sourceId: string;
  revisionId: string;
  phase: 'queued' | 'extracting' | 'chunking' | 'indexing' | 'ready' | 'failed' | 'cancelled' | 'deleted';
  pagesDone?: number;
  pagesTotal?: number;
  chunksDone?: number;
  chunksTotal?: number;
  error?: { code: string; message: string };
}
export type KnowledgeOp = { opId: string; sourceId: string; revisionId: string };
export interface Assistant {
  id: string;
  userId: string;
  name: string;
  description: string;
  template?: string | null;
  draft: AssistantConfig;
  draftUpdatedAt: string;
  publishedVersion: number | null;
  versions: { version: number; createdAt: string; note?: string }[];
  draftHasChanges?: boolean;
}
export interface AssistantResult {
  kind: 'answer' | 'fallback' | 'handoff';
  reason?: string;
  handoff?: { reason: string; summary: string };
}
export interface EvalCase {
  id: string;
  input: string;
  expect: { kind: AssistantResult['kind']; mustInclude?: string[]; mustNotInclude?: string[] };
}
export interface EvalResult {
  caseId: string;
  passed: boolean;
  checks: { name: string; passed: boolean; detail: string }[];
  output: string;
  retrieval?: RetrievalInfo;
}
