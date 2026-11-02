import { templateConfig, validateDraft } from './assistants';
import { mockRetrieve } from './mockKnowledge';
import type { Assistant, AssistantConfig, EvalCase, EvalResult, EvalRun } from './types';

const pending = new Map<string, () => void>();
const evalRuns: EvalRun[] = [];
export function stopMockAssistant(opId: string) { pending.get(opId)?.(); }
/** Source IDs of an assistant's published version, for the preview chat. */
export function mockPublishedSources(id: string): string[] {
  const version = assistants.find(item => item.id === id)?.publishedVersion;
  return version ? versions[id]?.[version]?.knowledgeSourceIds ?? [] : [];
}
const now = () => new Date().toISOString();
const support = templateConfig('customer_support');
const initial = (id: string, name: string, template: string, published: boolean): Assistant => ({
  id, userId: 'owner', name, description: published ? 'Help customers with common questions.' : 'A draft assistant.', template,
  draft: templateConfig(template), draftUpdatedAt: now(), publishedVersion: published ? 1 : null,
  versions: published ? [{ version: 1, createdAt: now(), note: 'Initial version' }] : [], draftHasChanges: false,
});
let assistants = [initial('support', 'Customer support', 'customer_support', true), initial('draft', 'Writing assistant', 'writing', false)];
const versions: Record<string, Record<number, AssistantConfig>> = { support: { 1: structuredClone(support) } };
const cases: Record<string, EvalCase[]> = { support: [{ id: 'refund', input: 'I need a refund', expect: { kind: 'handoff', mustInclude: [], mustNotInclude: [] } }] };
const find = (id: string) => {
  const assistant = assistants.find(item => item.id === id);
  if (!assistant) throw { code: 'not_found', message: 'Assistant not found.' };
  return assistant;
};
const answer = (input: string) => /refund|استرجاع/i.test(input)
  ? { text: 'هحوّل طلبك لفريق الدعم.', result: { kind: 'handoff', reason: 'refund', handoff: { reason: 'refund', summary: 'Customer requested a refund.' } } }
  : { text: 'This is a sample answer from the preview.', result: { kind: 'answer' } };

