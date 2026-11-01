import { test } from 'node:test';
import assert from 'node:assert/strict';
Object.defineProperty(globalThis, 'location', {value:{search:'?ai=partial'}, configurable:true});
const { chatError } = await import('../../src/ai/api.ts');
const { useAi } = await import('../../src/ai/store.ts');
test('chat errors give specific recovery steps',()=>{for(const code of ['runtime_offline','model_missing','insufficient_memory','queue_full','context_overflow','input_too_large','timeout','interrupted']) assert.notEqual(chatError(code),chatError('unknown'));});
test('partial refresh retains stale data while other resources succeed',async()=>{useAi.setState({hardware:{os:'previous',arch:'x64',ramTotalBytes:null,ramAvailableBytes:null,gpus:[],diskFreeBytes:null,diskPath:'',checkedAt:'',notes:[]},meta:{hardware:{at:1}}});await useAi.getState().refresh(['hardware','catalog']);const state=useAi.getState();assert.equal(state.hardware?.os,'previous');assert.equal(state.meta.hardware.at,1);assert.ok(state.meta.hardware.error);assert.ok(state.catalog?.length);assert.ok(state.meta.catalog.at);});

test('markdown escapes HTML and blocks unsafe links',async()=>{const React=await import('react');const {renderToStaticMarkup}=await import('react-dom/server');const {SafeMarkdown}=await import('../../src/ai/markdown.ts');const html=renderToStaticMarkup(React.createElement(SafeMarkdown,{text:'<script>alert(1)</script> [bad](javascript:alert) [good](https://example.com)'}));assert.match(html,/&lt;script&gt;/);assert.doesNotMatch(html,/<script>|href="javascript:/);assert.match(html,/rel="noopener noreferrer"/);});
