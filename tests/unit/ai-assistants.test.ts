import { test } from 'node:test';
import assert from 'node:assert/strict';
import { resultLabel, templateConfig, validateDraft } from '../../src/ai/assistants.ts';

test('assistant draft validation enforces model and parameter bounds', () => {
  const config = templateConfig('customer_support', 'installed');
  assert.deepEqual(validateDraft(config, ['installed'], 2048), []);
  config.instructions = 'x'.repeat(8001);
  config.params = { temperature: 1.6, topP: -0.1, maxOutputTokens: 2049, numCtx: 0 };
  assert.equal(validateDraft(config, [], 2048).length, 6);
});

test('assistant structured result labels', () => {
  assert.equal(resultLabel({ kind: 'answer' }), 'Answer');
  assert.equal(resultLabel({ kind: 'fallback' }), 'Fallback');
  assert.equal(resultLabel({ kind: 'handoff' }), 'Handoff');
});
