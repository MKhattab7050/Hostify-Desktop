import { useEffect, useRef, useState } from 'react';
import { Button, Card, Confirm, Field, Pill, Tabs, tabPanelProps } from '../../components/ui';
import { aiAssistantCreate, aiAssistantDelete, aiAssistantPublish, aiAssistantRestore, aiAssistantTest, aiAssistantUpdateDraft, aiAssistants, aiEvalCaseDelete, aiEvalCases, aiEvalCaseUpsert, aiEvalRun, errorText, subscribe } from '../api';
import { resultLabel, validateDraft } from '../assistants';
import { Head, primary } from '../components/shared';
import { useAi } from '../store';
import type { Assistant, AssistantConfig, AssistantResult, EvalCase, EvalResult } from '../types';

type Tab = 'setup' | 'test' | 'evaluate' | 'versions';
const templates = [
  ['customer_support', 'Customer support'], ['internal_knowledge', 'Internal knowledge'],
  ['coding', 'Coding helper'], ['writing', 'Writing assistant'], ['blank', 'Blank'],
] as const;
const inputClass = 'w-full rounded-ctl border border-line bg-panel px-3 py-2 text-ink';

export function Assistants() {
  const { models, settings } = useAi();
  const [items, setItems] = useState<Assistant[]>([]);
  const [item, setItem] = useState<Assistant>();
  const [tab, setTab] = useState<Tab>('setup');
  const [creating, setCreating] = useState(false);
  const [save, setSave] = useState('Saved');
  const [error, setError] = useState('');
  const [confirm, setConfirm] = useState<'publish' | 'delete'>();
  const [note, setNote] = useState('');
  const [confirmation, setConfirmation] = useState('');
  const [target, setTarget] = useState<'draft' | number>('draft');
  const [message, setMessage] = useState('');
  const [output, setOutput] = useState('');
  const [result, setResult] = useState<AssistantResult>();
  const [running, setRunning] = useState(false);
  const [cases, setCases] = useState<EvalCase[]>([]);
  const [results, setResults] = useState<EvalResult[]>([]);
  const [reason, setReason] = useState('');
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const op = useRef('');
  const installed = models?.installed.map(model => model.name) ?? [];
  const errors = item ? validateDraft(item.draft, installed, settings?.maxOutputTokens ?? 2048) : [];
  const reload = async () => setItems(await aiAssistants());
  useEffect(() => { void aiAssistants().then(setItems).catch(e => setError(errorText(e))); }, []);
  useEffect(() => {
    const unsubs = [
      subscribe<{ opId: string; delta?: string; done?: boolean; result?: AssistantResult; error?: { message: string } }>('ai_chat', event => {
        if (event.opId !== op.current) return;
        if (event.delta) setOutput(previous => previous + event.delta);
        if (event.done || event.error) {
          setRunning(false);
          setResult(event.result);
          if (event.error) setError(event.error.message);
        }
      }),
      subscribe<{ opId: string; done?: boolean; results?: EvalResult[] }>('ai_eval', event => {
        if (event.opId !== op.current) return;
        if (event.done) { setResults(event.results ?? []); setRunning(false); }
      }),
    ];
    return () => { unsubs.forEach(promise => void promise.then(unsubscribe => unsubscribe())); };
  }, []);
  useEffect(() => () => clearTimeout(timer.current), []);
  const update = (next: Assistant) => {
    setItem(next);
    setSave('Unsaved');
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      setSave('Saving…');
      void aiAssistantUpdateDraft(next.id, next.draft, next.name, next.description).then(() => setSave('Saved')).catch(e => { setSave('Save failed'); setError(errorText(e)); });
    }, 400);
  };
  const change = (patch: Partial<AssistantConfig>) => item && update({ ...item, draft: { ...item.draft, ...patch } });
  const select = (selected: Assistant) => {
    setItem(selected);
    setTab('setup');
    setTarget('draft');
    setSave('Saved');
    setError('');
    setOutput('');
    setResult(undefined);
    void aiEvalCases(selected.id).then(setCases).catch(e => setError(errorText(e)));
  };
  const create = async (template: string, name: string) => {
    try {
      const created = await aiAssistantCreate(name, '', template);
      setCreating(false);
      select(created);
      await reload();
    } catch (e) { setError(errorText(e)); }
  };
  const runTest = async () => {
    if (!item || !message.trim()) return;
    setError(''); setOutput(''); setResult(undefined); setRunning(true);
    try { const started = await aiAssistantTest(item.id, target, [{ role: 'user', content: message }]); op.current = started.opId; }
    catch (e) { setRunning(false); setError(errorText(e)); }
  };
  const saveCase = async (test: EvalCase) => {
    if (!item) return;
    try { await aiEvalCaseUpsert(item.id, test); setCases(await aiEvalCases(item.id)); }
    catch (e) { setError(errorText(e)); }
  };
  const runEval = async () => {
    if (!item) return;
    setRunning(true); setResults([]); setError('');
    try { const started = await aiEvalRun(item.id, target); op.current = started.opId; }
    catch (e) { setRunning(false); setError(errorText(e)); }
  };
  const targetSelector = <label className="grid gap-1 text-sm">Test target<select className={inputClass} value={target} onChange={event => setTarget(event.target.value === 'draft' ? 'draft' : Number(event.target.value))}><option value="draft">Draft</option>{item?.versions.map(version => <option key={version.version} value={version.version}>Published v{version.version}</option>)}</select></label>;
  if (!item) return (
    <div>
      <Head title="Assistants" description="Configure, test and publish assistants for Chat and API." />
      {error && <p role="alert" className="mb-3 text-bad">{error}</p>}
      <Button className={primary} onClick={() => setCreating(!creating)}>Create assistant</Button>
      {creating && <Card className="my-4 p-4"><h2 className="font-semibold">Choose a template</h2><div className="mt-3 flex flex-wrap gap-2">{templates.map(([id, name], index) => <Button key={id} onClick={() => void create(id, name)}>{name}{index === 0 ? ' (recommended)' : ''}</Button>)}</div></Card>}
      {items.length === 0 ? <p className="mt-6 text-ink2">No assistants yet. Create one to get started.</p> : <div className="mt-5 grid gap-3">{items.map(assistant => <Card key={assistant.id} className="p-4"><button className="w-full text-left" onClick={() => select(assistant)}><div className="flex flex-wrap items-center justify-between gap-2"><strong>{assistant.name}</strong><Pill tone="idle">{assistant.publishedVersion === null ? 'Draft only' : assistant.draftHasChanges ? 'Draft has unpublished changes' : `Published v${assistant.publishedVersion}`}</Pill></div><p className="mt-1 text-sm text-ink2">{assistant.description || 'No description'}</p><p className="mt-2 text-sm text-ink3">Model: {assistant.draft.model || 'Not selected'}</p></button></Card>)}</div>}
    </div>
  );
  return (
    <div>
      <Button variant="ghost" disabled={save !== 'Saved'} onClick={() => { setItem(undefined); void reload(); }}>← Assistants</Button>
      <div className="mt-3 flex flex-wrap items-center justify-between gap-2"><Head title={item.name} description="Configure and test this assistant before publishing." /><span aria-live="polite" className="text-sm text-ink2">{save}</span></div>
      <Tabs label="Assistant editor" idBase="assistant" value={tab} onChange={setTab} tabs={(['setup', 'test', 'evaluate', 'versions'] as const).map(id => ({ id, label: id[0].toUpperCase() + id.slice(1) }))} />
      {error && <p role="alert" className="my-3 text-bad">{error}</p>}
      <div {...tabPanelProps('assistant', tab)} className="py-5">
        {tab === 'setup' && <div className="grid gap-5">
          <p className="rounded-ctl bg-panel2 p-3 text-sm">Instructions and knowledge guide the model; they don't retrain it.</p>
          <div className="grid gap-4 sm:grid-cols-2"><Field label="Name" dir="auto" value={item.name} onChange={event => update({ ...item, name: event.target.value })} /><Field label="Description" dir="auto" value={item.description} onChange={event => update({ ...item, description: event.target.value })} /></div>
          <label className="grid gap-1 text-sm">Model<select className={inputClass} value={item.draft.model} onChange={event => change({ model: event.target.value })}><option value="">Choose an installed model</option>{!installed.includes(item.draft.model) && item.draft.model && <option value={item.draft.model}>{item.draft.model} (missing)</option>}{installed.map(model => <option key={model}>{model}</option>)}</select></label>
          {!installed.includes(item.draft.model) && <p className="text-sm text-warn">The selected model is not installed. Install it before testing or publishing.</p>}
          <label className="grid gap-1 text-sm">Instructions<textarea dir="auto" className={inputClass} rows={5} maxLength={8000} value={item.draft.instructions} onChange={event => change({ instructions: event.target.value })} /><span className="text-ink3">{item.draft.instructions.length} / 8000 characters</span></label>
          <div className="grid gap-4 sm:grid-cols-2"><label className="grid gap-1 text-sm">Language<select className={inputClass} value={item.draft.language} onChange={event => change({ language: event.target.value })}>{[['auto', 'Automatic'], ['ar-EG', 'Egyptian Arabic'], ['ar', 'Arabic'], ['en', 'English']].map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select></label><label className="grid gap-1 text-sm">Tone<select className={inputClass} value={item.draft.tone} onChange={event => change({ tone: event.target.value as AssistantConfig['tone'] })}><option value="concise">Concise</option><option value="friendly">Friendly</option><option value="formal">Formal</option></select></label></div>
          <Field label="Scope" dir="auto" value={item.draft.scope} onChange={event => change({ scope: event.target.value })} />
          <Field label="Fallback message" dir="auto" value={item.draft.fallback.message} onChange={event => change({ fallback: { message: event.target.value } })} />
          <label className="flex items-center gap-2"><input type="checkbox" checked={item.draft.handoff.enabled} onChange={event => change({ handoff: { ...item.draft.handoff, enabled: event.target.checked } })} /> Enable handoff</label>
          {item.draft.handoff.enabled && <div className="grid gap-3"><span className="text-sm">Handoff reasons</span><div className="flex flex-wrap gap-2">{item.draft.handoff.when.map(value => <Button key={value} size="sm" onClick={() => change({ handoff: { ...item.draft.handoff, when: item.draft.handoff.when.filter(x => x !== value) } })}>{value} ×</Button>)}</div><div className="flex gap-2"><input aria-label="New handoff reason" className={inputClass} value={reason} onChange={event => setReason(event.target.value)} /><Button onClick={() => { if (reason.trim()) change({ handoff: { ...item.draft.handoff, when: [...item.draft.handoff.when, reason.trim()] } }); setReason(''); }}>Add reason</Button></div><Field label="Handoff message" dir="auto" value={item.draft.handoff.message} onChange={event => change({ handoff: { ...item.draft.handoff, message: event.target.value } })} /></div>}
          <div><strong className="text-sm">Knowledge sources</strong><p className="text-sm text-ink2">Available after Knowledge is set up</p></div>
          <details><summary className="cursor-pointer font-medium">Advanced</summary><div className="mt-3 grid gap-3 sm:grid-cols-2">{([['temperature', 'Temperature (0–1.5)', 0, 1.5, 0.1], ['topP', 'Top P (0–1)', 0, 1, 0.1], ['maxOutputTokens', `Max output tokens (1–${settings?.maxOutputTokens ?? 2048})`, 1, settings?.maxOutputTokens ?? 2048, 1], ['numCtx', 'Context size (minimum 1)', 1, undefined, 1]] as const).map(([key, label, min, max, step]) => <Field key={key} label={label} type="number" min={min} max={max} step={step} value={item.draft.params[key]} onChange={event => change({ params: { ...item.draft.params, [key]: Number(event.target.value) } })} />)}</div></details>
          <Button variant="danger" onClick={() => { setConfirmation(''); setConfirm('delete'); }}>Delete assistant</Button>
        </div>}
        {tab === 'test' && <div className="grid gap-4"><p className="text-sm text-ink2">This is a test. Messages here are not saved to Chat.</p>{targetSelector}{target === 'draft' && errors.map(message => <p key={message} className="text-sm text-warn">{message}</p>)}<label className="grid gap-1 text-sm">Test message<textarea dir="auto" className={inputClass} rows={3} value={message} onChange={event => setMessage(event.target.value)} /></label><div><Button className={primary} disabled={running || save !== 'Saved' || (target === 'draft' && errors.length > 0)} onClick={() => void runTest()}>Send test</Button></div>{(output || result) && <Card className="p-4"><p dir="auto">{output}</p>{result && <div className="mt-3"><Pill tone={result.kind === 'handoff' ? 'wait' : 'ok'}>{resultLabel(result)}</Pill>{(result.handoff?.reason || result.reason) && <p className="mt-2 text-sm">Reason: {result.handoff?.reason || result.reason}</p>}{result.handoff?.summary && <p className="text-sm">Summary: {result.handoff.summary}</p>}</div>}</Card>}</div>}
        {tab === 'evaluate' && <div className="grid gap-4"><p className="text-sm text-ink2">These checks look for words and markers. They don't prove an answer is correct.</p>{targetSelector}<div className="flex gap-2"><Button onClick={() => void saveCase({ id: '', input: '', expect: { kind: 'answer', mustInclude: [], mustNotInclude: [] } })}>Add case</Button><Button className={primary} disabled={running || save !== 'Saved' || cases.length === 0 || (target === 'draft' && errors.length > 0)} onClick={() => void runEval()}>Run all</Button></div>{cases.map(test => <EvalEditor key={test.id} test={test} result={results.find(value => value.caseId === test.id)} onSave={saveCase} onDelete={() => void aiEvalCaseDelete(item.id, test.id).then(() => aiEvalCases(item.id)).then(setCases).catch(e => setError(errorText(e)))} />)}</div>}
        {tab === 'versions' && <div className="grid gap-4"><p>Chat and API use {item.publishedVersion ? `published v${item.publishedVersion}` : 'a published version; none is published yet'}.</p>{errors.map(message => <p key={message} className="text-sm text-warn">{message}</p>)}<div><Button className={primary} disabled={errors.length > 0 || save !== 'Saved'} onClick={() => { setNote(''); setConfirm('publish'); }}>Publish</Button></div>{item.versions.map(version => <Card key={version.version} className="flex flex-wrap items-center justify-between gap-2 p-4"><div><strong>Version {version.version}</strong><p className="text-sm text-ink2">{new Date(version.createdAt).toLocaleString()} {version.note && `· ${version.note}`}</p></div><Button onClick={() => void aiAssistantRestore(item.id, version.version).then(restored => { setItem(restored); setSave('Saved'); }).catch(e => setError(errorText(e)))}>Restore to draft</Button></Card>)}</div>}
      </div>
      {confirm === 'publish' && <Confirm title="Publish assistant" action="Publish" onClose={() => setConfirm(undefined)} onConfirm={async () => { try { await aiAssistantPublish(item.id, note); const updated = (await aiAssistants()).find(value => value.id === item.id); if (updated) setItem(updated); setConfirm(undefined); } catch (e) { setError(errorText(e)); setConfirm(undefined); } }}><p>Publish this draft for Chat and API?</p><Field label="Version note (optional)" value={note} onChange={event => setNote(event.target.value)} /></Confirm>}
      {confirm === 'delete' && <Confirm title="Delete assistant" action="Delete assistant" onClose={() => setConfirm(undefined)} onConfirm={async () => { if (confirmation !== item.name) { setError('Assistant name does not match.'); return; } try { await aiAssistantDelete(item.id, confirmation); setConfirm(undefined); setItem(undefined); await reload(); } catch (e) { setError(errorText(e)); } }}><p>Type the assistant name to confirm: {item.name}</p><Field label="Assistant name" value={confirmation} onChange={event => setConfirmation(event.target.value)} /></Confirm>}
    </div>
  );
}

function EvalEditor({ test, result, onSave, onDelete }: { test: EvalCase; result?: EvalResult; onSave: (test: EvalCase) => Promise<void>; onDelete: () => void }) {
  const [draft, setDraft] = useState(test);
  return <Card className="grid gap-3 p-4"><Field label="Input" dir="auto" value={draft.input} onChange={event => setDraft({ ...draft, input: event.target.value })} /><label className="grid gap-1 text-sm">Expected kind<select className={inputClass} value={draft.expect.kind} onChange={event => setDraft({ ...draft, expect: { ...draft.expect, kind: event.target.value as AssistantResult['kind'] } })}><option value="answer">Answer</option><option value="fallback">Fallback</option><option value="handoff">Handoff</option></select></label><Field label="Must include (comma separated)" value={(draft.expect.mustInclude ?? []).join(', ')} onChange={event => setDraft({ ...draft, expect: { ...draft.expect, mustInclude: event.target.value.split(',').map(value => value.trim()).filter(Boolean) } })} /><Field label="Must not include (comma separated)" value={(draft.expect.mustNotInclude ?? []).join(', ')} onChange={event => setDraft({ ...draft, expect: { ...draft.expect, mustNotInclude: event.target.value.split(',').map(value => value.trim()).filter(Boolean) } })} /><div className="flex gap-2"><Button onClick={() => void onSave(draft)}>Save case</Button><Button variant="danger" onClick={onDelete}>Delete case</Button></div>{result && <div><Pill tone={result.passed ? 'ok' : 'bad'}>{result.passed ? 'Pass' : 'Fail'}</Pill>{result.checks.map((check, index) => <p className="text-sm" key={index}>{check.passed ? '✓' : '✗'} {check.name}: {check.detail}</p>)}<p dir="auto" className="text-sm text-ink2">{result.output}</p></div>}</Card>;
}

