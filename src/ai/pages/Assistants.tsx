import { useEffect, useRef, useState } from 'react';
import { Button, Card, Confirm, Field, Pill, Tabs, tabPanelProps } from '../../components/ui';
import {
  aiChatStop,
  aiAssistantCreate,
  aiAssistantDelete,
  aiAssistantPublish,
  aiAssistantRestore,
  aiAssistantTest,
  aiAssistantUpdateDraft,
  aiAssistants,
  aiEvalCaseDelete,
  aiEvalCases,
  aiEvalCaseUpsert,
  aiEvalRun,
  aiEvalRuns,
  errorText,
  subscribe,
} from '../api';
import { resultLabel, testHistory, validateDraft } from '../assistants';
import { KnowledgePicker } from '../components/KnowledgePicker';
import { References } from '../components/References';
import { Head, primary } from '../components/shared';
import { useAi } from '../store';
import type {
  Assistant,
  AssistantConfig,
  AssistantResult,
  AiChatEvent,
  AiEvalEvent,
  EvalCase,
  EvalResult,
  EvalRun,
  RetrievalInfo,
} from '../types';

type Tab = 'setup' | 'test' | 'evaluate' | 'versions';
type Turn = { role: 'user' | 'assistant'; content: string; result?: AssistantResult; incomplete?: boolean; retrieval?: RetrievalInfo };
type RunEvent = { type: 'chat'; event: AiChatEvent } | { type: 'eval'; event: AiEvalEvent };

const templates = [
  ['customer_support', 'Customer support'],
  ['internal_knowledge', 'Internal knowledge'],
  ['coding', 'Coding helper'],
  ['writing', 'Writing assistant'],
  ['blank', 'Blank'],
] as const;
const languages = [
  ['auto', 'Automatic'],
  ['ar-EG', 'Egyptian Arabic'],
  ['ar', 'Arabic'],
  ['en', 'English'],
] as const;
const inputClass = 'w-full rounded-ctl border border-line bg-panel px-3 py-2 text-ink';