export function mockAssistant(cmd: string, args: Record<string, unknown>, emit: (event: string, data: unknown) => void, installed: string[], maxTokens: number, maxCtx: number): unknown {
  const id = String(args.id ?? args.assistantId ?? '');
  switch (cmd) {
    case 'ai_assistants': return assistants;
    case 'ai_assistant': return find(id);
    case 'ai_assistant_create': {
      const template = String(args.template ?? 'blank');
      const item = initial(crypto.randomUUID(), String(args.name), template, false);
      item.description = String(args.description ?? '');
      item.draft = templateConfig(template, installed[0] ?? '');
      assistants = [item, ...assistants];
      return item;
    }
    case 'ai_assistant_update_draft': {
      const item = find(id);
      item.draft = structuredClone(args.draft as AssistantConfig);
      item.name = String(args.name ?? item.name);
      item.description = String(args.description ?? item.description);
      item.draftUpdatedAt = now();
      item.draftHasChanges = true;
      return item;
    }
    case 'ai_assistant_publish': {
      const item = find(id);
      const errors = validateDraft(item.draft, installed, maxTokens, maxCtx);
      if (errors.length) throw { code: 'invalid_input', message: errors.join(' ') };
      const version = (item.publishedVersion ?? 0) + 1;
      (versions[id] ??= {})[version] = structuredClone(item.draft);
      item.versions.unshift({ version, createdAt: now(), note: String(args.note ?? '') });
      item.publishedVersion = version;
      item.draftHasChanges = false;
      return item;
    }
    case 'ai_assistant_version': {
      const version = Number(args.version);
      const metadata = find(id).versions.find(entry => entry.version === version);
      const config = versions[id]?.[version];
      if (!metadata || !config) throw { code: 'not_found', message: 'Version not found.' };
      return { ...metadata, config };
    }
    case 'ai_assistant_restore': {
      const item = find(id);
      item.draft = structuredClone(versions[id][Number(args.version)]);
      item.draftHasChanges = true;
      return item;
    }
    case 'ai_assistant_delete':
      if (find(id).name !== args.confirmName) throw { code: 'invalid_input', message: 'Name does not match.' };
      assistants = assistants.filter(item => item.id !== id);
      return { ok: true };
    case 'ai_eval_cases': return cases[id] ?? [];
    case 'ai_eval_runs': return evalRuns.filter(run => run.assistantId === args.assistantId);
    case 'ai_eval_case_upsert': {
      const input = args.case as EvalCase;
      const item = { ...input, id: input.id || crypto.randomUUID() };
      cases[id] = [...(cases[id] ?? []).filter(c => c.id !== item.id), item];
      return item;
    }
    case 'ai_eval_case_delete':
      cases[String(args.assistantId)] = (cases[String(args.assistantId)] ?? []).filter(c => c.id !== args.id);
      return { ok: true };
    case 'ai_assistant_test': {
      const item = find(id);
      const config = args.target === 'draft' ? item.draft : versions[id]?.[Number(args.target)];
      if (!config || validateDraft(config, installed, maxTokens, maxCtx).length) throw { code: 'invalid_input', message: 'Assistant configuration is invalid or its model is missing.' };
      const messages = args.messages as { content: string }[];
      const question = messages[messages.length - 1]?.content ?? '';
      const retrieval = config.knowledgeSourceIds.length ? mockRetrieve(config.knowledgeSourceIds, question) : undefined;
      const noEvidence = retrieval?.evidence === 'none' && config.grounding === 'sources_only';
      const cited = retrieval?.passages[0];
      const output = noEvidence
        ? { text: config.fallback.message, result: { kind: 'fallback', reason: 'no_evidence' } }
        : cited
          ? { text: `${cited.excerpt} [${cited.label}]`, result: { kind: 'answer' } }
          : answer(question);
      const finalRetrieval = retrieval && { ...retrieval, passages: retrieval.passages.map((passage, index) => ({ ...passage, cited: index === 0 })) };
      const opId = crypto.randomUUID();
      pending.set(opId, () => { pending.delete(opId); emit('ai_chat', { opId, conversationId: null, messageId: null, done: true, status: 'stopped' }); });
      if (retrieval) setTimeout(() => { if (pending.has(opId)) emit('ai_chat', { opId, conversationId: null, messageId: null, retrieval }); }, 50);
      setTimeout(() => { if (pending.has(opId)) emit('ai_chat', { opId, conversationId: null, messageId: null, delta: output.text }); }, 100);
      setTimeout(() => { if (pending.delete(opId)) emit('ai_chat', { opId, conversationId: null, messageId: null, done: true, status: 'complete', result: output.result, retrieval: finalRetrieval }); }, 250);
      return { opId };
    }
    case 'ai_eval_run': {
      const opId = crypto.randomUUID();
      const results: EvalResult[] = (cases[id] ?? []).map(test => {
        const output = answer(test.input);
        const checks = [
          { name: 'Kind', passed: output.result.kind === test.expect.kind, detail: `Expected ${test.expect.kind}, got ${output.result.kind}.` },
          ...(test.expect.mustInclude ?? []).map(word => ({ name: 'Must include', passed: output.text.includes(word), detail: word })),
          ...(test.expect.mustNotInclude ?? []).map(word => ({ name: 'Must not include', passed: !output.text.includes(word), detail: word })),
        ];
        return { caseId: test.id, passed: checks.every(check => check.passed), checks, output: output.text };
      });
      const finished: EvalResult[] = [];
      pending.set(opId, () => { pending.delete(opId); emit('ai_eval', { opId, done: true, status: 'stopped', results: finished }); });
      results.forEach((result, index) => setTimeout(() => { if (pending.has(opId)) { finished.push(result); emit('ai_eval', { opId, caseId: result.caseId, index, total: results.length, result }); } }, 100 * (index + 1)));
      setTimeout(() => {
        if (!pending.delete(opId)) return;
        evalRuns.unshift({ id: opId, assistantId: id, assistantVersion: typeof args.target === 'number' ? args.target : null, model: String(args.model || 'qwen2.5:0.5b'), knowledgePolicy: '{}', createdAt: now(), status: 'complete', results: finished });
        emit('ai_eval', { opId, done: true, status: 'complete', results: finished });
      }, 100 * (results.length + 1));
      return { opId };
    }
    default: throw { code: 'internal', message: `Preview command unavailable: ${cmd}` };
  }
}

