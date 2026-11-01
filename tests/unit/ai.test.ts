import { test } from 'node:test';
import assert from 'node:assert/strict';
Object.defineProperty(globalThis, 'location', {value:{search:'?ai=partial'}, configurable:true});
const { chatError } = await import('../../src/ai/api.ts');
const { useAi } = await import('../../src/ai/store.ts');
test('chat errors give specific recovery steps',()=>{for(const code of ['runtime_offline','model_missing','insufficient_memory','queue_full','context_overflow','input_too_large','timeout','interrupted']) assert.notEqual(chatError(code),chatError('unknown'));});
test('partial refresh retains stale data while other resources succeed',async()=>{useAi.setState({hardware:{os:'previous',arch:'x64',ramTotalBytes:null,ramAvailableBytes:null,gpus:[],diskFreeBytes:null,diskPath:'',checkedAt:'',notes:[]},meta:{hardware:{at:1}}});await useAi.getState().refresh(['hardware','catalog']);const state=useAi.getState();assert.equal(state.hardware?.os,'previous');assert.equal(state.meta.hardware.at,1);assert.ok(state.meta.hardware.error);assert.ok(state.catalog?.length);assert.ok(state.meta.catalog.at);});

test('markdown escapes HTML and blocks unsafe links',async()=>{const React=await import('react');const {renderToStaticMarkup}=await import('react-dom/server');const {SafeMarkdown}=await import('../../src/ai/markdown.ts');const html=renderToStaticMarkup(React.createElement(SafeMarkdown,{text:'<script>alert(1)</script> [bad](javascript:alert) [good](https://example.com)'}));assert.match(html,/&lt;script&gt;/);assert.doesNotMatch(html,/<script>|href="javascript:/);assert.match(html,/rel="noopener noreferrer"/);});

test('version metadata and assistant test events leave chat state alone', async () => {
  const { aiAssistantVersion, aiAssistantTest } = await import('../../src/ai/api.ts');
  const version = await aiAssistantVersion('support', 1);
  assert.equal(version.version, 1); assert.equal(version.config.model, 'qwen2.5:0.5b'); assert.ok(version.createdAt);
  await useAi.getState().boot();
  useAi.setState({ chatOp: 'chat-active', chatError: 'previous' });
  await aiAssistantTest('support', 'draft', [{ role: 'user', content: 'hello' }]);
  await new Promise(resolve => setTimeout(resolve, 350));
  assert.equal(useAi.getState().chatOp, 'chat-active'); assert.equal(useAi.getState().chatError, 'previous');
});
test('a completed chat cannot be marked active after its done event', async () => {
  const { call } = await import('../../src/ai/api.ts');
  const conversation = await call<{ id: string }>('ai_conversation_create', {});
  await useAi.getState().open(conversation.id);
  const run = await call<{ opId: string }>('ai_chat_send', { conversationId: conversation.id, content: 'hello' });
  await new Promise(resolve => setTimeout(resolve, 2000));
  useAi.getState().startChat(run.opId);
  assert.equal(useAi.getState().chatOp, undefined);
});