const markLastIncomplete = (turns: Turn[]) =>
  turns.map((turn, index) => (index === turns.length - 1 ? { ...turn, incomplete: true } : turn));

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
  const [turns, setTurns] = useState<Turn[]>([]);
  const [newCase, setNewCase] = useState(false);
  const [progress, setProgress] = useState('');
  const [runStatus, setRunStatus] = useState('');
  const [running, setRunning] = useState(false);
  const [cases, setCases] = useState<EvalCase[]>([]);
  const [results, setResults] = useState<EvalResult[]>([]);
  const [evalModel, setEvalModel] = useState('');
  const [pastRuns, setPastRuns] = useState<EvalRun[]>([]);
  const [reason, setReason] = useState('');
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const op = useRef('');
  const starting = useRef(false);
  const buffered = useRef<RunEvent[]>([]);
  const handleEvent = useRef<(entry: RunEvent) => void>(() => {});

  handleEvent.current = entry => {
    // Events can arrive before the call that started the run returns its opId.
    if (!op.current && starting.current) {
      buffered.current.push(entry);
      return;
    }
    if (entry.event.opId !== op.current) return;
    if (entry.type === 'chat') {
      const chat = entry.event;
      if (chat.delta || chat.result) {
        setTurns(previous =>
          previous.map((turn, index) =>
            index === previous.length - 1 && turn.role === 'assistant'
              ? { ...turn, content: turn.content + (chat.delta ?? ''), result: chat.result ?? turn.result, retrieval: chat.retrieval ?? turn.retrieval }
              : turn,
          ),
        );
      }
      if (chat.done) {
        if (chat.status !== 'complete') setTurns(markLastIncomplete);
        setRunning(false);
        op.current = '';
        if (chat.error) setError(chat.error.message);
      }
      return;
    }
    const evaluation = entry.event;
    if (evaluation.result) {
      const result = evaluation.result;
      setResults(previous => [...previous.filter(value => value.caseId !== result.caseId), result]);
    }
    if (evaluation.index !== undefined && evaluation.total !== undefined) {
      setProgress(`Case ${evaluation.index + 1} of ${evaluation.total}`);
    }
    if (evaluation.done) {
      setResults(evaluation.results ?? []);
      setRunning(false);
      op.current = '';
      setRunStatus(
        evaluation.status === 'stopped' ? 'Run stopped.' : evaluation.status === 'failed' ? 'Run failed.' : 'Run complete.',
      );
      if (evaluation.error) setError(evaluation.error.message);
      if (item) void aiEvalRuns(item.id).then(setPastRuns).catch(() => undefined);
    }
  };

  const begin = () => {
    op.current = '';
    buffered.current = [];
    starting.current = true;
  };
  const started = (opId: string) => {
    op.current = opId;
    starting.current = false;
    const events = buffered.current;
    buffered.current = [];
    events.filter(entry => entry.event.opId === opId).forEach(entry => handleEvent.current(entry));
  };
  const abandon = () => {
    starting.current = false;
    buffered.current = [];
    setRunning(false);
  };

  // A model that only produces embeddings cannot answer, so it is not offered to an assistant.
  const installed = models?.installed
    .filter(model => {
      const declared = model.capabilities?.declared;
      return !declared || !declared.includes('embedding') || declared.includes('completion');
    })
    .map(model => model.name) ?? [];
  const maxOutputTokens = settings?.maxOutputTokens ?? 2048;
  const maxCtx = settings?.numCtx ?? 4096;
  const errors = item ? validateDraft(item.draft, installed, maxOutputTokens, maxCtx) : [];
  const reload = async () => setItems(await aiAssistants());

  useEffect(() => {
    void aiAssistants()
      .then(setItems)
      .catch(e => setError(errorText(e)));
  }, []);
  useEffect(() => {
    const unsubs = [
      subscribe<AiChatEvent>('ai_chat', event => handleEvent.current({ type: 'chat', event })),
      subscribe<AiEvalEvent>('ai_eval', event => handleEvent.current({ type: 'eval', event })),
    ];
    return () => {
      unsubs.forEach(promise => void promise.then(unsubscribe => unsubscribe()));
    };
  }, []);
  useEffect(() => () => clearTimeout(timer.current), []);

  const update = (next: Assistant) => {
    setItem(next);
    setSave('Unsaved');
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      setSave('Saving…');
      void aiAssistantUpdateDraft(next.id, next.draft, next.name, next.description)
        .then(() => setSave('Saved'))
        .catch(e => {
          setSave('Save failed');
          setError(errorText(e));
        });
    }, 400);
  };
  const change = (patch: Partial<AssistantConfig>) => item && update({ ...item, draft: { ...item.draft, ...patch } });
  const resetRun = () => {
    setTurns([]);
    setMessage('');
    setResults([]);
    setProgress('');
    setRunStatus('');
  };
  const select = (selected: Assistant) => {
    setItem(selected);
    setTab('setup');
    setTarget('draft');
    setSave('Saved');
    setError('');
    setNewCase(false);
    resetRun();
    setEvalModel('');
    setPastRuns([]);
    void aiEvalCases(selected.id)
      .then(setCases)
      .catch(e => setError(errorText(e)));
    void aiEvalRuns(selected.id).then(setPastRuns).catch(() => undefined);
  };
  const create = async (template: string, name: string) => {
    try {
      const created = await aiAssistantCreate(name, '', template);
      setCreating(false);
      select(created);
      await reload();
    } catch (e) {
      setError(errorText(e));
    }
  };
  const runTest = async () => {
    if (!item || !message.trim()) return;
    const history = testHistory(turns, message);
    setTurns([...history, { role: 'assistant', content: '' }]);
    setMessage('');
    setError('');
    setRunning(true);
    begin();
    try {
      const run = await aiAssistantTest(item.id, target, history);
      started(run.opId);
    } catch (e) {
      abandon();
      setTurns(markLastIncomplete);
      setError(errorText(e));
    }
  };
  const saveCase = async (test: EvalCase) => {
    if (!item) return;
    try {
      const { id, ...fields } = test;
      await aiEvalCaseUpsert(item.id, id ? test : fields);
      setCases(await aiEvalCases(item.id));
      setNewCase(false);
    } catch (e) {
      setError(errorText(e));
    }
  };
  const deleteCase = (id: string) => {
    if (!item) return;
    void aiEvalCaseDelete(item.id, id)
      .then(() => aiEvalCases(item.id))
      .then(setCases)
      .catch(e => setError(errorText(e)));
  };
  const runEval = async () => {
    if (!item) return;
    setRunning(true);
    setResults([]);
    setError('');
    setProgress('');
    setRunStatus('');
    begin();
    try {
      const run = await aiEvalRun(item.id, target, evalModel || undefined);
      started(run.opId);
    } catch (e) {
      abandon();
      setRunStatus('Run failed.');
      setError(errorText(e));
    }
  };
  const stop = () => {
    if (op.current) void aiChatStop(op.current).catch(e => setError(errorText(e)));
  };
  const restore = (version: number) => {
    if (!item) return;
    void aiAssistantRestore(item.id, version)
      .then(restored => {
        setItem(restored);
        setSave('Saved');
      })
      .catch(e => setError(errorText(e)));
  };
  const publish = async () => {
    if (!item) return;
    try {
      setItem(await aiAssistantPublish(item.id, note));
    } catch (e) {
      setError(errorText(e));
    }
    setConfirm(undefined);
  };
  const remove = async () => {
    if (!item) return;
    if (confirmation !== item.name) {
      setError('Assistant name does not match.');
      return;
    }
    try {
      await aiAssistantDelete(item.id, confirmation);
      setConfirm(undefined);
      setItem(undefined);
      await reload();
    } catch (e) {
      setError(errorText(e));
    }
  };

  const targetSelector = (
    <label className="grid gap-1 text-sm">
      Test target
      <select
        className={inputClass}
        value={target}
        disabled={running}
        onChange={event => {
          setTarget(event.target.value === 'draft' ? 'draft' : Number(event.target.value));
          resetRun();
        }}
      >
        <option value="draft">Draft</option>
        {item?.versions.map(version => (
          <option key={version.version} value={version.version}>
            Published v{version.version}
          </option>
        ))}
      </select>
    </label>
  );

  if (!item) {
    return (
      <div>
        <Head title="Assistants" description="Configure, test and publish assistants for Chat and API." />
        {error && (
          <p role="alert" className="mb-3 text-bad">
            {error}
          </p>
        )}
        <Button className={primary} onClick={() => setCreating(!creating)}>
          Create assistant
        </Button>
        {creating && (
          <Card className="my-4 p-4">
            <h2 className="font-semibold">Choose a template</h2>
            <div className="mt-3 flex flex-wrap gap-2">
              {templates.map(([id, name], index) => (
                <Button key={id} onClick={() => void create(id, name)}>
                  {name}
                  {index === 0 ? ' (recommended)' : ''}
                </Button>
              ))}
            </div>
          </Card>
        )}
        {items.length === 0 ? (
          <p className="mt-6 text-ink2">No assistants yet. Create one to get started.</p>
        ) : (
          <div className="mt-5 grid gap-3">
            {items.map(assistant => (
              <Card key={assistant.id} className="p-4">
                <button className="w-full text-left" onClick={() => select(assistant)}>
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <strong>{assistant.name}</strong>
                    <Pill tone="idle">
                      {assistant.publishedVersion === null
                        ? 'Draft only'
                        : assistant.draftHasChanges
                          ? 'Draft has unpublished changes'
                          : `Published v${assistant.publishedVersion}`}
                    </Pill>
                  </div>
                  <p className="mt-1 text-sm text-ink2">{assistant.description || 'No description'}</p>
                  <p className="mt-2 text-sm text-ink3">Model: {assistant.draft.model || 'Not selected'}</p>
                </button>
              </Card>
            ))}
          </div>
        )}
      </div>
    );
  }

  const params = [
    ['temperature', 'Temperature (0–1.5)', 0, 1.5, 0.1],
    ['topP', 'Top P (0–1)', 0, 1, 0.1],
    ['maxOutputTokens', `Max output tokens (1–${maxOutputTokens})`, 1, maxOutputTokens, 1],
    ['numCtx', `Context size (1–${maxCtx})`, 1, maxCtx, 1],
  ] as const;
  const runBlocked = running || save !== 'Saved' || (target === 'draft' && errors.length > 0);

  return (
    <div>
      <Button
        variant="ghost"
        disabled={running || save !== 'Saved'}
        onClick={() => {
          setItem(undefined);
          void reload();
        }}
      >
        ← Assistants
      </Button>
      <div className="mt-3 flex flex-wrap items-center justify-between gap-2">
        <Head title={item.name} description="Configure and test this assistant before publishing." />
        <span aria-live="polite" className="text-sm text-ink2">
          {save}
        </span>
      </div>
      <Tabs
        label="Assistant editor"
        idBase="assistant"
        value={tab}
        onChange={setTab}
        tabs={(['setup', 'test', 'evaluate', 'versions'] as const).map(id => ({
          id,
          label: id[0].toUpperCase() + id.slice(1),
        }))}
      />
      {error && (
        <p role="alert" className="my-3 text-bad">
          {error}
        </p>
      )}
      <div {...tabPanelProps('assistant', tab)} className="py-5">
        {tab === 'setup' && (
          <div className="grid gap-5">
            <p className="rounded-ctl bg-panel2 p-3 text-sm">
              Instructions and knowledge guide the model; they don't retrain it.
            </p>
            <div className="grid gap-4 sm:grid-cols-2">
              <Field
                label="Name"
                dir="auto"
                value={item.name}
                onChange={event => update({ ...item, name: event.target.value })}
              />
              <Field
                label="Description"
                dir="auto"
                value={item.description}
                onChange={event => update({ ...item, description: event.target.value })}
              />
            </div>
            <label className="grid gap-1 text-sm">
              Model
              <select
                className={inputClass}
                value={item.draft.model}
                onChange={event => change({ model: event.target.value })}
              >
                <option value="">Choose an installed model</option>
                {!installed.includes(item.draft.model) && item.draft.model && (
                  <option value={item.draft.model}>{item.draft.model} (missing)</option>
                )}
                {installed.map(model => (
                  <option key={model}>{model}</option>
                ))}
              </select>
            </label>
            {!installed.includes(item.draft.model) && (
              <p className="text-sm text-warn">
                The selected model is not installed. Install it before testing or publishing.
              </p>
            )}
            <label className="grid gap-1 text-sm">
              Instructions
              <textarea
                dir="auto"
                className={inputClass}
                rows={5}
                maxLength={8000}
                value={item.draft.instructions}
                onChange={event => change({ instructions: event.target.value })}
              />
              <span className="text-ink3">{item.draft.instructions.length} / 8000 characters</span>
            </label>
            <div className="grid gap-4 sm:grid-cols-2">
              <label className="grid gap-1 text-sm">
                Language
                <select
                  className={inputClass}
                  value={item.draft.language}
                  onChange={event => change({ language: event.target.value })}
                >
                  {languages.map(([value, label]) => (
                    <option key={value} value={value}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
              <label className="grid gap-1 text-sm">
                Tone
                <select
                  className={inputClass}
                  value={item.draft.tone}
                  onChange={event => change({ tone: event.target.value as AssistantConfig['tone'] })}
                >
                  <option value="concise">Concise</option>
                  <option value="friendly">Friendly</option>
                  <option value="formal">Formal</option>
                </select>
              </label>
            </div>
            <Field
              label="Scope"
              dir="auto"
              value={item.draft.scope}
              onChange={event => change({ scope: event.target.value })}
            />
            <Field
              label="Fallback message"
              dir="auto"
              value={item.draft.fallback.message}
              onChange={event => change({ fallback: { message: event.target.value } })}
            />
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={item.draft.handoff.enabled}
                onChange={event => change({ handoff: { ...item.draft.handoff, enabled: event.target.checked } })}
              />{' '}
              Enable handoff
            </label>
            {item.draft.handoff.enabled && (
              <div className="grid gap-3">
                <span className="text-sm">Handoff reasons</span>
                <div className="flex flex-wrap gap-2">
                  {item.draft.handoff.when.map(value => (
                    <Button
                      key={value}
                      size="sm"
                      onClick={() =>
                        change({
                          handoff: { ...item.draft.handoff, when: item.draft.handoff.when.filter(x => x !== value) },
                        })
                      }
                    >
                      {value} ×
                    </Button>
                  ))}
                </div>
                <div className="flex gap-2">
                  <input
                    aria-label="New handoff reason"
                    className={inputClass}
                    value={reason}
                    onChange={event => setReason(event.target.value)}
                  />
                  <Button
                    onClick={() => {
                      if (reason.trim()) {
                        change({ handoff: { ...item.draft.handoff, when: [...item.draft.handoff.when, reason.trim()] } });
                      }
                      setReason('');
                    }}
                  >
                    Add reason
                  </Button>
                </div>
                <Field
                  label="Handoff message"
                  dir="auto"
                  value={item.draft.handoff.message}
                  onChange={event => change({ handoff: { ...item.draft.handoff, message: event.target.value } })}
                />
              </div>
            )}
            <KnowledgePicker draft={item.draft} change={change} />
            <details>
              <summary className="cursor-pointer font-medium">Advanced</summary>
              <div className="mt-3 grid gap-3 sm:grid-cols-2">
                {params.map(([key, label, min, max, step]) => (
                  <Field
                    key={key}
                    label={label}
                    type="number"
                    min={min}
                    max={max}
                    step={step}
                    value={item.draft.params[key]}
                    onChange={event => change({ params: { ...item.draft.params, [key]: Number(event.target.value) } })}
                  />
                ))}
              </div>
            </details>
            <Button
              variant="danger"
              onClick={() => {
                setConfirmation('');
                setConfirm('delete');
              }}
            >
              Delete assistant
            </Button>
          </div>
        )}
        {tab === 'test' && (
          <div className="grid gap-4">
            <p className="text-sm text-ink2">This is a test. Messages here are not saved to Chat.</p>
            {targetSelector}
            {target === 'draft' &&
              errors.map(text => (
                <p key={text} className="text-sm text-warn">
                  {text}
                </p>
              ))}
            {turns.map((turn, index) => (
              <Card key={index} className="p-4">
                <strong>{turn.role === 'user' ? 'You' : 'Assistant'}</strong>
                <p dir="auto">{turn.content}</p>
                {turn.result && (
                  <div className="mt-3">
                    <Pill tone={turn.result.kind === 'handoff' ? 'wait' : 'ok'}>{resultLabel(turn.result)}</Pill>
                    {(turn.result.handoff?.reason || turn.result.reason) && (
                      <p className="mt-2 text-sm">Reason: {turn.result.handoff?.reason || turn.result.reason}</p>
                    )}
                    {turn.result.handoff?.summary && <p className="text-sm">Summary: {turn.result.handoff.summary}</p>}
                  </div>
                )}
                {turn.retrieval && <References retrieval={turn.retrieval} generating={running && index === turns.length - 1} />}
              </Card>
            ))}
            <label className="grid gap-1 text-sm">
              Test message
              <textarea
                dir="auto"
                className={inputClass}
                rows={3}
                value={message}
                onChange={event => setMessage(event.target.value)}
              />
            </label>
            <div className="flex gap-2">
              <Button className={primary} disabled={runBlocked} onClick={() => void runTest()}>
                Send test
              </Button>
              <Button
                disabled={running}
                onClick={() => {
                  setTurns([]);
                  setMessage('');
                }}
              >
                Clear
              </Button>
              {running && <Button onClick={stop}>Stop</Button>}
            </div>
          </div>
        )}
        {tab === 'evaluate' && (
          <div className="grid gap-4">
            <p className="text-sm text-ink2">
              These checks look for words and markers. They don't prove an answer is correct.
            </p>
            {targetSelector}
            <label className="grid gap-1 text-sm font-medium">
              Model for this run
              <select
                className="ai-input"
                dir="ltr"
                value={evalModel}
                onChange={event => setEvalModel(event.target.value)}
              >
                <option value="">The assistant's model</option>
                {installed.map(name => <option key={name} value={name}>{name}</option>)}
              </select>
            </label>
            <div className="flex gap-2">
              <Button disabled={newCase} onClick={() => setNewCase(true)}>
                Add case
              </Button>
              <Button className={primary} disabled={runBlocked || cases.length === 0} onClick={() => void runEval()}>
                Run all
              </Button>
              {running && <Button onClick={stop}>Stop</Button>}
            </div>
            {(progress || runStatus) && (
              <p role="status">
                {progress} {runStatus}
              </p>
            )}
            {newCase && (
              <EvalEditor
                test={{ id: '', input: '', expect: { kind: 'answer', mustInclude: [], mustNotInclude: [] } }}
                onSave={saveCase}
                onDelete={() => setNewCase(false)}
              />
            )}
            {cases.map(test => (
              <EvalEditor
                key={test.id}
                test={test}
                result={results.find(value => value.caseId === test.id)}
                onSave={saveCase}
                onDelete={() => deleteCase(test.id)}
              />
            ))}
            {pastRuns.length > 0 && (
              <section className="grid gap-2" aria-label="Past runs">
                <h3 className="font-semibold">Past runs</h3>
                {pastRuns.slice(0, 10).map(past => {
                  const passed = past.results.filter(result => result.passed).length;
                  return (
                    <div key={past.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm" data-testid="eval-run">
                      <span dir="ltr">{new Date(past.createdAt).toLocaleString()}</span>
                      <span dir="ltr" className="break-all">{past.model}</span>
                      <span>{past.assistantVersion ? `v${past.assistantVersion}` : 'Draft'}</span>
                      <span>{passed} of {past.results.length} passed</span>
                      {past.status !== 'complete' && <span className="text-bad">{past.status === 'stopped' ? 'Stopped' : 'Failed'}</span>}
                    </div>
                  );
                })}
              </section>
            )}
          </div>
        )}
        {tab === 'versions' && (
          <div className="grid gap-4">
            <p>
              Chat and API use{' '}
              {item.publishedVersion ? `published v${item.publishedVersion}` : 'a published version; none is published yet'}.
            </p>
            {errors.map(text => (
              <p key={text} className="text-sm text-warn">
                {text}
              </p>
            ))}
            <div>
              <Button
                className={primary}
                disabled={errors.length > 0 || save !== 'Saved'}
                onClick={() => {
                  setNote('');
                  setConfirm('publish');
                }}
              >
                Publish
              </Button>
            </div>
            {item.versions.map(version => (
              <Card key={version.version} className="flex flex-wrap items-center justify-between gap-2 p-4">
                <div>
                  <strong>Version {version.version}</strong>
                  <p className="text-sm text-ink2">
                    {new Date(version.createdAt).toLocaleString()} {version.note && `· ${version.note}`}
                  </p>
                </div>
                <Button onClick={() => restore(version.version)}>Restore to draft</Button>
              </Card>
            ))}
          </div>
        )}
      </div>
      {confirm === 'publish' && (
        <Confirm title="Publish assistant" action="Publish" onClose={() => setConfirm(undefined)} onConfirm={publish}>
          <p>Publish this draft for Chat and API?</p>
          <Field label="Version note (optional)" value={note} onChange={event => setNote(event.target.value)} />
        </Confirm>
      )}
      {confirm === 'delete' && (
        <Confirm
          title="Delete assistant"
          action="Delete assistant"
          onClose={() => setConfirm(undefined)}
          onConfirm={remove}
        >
          <p>Type the assistant name to confirm: {item.name}</p>
          <Field label="Assistant name" value={confirmation} onChange={event => setConfirmation(event.target.value)} />
        </Confirm>
      )}
    </div>
  );
}

const parseWords = (text: string) =>
  text
    .split(',')
    .map(value => value.trim())
    .filter(Boolean);

function EvalEditor({
  test,
  result,
  onSave,
  onDelete,
}: {
  test: EvalCase;
  result?: EvalResult;
  onSave: (test: EvalCase) => Promise<void>;
  onDelete: () => void;
}) {
  const [draft, setDraft] = useState(test);
  // Raw text, parsed on save, so a comma can be typed.
  const [mustInclude, setMustInclude] = useState((test.expect.mustInclude ?? []).join(', '));
  const [mustNotInclude, setMustNotInclude] = useState((test.expect.mustNotInclude ?? []).join(', '));
  const [inputError, setInputError] = useState(false);
  const submit = () => {
    if (!draft.input.trim()) {
      setInputError(true);
      return;
    }
    setInputError(false);
    void onSave({
      ...draft,
      expect: { ...draft.expect, mustInclude: parseWords(mustInclude), mustNotInclude: parseWords(mustNotInclude) },
    });
  };
  return (
    <Card className="grid gap-3 p-4">
      <Field
        label="Input"
        dir="auto"
        value={draft.input}
        onChange={event => setDraft({ ...draft, input: event.target.value })}
      />
      <label className="grid gap-1 text-sm">
        Expected kind
        <select
          className={inputClass}
          value={draft.expect.kind}
          onChange={event =>
            setDraft({ ...draft, expect: { ...draft.expect, kind: event.target.value as AssistantResult['kind'] } })
          }
        >
          <option value="answer">Answer</option>
          <option value="fallback">Fallback</option>
          <option value="handoff">Handoff</option>
        </select>
      </label>
      <Field
        label="Must include (comma separated)"
        value={mustInclude}
        onChange={event => setMustInclude(event.target.value)}
      />
      <Field
        label="Must not include (comma separated)"
        value={mustNotInclude}
        onChange={event => setMustNotInclude(event.target.value)}
      />
      <div className="flex gap-2">
        <Button onClick={submit}>Save case</Button>
        <Button variant="danger" onClick={onDelete}>
          Delete case
        </Button>
      </div>
      {inputError && (
        <p role="alert" className="text-sm text-bad">
          Input is required.
        </p>
      )}
      {result && (
        <div>
          <Pill tone={result.passed ? 'ok' : 'bad'}>{result.passed ? 'Pass' : 'Fail'}</Pill>
          {result.checks.map((check, index) => (
            <p className="text-sm" key={index}>
              {check.passed ? '✓' : '✗'} {check.name}: {check.detail}
            </p>
          ))}
          <p dir="auto" className="text-sm text-ink2">
            {result.output}
          </p>
        </div>
      )}
    </Card>
  );
}
