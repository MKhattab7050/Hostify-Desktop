import { test } from 'node:test';
import assert from 'node:assert/strict';
import { chatError, engineNotice, errorText, requestErrorText } from '../../src/ai/errors.ts';

test('a request error that is not a known code keeps its own message', () => {
    assert.equal(requestErrorText({ code: 'not_found', message: 'Conversation not found' }), 'Conversation not found');
    assert.equal(requestErrorText('Hosting engine is unavailable'), 'Hosting engine is unavailable');
    assert.equal(requestErrorText({ code: 'internal', message: 'database is locked' }), 'database is locked');
});

test('a request error with a known code gets its next step', () => {
    assert.equal(requestErrorText({ code: 'runtime_offline', message: 'x' }), chatError('runtime_offline'));
    assert.equal(requestErrorText({ code: 'engine_outdated', message: 'x' }), chatError('engine_outdated'));
});

test('the settings notice does not offer a retry for an outdated engine', () => {
    const outdated = engineNotice(chatError('engine_outdated'));
    assert.equal(outdated.title, 'This engine needs an update');
    assert.doesNotMatch(outdated.body, /try again/i);
    const shell = engineNotice('The running Hostify engine does not support this AI feature. More text.');
    assert.equal(shell.title, 'This engine needs an update');
    assert.match(engineNotice('Pipe closed').body, /try again/i);
});

test('unsupported engine features explain recovery and hosting impact', () => {
    const message = chatError('engine_outdated');
    assert.match(message, /tray app does not stop the engine/);
    assert.match(message, /replacing the engine interrupts hosting/);
    assert.notEqual(message, chatError('internal'));
});

test('structured engine compatibility errors keep the server explanation', () => {
    const message = 'The running engine does not support this AI feature.';
    assert.equal(errorText({ code: 'engine_outdated', message }), message);
});
