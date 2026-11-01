import { test } from 'node:test';
import assert from 'node:assert/strict';
import { resultLabel, templateConfig, testHistory, validateDraft } from '../../src/ai/assistants.ts';

test('a test run sends every usable turn and leaves out empty or failed replies', () => {
  const history = testHistory(
    [
      { role: 'user', content: 'first' },
      { role: 'assistant', content: 'reply' },
      { role: 'user', content: 'second' },
      { role: 'assistant', content: 'partial', incomplete: true },
      { role: 'assistant', content: '  ' },
    ],
    'third',
  );
  assert.deepEqual(history, [
    { role: 'user', content: 'first' },
    { role: 'assistant', content: 'reply' },
    { role: 'user', content: 'second' },
    { role: 'user', content: 'third' },
  ]);
});

test('assistant draft validation enforces model and parameter bounds', () => {
  const config = templateConfig('customer_support', 'installed');
  assert.deepEqual(validateDraft(config, ['installed'], 2048, 4096), []);
  config.params.numCtx = 4097;
  assert.match(validateDraft(config, ['installed'], 2048, 4096)[0], /Context size/);
  config.instructions = 'x'.repeat(8001);
  config.params = { temperature: 1.6, topP: -0.1, maxOutputTokens: 2049, numCtx: 0 };
  assert.equal(validateDraft(config, [], 2048, 4096).length, 6);
});

test('assistant structured result labels', () => {
  assert.equal(resultLabel({ kind: 'answer' }), 'Answer');
  assert.equal(resultLabel({ kind: 'fallback' }), 'Fallback');
  assert.equal(resultLabel({ kind: 'handoff' }), 'Handoff');
});
