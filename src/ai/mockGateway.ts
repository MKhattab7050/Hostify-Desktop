// Preview-only sample data. Nothing here listens on a port, checks a key or contacts a model source.
import type { ApiKey, ApiKeyInput, ApiUsageRow, GatewayStatus, ModelInfo } from './types';

const fail = (code: string, message: string) => ({ code, message });
const now = () => new Date().toISOString();

let gateway: GatewayStatus = {
  enabled: false, port: 18434, corsOrigins: [], state: 'stopped', url: 'http://127.0.0.1:18434',
  error: null, activeRequests: 0, ready: false, runtimeReachable: true,
};
let keys: ApiKey[] = [];
const usage: ApiUsageRow[] = [];

const sampleSecret = (id: string) => `hfy_${id}_PREVIEW-SAMPLE-NOT-A-REAL-KEY-0000000000000`;
const shortId = () => crypto.randomUUID().replace(/[^a-z2-7]/g, '').padEnd(8, 'a').slice(0, 8);

function createKey(input: ApiKeyInput, id = shortId()): { key: ApiKey; secret: string } {
  const key: ApiKey = {
    id, name: input.name, prefix: `hfy_${id}_`, assistantIds: input.assistantIds, rawModels: input.rawModels ?? [],
    ratePerMinute: input.ratePerMinute ?? 60, maxConcurrent: input.maxConcurrent ?? 2,
    createdAt: now(), expiresAt: input.expiresAt ?? null, revokedAt: null, lastUsedAt: null, replacedBy: null, state: 'active',
  };
  keys = [key, ...keys];
  return { key, secret: sampleSecret(id) };
}

const FREE = 80e9;
const info = (name: string, fields: Partial<ModelInfo>): ModelInfo => ({
  name, source: 'ollama', runnable: true, gated: false, sourceUrl: 'https://ollama.com/library', diskFreeBytes: FREE,
  destination: 'D:\\Ollama\\models', ...fields,
});

function inspect(name: string): ModelInfo {
  if (/:\/\/|\.\.|\s|\\/.test(name) || /^(localhost|\d+\.\d+|\[)/.test(name) || /^[^/]*[.:][^/]*\//.test(name.replace(/^(hf\.co|huggingface\.co)\//, ''))) {
    throw fail('invalid_model_name', 'Invalid model name.');
  }
  if (/missing/.test(name)) throw fail('model_not_found', 'Model not found.');
  if (/too-big/.test(name)) return info(name, { downloadBytes: 200e9, format: 'gguf' });
  if (/^hf\.co\//.test(name)) {
    const base = { source: 'huggingface' as const, sourceUrl: `https://huggingface.co/${name.slice(6).split(':')[0]}`, license: { name: 'apache-2.0', url: `https://huggingface.co/${name.slice(6).split(':')[0]}` }, revision: 'c0ffee0000000000000000000000000000000000' };
    if (/gated/.test(name)) return info(name, { ...base, runnable: false, gated: true, unsupportedReason: 'This repository is gated. Hostify cannot use source credentials yet.' });
    if (/safetensors/.test(name)) return info(name, { ...base, runnable: false, unsupportedReason: 'This repository has no GGUF file. Ollama cannot run it through Hostify.' });
    if (/custom-code/.test(name)) return info(name, { ...base, runnable: false, unsupportedReason: 'This model requires running its own code, which Hostify does not do.' });
    if (!name.includes(':')) return info(name, { ...base, format: 'gguf', ggufFiles: [{ name: 'model.Q4_K_M.gguf', bytes: 2.4e9 }, { name: 'model.Q8_0.gguf', bytes: 4.1e9 }] });
    return info(name, { ...base, format: 'gguf', quantization: name.split(':')[1], downloadBytes: 2.4e9 });
  }
  return info(name, {
    format: 'gguf', downloadBytes: 1.3e9, revision: 'sha256:preview-sample',
    compatibility: { verdict: 'unknown', reasons: ['Preview data. Compatibility has not been measured.'] },
  });
}

export function mockGateway(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case 'ai_gateway_status':
      return gateway;
    case 'ai_gateway_configure': {
      const port = Number(args.port);
      if (port === 18999) {
        gateway = { ...gateway, enabled: true, port, url: `http://127.0.0.1:${port}`, state: 'failed', ready: false, error: fail('port_in_use', 'Port is in use.') };
        return gateway;
      }
      const enabled = Boolean(args.enabled);
      gateway = {
        ...gateway, enabled, port, corsOrigins: (args.corsOrigins as string[]) ?? [], url: `http://127.0.0.1:${port}`,
        state: enabled ? 'running' : 'stopped', ready: enabled, error: null,
      };
      return gateway;
    }
    case 'ai_api_keys':
      return keys;
    case 'ai_api_key_create': {
      const input = args as unknown as ApiKeyInput;
      if (!input.name?.trim() || (!input.assistantIds?.length && !input.rawModels?.length)) throw fail('invalid_input', 'Choose a name and at least one assistant.');
      return createKey(input);
    }
    case 'ai_api_key_revoke':
      keys = keys.map(key => key.id === args.id ? { ...key, state: 'revoked', revokedAt: now() } : key);
      return keys.find(key => key.id === args.id);
    case 'ai_api_key_rotate': {
      const old = keys.find(key => key.id === args.id);
      if (!old) throw fail('not_found', 'Key not found.');
      const created = createKey({ name: old.name, assistantIds: old.assistantIds, rawModels: old.rawModels, ratePerMinute: old.ratePerMinute, maxConcurrent: old.maxConcurrent, expiresAt: old.expiresAt });
      const grace = Number(args.graceSeconds ?? 0);
      keys = keys.map(key => key.id === old.id
        ? { ...key, replacedBy: created.key.id, expiresAt: new Date(Date.now() + grace * 1000).toISOString(), state: grace ? 'active' : 'expired' }
        : key);
      return created;
    }
    case 'ai_api_usage':
      return usage;
    case 'ai_model_inspect':
      return inspect(String(args.name));
    case 'ai_model_search':
      return [
        info('qwen2.5:0.5b', { source: 'catalog', format: 'gguf', downloadBytes: 398e6, license: { name: 'Apache 2.0', url: 'https://ollama.com/library/qwen2.5' }, compatibility: { verdict: 'unknown', reasons: ['Preview data. Compatibility has not been measured.'] } }),
        inspect('hf.co/acme/sample-chat-gguf'),
        inspect('hf.co/acme/safetensors-only'),
      ].filter(item => item.name.includes(String(args.query).toLowerCase()) || String(args.query).toLowerCase() === 'sample');
    default:
      throw fail('not_found', 'Unknown preview method.');
  }
}
