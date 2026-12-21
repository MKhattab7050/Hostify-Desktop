import type { AssistantConfig, AssistantResult } from './types';

export function validateDraft(draft: AssistantConfig, installed: string[], maxTokens: number, maxCtx: number): string[] {
  const errors: string[] = [];
  if (!installed.includes(draft.model)) errors.push('Choose an installed model.');
  if (draft.instructions.length > 8000) errors.push('Instructions must be 8000 characters or fewer.');
  if (!Number.isFinite(draft.params.temperature) || draft.params.temperature < 0 || draft.params.temperature > 1.5) errors.push('Temperature must be between 0 and 1.5.');
  if (!Number.isFinite(draft.params.topP) || draft.params.topP < 0 || draft.params.topP > 1) errors.push('Top P must be between 0 and 1.');
  if (!Number.isInteger(draft.params.maxOutputTokens) || draft.params.maxOutputTokens < 1 || draft.params.maxOutputTokens > maxTokens) errors.push(`Max output tokens must be between 1 and ${maxTokens}.`);
  if (!Number.isInteger(draft.params.numCtx) || draft.params.numCtx < 1 || draft.params.numCtx > maxCtx) errors.push(`Context size must be between 1 and ${maxCtx}.`);
  return errors;
}

/** Messages for a test run: every usable turn so far plus the new message. */
export function testHistory(turns: { role: 'user' | 'assistant'; content: string; incomplete?: boolean }[], message: string): { role: 'user' | 'assistant'; content: string }[] {
  return [...turns.filter(turn => turn.content.trim() && !turn.incomplete).map(({ role, content }) => ({ role, content })), { role: 'user', content: message }];
}

export function resultLabel(result: AssistantResult): string {
  return { answer: 'Answer', fallback: 'Fallback', handoff: 'Handoff' }[result.kind];
}

export function templateConfig(template: string, model = 'qwen2.5:0.5b'): AssistantConfig {
  const support = template === 'customer_support';
  return {
    model,
    instructions: support ? 'رد بالمصري باختصار وبأسلوب واضح. استخدم المعلومات المعتمدة فقط. ما تخترعش أسعار أو مخزون أو مواعيد توصيل أو وعود. ما تقولش إنك شايف حالة الطلب، لأنه مفيش ربط مباشر. حوّل الموضوع لموظف لما تكون مش متأكد أو في حالات الاسترجاع والإلغاء والشكاوى.' : '',
    language: support ? 'ar-EG' : 'auto',
    tone: 'concise',
    scope: support ? 'Customer support using approved information' : '',
    fallback: { message: support ? 'معلش، مش عندي معلومة مؤكدة عن ده.' : '' },
    handoff: { enabled: support, when: support ? ['refund', 'cancellation', 'complaint', 'unknown answer'] : [], message: support ? 'هحوّل طلبك لحد من فريق الدعم.' : '' },
    params: { temperature: 0.4, topP: 0.9, maxOutputTokens: 1024, numCtx: 4096 },
    knowledgeSourceIds: [],
    ...(support || template === 'internal_knowledge' ? { grounding: 'sources_only' as const } : {}),
  };
}
