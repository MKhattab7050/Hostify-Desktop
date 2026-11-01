import { chromium } from 'playwright';
import assert from 'node:assert/strict';
const browser=await chromium.launch({channel:'msedge',headless:true});
const errors=[];let passed=0;
async function open(query=''){const ctx=await browser.newContext();await ctx.addInitScript(()=>localStorage.setItem('hostify-onboarded','1'));const p=await ctx.newPage();p.on('pageerror',e=>errors.push(String(e)));p.on('console',m=>{if(m.type()==='error' && !/favicon/.test(m.location().url))errors.push(m.text())});await p.goto((process.env.HOSTIFY_UI_URL??'http://localhost:4173/')+query);await p.getByRole('radio',{name:'AI Studio'}).click();return p;}
const nav=(p,name)=>p.getByRole('navigation',{name:'Main'}).getByRole('button',{name,exact:true}).click();
async function test(name,fn){try{await fn();console.log('ok   '+name);passed++;}catch(e){console.error('FAIL '+name,e);process.exitCode=1;}}
await test('workspace switch and missing Ollama',async()=>{const p=await open();await p.getByText('Ollama not found').waitFor();await p.getByRole('button',{name:'Check again'}).click();await p.context().close();});
await test('download confirmation, progress and cancellation',async()=>{const p=await open();await nav(p,'Models');await p.getByRole('button',{name:'Download',exact:true}).first().click();await p.getByRole('dialog').getByText(/Download size/).waitFor();await p.getByRole('dialog').getByRole('button',{name:'Download'}).click();await p.getByText(/Downloading:/).waitFor();await p.getByRole('button',{name:'Cancel download'}).click();await p.getByText('cancelled',{exact:true}).waitFor();await p.context().close();});
await test('chat streams and stops with Arabic direction',async()=>{const p=await open('?ai=ready');await nav(p,'Chat');await p.getByRole('button',{name:'New conversation'}).click();await p.getByLabel('Message').fill('Ù…Ø±Ø­Ø¨Ø§ Ø¨Ø§Ù„Ø¹Ø§Ù„Ù…');assert.equal(await p.getByLabel('Message').getAttribute('dir'),'auto');await p.getByRole('button',{name:'Send'}).click();await p.getByText('Ù…Ø±Ø­Ø¨Ø§ Ø¨Ø§Ù„Ø¹Ø§Ù„Ù…').waitFor();await p.getByRole('button',{name:'Stop'}).click();await p.getByText('stopped',{exact:true}).waitFor();await p.context().close();});
await test('chat menu keyboard and composer at 900x600',async()=>{const p=await open('?ai=ready');await p.setViewportSize({width:900,height:600});await nav(p,'Chat');await p.getByRole('button',{name:'Conversations',exact:true}).click();assert.equal(await p.getByPlaceholder('Search conversations').evaluate(e=>e.scrollWidth<=e.clientWidth),true);await p.getByRole('button',{name:'New conversation'}).click();assert.equal(await p.getByRole('button',{name:'Stop'}).count(),0);const composer=p.getByLabel('Message');const box=await composer.boundingBox();assert.ok(box && box.y+box.height<=600);const actions=p.getByRole('button',{name:'Conversation actions'});await actions.click();await p.getByRole('menuitem',{name:'Rename'}).waitFor();await p.keyboard.press('ArrowDown');assert.equal(await p.evaluate(()=>document.activeElement?.textContent),'Export Markdown');await p.keyboard.press('Escape');assert.equal(await actions.evaluate(e=>e===document.activeElement),true);await composer.fill('First');await composer.press('Shift+Enter');await composer.type('second');assert.equal(await composer.inputValue(),'First\nsecond');await composer.press('Enter');await p.getByRole('button',{name:'Stop'}).waitFor();await p.getByRole('button',{name:'Stop'}).click();await p.getByRole('button',{name:'Send'}).waitFor();await p.context().close();});
await test('assistant template, handoff, publish and evaluations', async () => {
  const p = await open('?ai=ready');
  await nav(p, 'Assistants');
  await p.getByRole('button', { name: 'Create assistant' }).click();
  await p.getByRole('button', { name: 'Customer support (recommended)' }).click();
  await p.getByLabel('Name', { exact: true }).fill('New support');
  await p.getByText('Saved', { exact: true }).waitFor();
  await p.getByRole('tab', { name: 'Test' }).click();
  await p.getByLabel('Test message').fill('I need a refund');
  await p.getByRole('button', { name: 'Send test' }).click();
  await p.getByText('Handoff', { exact: true }).waitFor();
  await p.getByRole('tab', { name: 'Versions' }).click();
  await p.getByRole('button', { name: 'Publish', exact: true }).click();
  await p.getByRole('dialog').getByRole('button', { name: 'Publish' }).click();
  await p.getByText(/Chat and API use published v1/).waitFor();
  await p.getByRole('tab', { name: 'Evaluate' }).click();
  await p.getByRole('button', { name: 'Add case' }).click();
  await p.getByLabel('Input').fill('refund');
  await p.getByLabel('Expected kind').selectOption('handoff');
  await p.getByRole('button', { name: 'Save case' }).click();
  await p.getByRole('button', { name: 'Run all' }).click();
  await p.getByText('Pass', { exact: true }).waitFor();
  await p.getByLabel('Expected kind').selectOption('answer');
  await p.getByRole('button', { name: 'Save case' }).click();
  await p.getByRole('button', { name: 'Run all' }).click();
  await p.getByText('Fail', { exact: true }).waitFor();
  await p.context().close();
});
await test('no console errors',async()=>assert.deepEqual(errors,[]));
await browser.close();console.log(`${passed} passed`);

