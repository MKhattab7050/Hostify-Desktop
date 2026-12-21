import { useCallback, useEffect, useState } from 'react';
import { Button, Card, Confirm, Disclosure, Field, Modal, Notice, Pill, SectionTitle, Select, Switch, Tabs, fmtAgo, tabPanelProps } from '../../components/ui';
import {
  aiApiKeyCreate,
  aiApiKeyRevoke,
  aiApiKeyRotate,
  aiApiKeys,
  aiApiUsage,
  aiAssistants,
  aiGatewayConfigure,
  aiGatewayStatus,
} from '../api';
import { requestErrorText } from '../errors';
import { Head, primary } from '../components/shared';
import { buildExample, type ExampleLanguage } from '../gatewayExamples';
import { useAi } from '../store';
import type { ApiKey, ApiKeyInput, ApiUsageRow, Assistant, GatewayStatus } from '../types';

const EXPIRY = [
  { value: 'never', label: 'Never', days: 0 },
  { value: '30', label: '30 days', days: 30 },
  { value: '90', label: '90 days', days: 90 },
  { value: '365', label: '1 year', days: 365 },
];

async function copy(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

/** Technical strings stay left to right, even inside Arabic text. */
function Code({ children }: { children: string }) {
  return <code dir="ltr" className="break-all rounded bg-panel2 px-1.5 py-0.5 text-[13px]">{children}</code>;
}

function gatewayPill(status: GatewayStatus) {
  if (status.state === 'failed') return <Pill tone="bad">Could not start</Pill>;
  if (status.state === 'stopped') return <Pill tone="idle">Off</Pill>;
  return status.ready ? <Pill tone="ok">Running</Pill> : <Pill tone="wait">Running, model runtime offline</Pill>;
}

function GatewayCard({ status, onChange }: { status: GatewayStatus; onChange: (next: GatewayStatus) => void }) {
  const [port, setPort] = useState(String(status.port));
  const [origins, setOrigins] = useState(status.corsOrigins.join('\n'));
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const portNumber = Number(port);
  const portError = Number.isInteger(portNumber) && portNumber >= 1024 && portNumber <= 65535 ? '' : 'Use a port from 1024 to 65535.';
  const apply = async (enabled: boolean) => {
    if (portError) return;
    setBusy(true);
    setError('');
    try {
      onChange(await aiGatewayConfigure({
        enabled,
        port: portNumber,
        corsOrigins: origins.split('\n').map(origin => origin.trim()).filter(Boolean),
      }));
    } catch (e) {
      setError(requestErrorText(e));
    } finally {
      setBusy(false);
    }
  };
  const changed = port !== String(status.port) || origins !== status.corsOrigins.join('\n');
  return (
    <Card className="mb-6 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-[17px] font-semibold">Gateway</h2>
        {gatewayPill(status)}
      </div>
      <Switch
        label="Enable local gateway"
        desc="Stopping it cancels API requests in progress. Hosted websites and Ollama keep running."
        on={status.enabled}
        disabled={busy}
        onChange={value => void apply(value)}
      />
      {error && <Notice tone="bad" title="Gateway not changed" className="mb-3">{error}</Notice>}
      {status.state === 'failed' && status.error && (
        <Notice tone="bad" title="The gateway could not start" className="mb-3">
          {requestErrorText(status.error)}
        </Notice>
      )}
      <p className="mb-3 text-sm">Address: <Code>{status.url}</Code></p>
      {status.state === 'running' && !status.runtimeReachable && (
        <Notice tone="warn" title="Ollama is not reachable" className="mb-3">
          The gateway answers, but inference requests will fail until Ollama is running.
        </Notice>
      )}
      <div className="grid gap-3 sm:max-w-[320px]">
        <Field
          label="Port"
          inputMode="numeric"
          dir="ltr"
          value={port}
          error={portError}
          onChange={event => setPort(event.target.value)}
        />
      </div>
      <Disclosure title="Browser access" className="mt-3">
        <label className="mt-2 grid gap-1.5 text-sm">
          Allowed origins, one per line
          <textarea
            dir="ltr"
            rows={3}
            className="rounded-ctl border border-line bg-panel p-2 font-mono text-[13px]"
            value={origins}
            placeholder="http://localhost:3000"
            onChange={event => setOrigins(event.target.value)}
          />
        </label>
        <p className="mt-1 text-sm text-ink2">
          Empty blocks all browser requests. Call the gateway from your backend, and keep keys out of browser code.
        </p>
      </Disclosure>
      {changed && (
        <Button className={`mt-3 ${primary}`} size="sm" busy={busy} disabled={!!portError} onClick={() => void apply(status.enabled)}>
          Save gateway settings
        </Button>
      )}
    </Card>
  );
}

function CreateKeyDialog({ assistants, onClose, onCreated }: {
  assistants: Assistant[];
  onClose: () => void;
  onCreated: (secret: string, name: string) => void;
}) {
  const models = useAi(state => state.models);
  const installed = models?.installed.map(model => model.name) ?? [];
  const published = assistants.filter(assistant => assistant.publishedVersion != null);
  const [name, setName] = useState('');
  const [selected, setSelected] = useState<string[]>([]);
  const [raw, setRaw] = useState<string[]>([]);
  const [expiry, setExpiry] = useState('never');
  const [rate, setRate] = useState('60');
  const [concurrent, setConcurrent] = useState('2');
  const [touched, setTouched] = useState(false);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const nameError = touched && !name.trim() ? 'Enter a name.' : '';
  const scopeError = touched && selected.length === 0 && raw.length === 0 ? 'Choose at least one assistant.' : '';
  const toggle = (list: string[], value: string) => list.includes(value) ? list.filter(item => item !== value) : [...list, value];
  const submit = async () => {
    setTouched(true);
    if (!name.trim() || (selected.length === 0 && raw.length === 0)) return;
    const days = EXPIRY.find(option => option.value === expiry)?.days ?? 0;
    const input: ApiKeyInput = {
      name: name.trim(),
      assistantIds: selected,
      rawModels: raw,
      expiresAt: days ? new Date(Date.now() + days * 86400000).toISOString() : null,
      ratePerMinute: Number(rate),
      maxConcurrent: Number(concurrent),
    };
    setBusy(true);
    setError('');
    try {
      const created = await aiApiKeyCreate(input);
      onCreated(created.secret, created.key.name);
    } catch (e) {
      setError(requestErrorText(e));
      setBusy(false);
    }
  };
  return (
    <Modal
      title="Create API key"
      onClose={onClose}
      footer={(
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button className={primary} busy={busy} onClick={() => void submit()}>Create key</Button>
        </>
      )}
    >
      <div className="grid gap-4">
        {error && <Notice tone="bad" title="Key not created">{error}</Notice>}
        <Field label="Name" dir="auto" hint="For example, the application that will use it." value={name} error={nameError} onChange={event => setName(event.target.value)} />
        <fieldset className="grid gap-1.5">
          <legend className="mb-1 text-sm font-medium">Assistants this key can use</legend>
          {published.length === 0 && <p className="text-sm text-ink2">No published assistants yet. Publish one in Assistants first.</p>}
          {published.map(assistant => (
            <label key={assistant.id} className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={selected.includes(assistant.id)} onChange={() => setSelected(toggle(selected, assistant.id))} />
              <span dir="auto">{assistant.name}</span>
              <span className="text-ink3">v{assistant.publishedVersion}</span>
            </label>
          ))}
          {scopeError && <p role="alert" className="text-sm text-bad">{scopeError}</p>}
        </fieldset>
        <div className="flex flex-wrap gap-3">
          <Select label="Expires" value={expiry} onChange={event => setExpiry(event.target.value)}>
            {EXPIRY.map(option => <option key={option.value} value={option.value}>{option.label}</option>)}
          </Select>
        </div>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Requests per minute" inputMode="numeric" dir="ltr" value={rate} onChange={event => setRate(event.target.value)} />
          <Field label="Requests at once" inputMode="numeric" dir="ltr" value={concurrent} onChange={event => setConcurrent(event.target.value)} />
        </div>
        <Disclosure title="Raw model access (off by default)">
          <Notice tone="warn" title="Raw access skips assistant instructions" className="my-2">
            A key with raw access can send any prompt to the selected models, without an assistant's instructions, scope or knowledge rules.
          </Notice>
          {installed.length === 0 && <p className="text-sm text-ink2">No models installed.</p>}
          {installed.map(model => (
            <label key={model} className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={raw.includes(model)} onChange={() => setRaw(toggle(raw, model))} />
              <Code>{model}</Code>
            </label>
          ))}
        </Disclosure>
      </div>
    </Modal>
  );
}

/** Closes only through its own button: this is the single time the key can be seen. */
function SecretDialog({ secret, name, onClose }: { secret: string; name: string; onClose: () => void }) {
  const [copied, setCopied] = useState<boolean>();
  return (
    <Modal
      title="Copy your API key"
      onClose={() => undefined}
      closeButton={false}
      footer={<Button className={primary} onClick={onClose}>I stored this key</Button>}
    >
      <div className="grid gap-3">
        <p className="text-sm">
          This is the only time the key for <span dir="auto" className="font-medium">{name}</span> is shown. Hostify keeps only a verifier and cannot show it again.
        </p>
        <Code>{secret}</Code>
        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" onClick={() => void copy(secret).then(setCopied)}>Copy key</Button>
          <span role="status" className="text-sm text-ink2">
            {copied === true ? 'Copied' : copied === false ? 'Copy failed. Select the key and copy it manually.' : ''}
          </span>
        </div>
        <p className="text-sm text-ink2">Keep it in an environment variable on your backend. Never put it in browser code or a URL.</p>
      </div>
    </Modal>
  );
}

function keyState(key: ApiKey) {
  if (key.state === 'revoked') return <Pill tone="bad">Revoked</Pill>;
  if (key.state === 'expired') return <Pill tone="idle">Expired</Pill>;
  return <Pill tone="ok">Active</Pill>;
}

function KeyRow({ apiKey, assistants, usage, onRevoke, onRotate }: {
  apiKey: ApiKey;
  assistants: Assistant[];
  usage: ApiUsageRow[];
  onRevoke: () => void;
  onRotate: () => void;
}) {
  const names = apiKey.assistantIds.map(id => assistants.find(assistant => assistant.id === id)?.name ?? 'Deleted assistant');
  const totals = usage.reduce((sum, row) => ({
    requests: sum.requests + row.requests,
    errors: sum.errors + row.errors,
    rejected: sum.rejected + row.rejected,
  }), { requests: 0, errors: 0, rejected: 0 });
  return (
    <div className="flex flex-wrap items-start gap-3 border-b border-line py-3 last:border-b-0">
      <div className="min-w-48 flex-1">
        <div className="flex flex-wrap items-center gap-2">
          <strong dir="auto">{apiKey.name}</strong>
          {keyState(apiKey)}
        </div>
        <p className="mt-1 text-sm text-ink2"><Code>{apiKey.prefix}</Code></p>
        <p className="mt-1 text-sm text-ink2" dir="auto">{names.length ? names.join(', ') : 'No assistants'}</p>
        {apiKey.rawModels.length > 0 && <p className="mt-1 text-sm text-warn">Raw model access: {apiKey.rawModels.join(', ')}</p>}
        <p className="mt-1 text-sm text-ink2">
          {apiKey.ratePerMinute} per minute · {apiKey.maxConcurrent} at once · Last used {fmtAgo(apiKey.lastUsedAt)}
          {apiKey.expiresAt ? ` · Expires ${new Date(apiKey.expiresAt).toLocaleDateString()}` : ''}
        </p>
        <p className="mt-1 text-sm text-ink2">
          Last 30 days: {totals.requests} requests · {totals.errors} errors · {totals.rejected} rejected
        </p>
      </div>
      {apiKey.state === 'active' && (
        <div className="flex gap-2">
          <Button size="sm" onClick={onRotate}>Rotate</Button>
          <Button size="sm" variant="danger" onClick={onRevoke}>Revoke</Button>
        </div>
      )}
    </div>
  );
}

function Examples({ url, assistants }: { url: string; assistants: Assistant[] }) {
  const published = assistants.filter(assistant => assistant.publishedVersion != null);
  const [language, setLanguage] = useState<ExampleLanguage>('curl');
  const [assistant, setAssistant] = useState('');
  const [copied, setCopied] = useState(false);
  const id = assistant || published[0]?.id || 'ASSISTANT_ID';
  const text = buildExample(language, url, id);
  return (
    <>
      <SectionTitle title="Integration examples" />
      <Card className="mb-6 p-4">
        {published.length > 1 && (
          <Select label="Assistant" className="mb-3" value={id} onChange={event => setAssistant(event.target.value)}>
            {published.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
          </Select>
        )}
        <Tabs
          label="Example language"
          idBase="gateway-example"
          value={language}
          tabs={[{ id: 'curl', label: 'curl' }, { id: 'javascript', label: 'JavaScript' }, { id: 'python', label: 'Python' }]}
          onChange={value => { setLanguage(value); setCopied(false); }}
        />
        <div {...tabPanelProps('gateway-example', language)} className="mt-3">
          <pre dir="ltr" className="max-h-[360px] overflow-auto rounded-ctl bg-panel2 p-3 text-left text-[12.5px]"><code>{text}</code></pre>
          <div className="mt-2 flex items-center gap-2">
            <Button size="sm" onClick={() => void copy(text).then(setCopied)}>Copy example</Button>
            <span role="status" className="text-sm text-ink2">{copied ? 'Copied' : ''}</span>
          </div>
        </div>
        <p className="mt-3 text-sm text-ink2">
          Your backend must sign in its own customers. <Code>externalId</Code> only labels a conversation and grants no access. A full customer support backend is in <Code>examples/ai-gateway</Code>.
        </p>
      </Card>
    </>
  );
}

export function Integrations() {
  const [status, setStatus] = useState<GatewayStatus>();
  const [keys, setKeys] = useState<ApiKey[]>();
  const [assistants, setAssistants] = useState<Assistant[]>([]);
  const [usage, setUsage] = useState<ApiUsageRow[]>([]);
  const [error, setError] = useState('');
  const [creating, setCreating] = useState(false);
  const [secret, setSecret] = useState<{ secret: string; name: string }>();
  const [revoking, setRevoking] = useState<ApiKey>();
  const [rotating, setRotating] = useState<ApiKey>();
  const [grace, setGrace] = useState('0');
  const refresh = useAi(state => state.refresh);

  const load = useCallback(async () => {
    try {
      const [nextStatus, nextKeys, nextAssistants, nextUsage] = await Promise.all([aiGatewayStatus(), aiApiKeys(), aiAssistants(), aiApiUsage()]);
      setStatus(nextStatus);
      setKeys(nextKeys);
      setAssistants(nextAssistants);
      setUsage(nextUsage);
      setError('');
    } catch (e) {
      setError(requestErrorText(e));
    }
  }, []);
  useEffect(() => {
    void load();
    void refresh(['models']);
  }, [load, refresh]);

  return (
    <>
      <Head title="API & integrations" description="Let applications on this computer use your published assistants." />
      <Notice title="Local only" className="mb-6">
        The gateway listens only on this computer, at <Code>127.0.0.1</Code>. This computer must be on and Hostify must be running. Other devices cannot reach this address, and nothing here exposes it to the internet.
      </Notice>
      {error && (
        <Notice tone="bad" title="Could not load the gateway" className="mb-4" action={<Button size="sm" onClick={() => void load()}>Try again</Button>}>
          {error}
        </Notice>
      )}
      {status && <GatewayCard key={`${status.port}:${status.corsOrigins.join()}`} status={status} onChange={setStatus} />}
      <SectionTitle title="API keys">
        <Button size="sm" className={primary} onClick={() => setCreating(true)}>Create key</Button>
      </SectionTitle>
      <Card className="mb-6 px-4 py-1">
        {keys?.length
          ? keys.map(key => (
            <KeyRow
              key={key.id}
              apiKey={key}
              assistants={assistants}
              usage={usage.filter(row => row.keyId === key.id)}
              onRevoke={() => setRevoking(key)}
              onRotate={() => { setGrace('0'); setRotating(key); }}
            />
          ))
          : <p className="py-3 text-sm text-ink2">No API keys yet. Create one for each application.</p>}
      </Card>
      {status && <Examples url={status.url} assistants={assistants} />}
      <p className="mb-6 text-sm text-ink2">
        A reply can include a handoff result for your backend to act on. Hostify does not notify anyone, and API replies can only read knowledge. They cannot change orders, refunds or accounts.
      </p>
      {creating && (
        <CreateKeyDialog
          assistants={assistants}
          onClose={() => setCreating(false)}
          onCreated={(value, name) => {
            setCreating(false);
            setSecret({ secret: value, name });
            void load();
          }}
        />
      )}
      {secret && <SecretDialog secret={secret.secret} name={secret.name} onClose={() => setSecret(undefined)} />}
      {revoking && (
        <Confirm
          title="Revoke API key"
          action="Revoke key"
          onClose={() => setRevoking(undefined)}
          onConfirm={async () => {
            await aiApiKeyRevoke(revoking.id);
            await load();
          }}
        >
          Revoke <span dir="auto" className="font-medium">{revoking.name}</span>? New requests fail immediately, requests in progress are cancelled, and this cannot be undone.
        </Confirm>
      )}
      {rotating && (
        <Confirm
          title="Rotate API key"
          action="Rotate key"
          onClose={() => setRotating(undefined)}
          onConfirm={async () => {
            const rotated = await aiApiKeyRotate(rotating.id, Number(grace));
            setSecret({ secret: rotated.secret, name: rotated.key.name });
            await load();
          }}
        >
          <p className="mb-3">
            This creates a new key with the same assistants and limits. It can continue this key's conversations.
          </p>
          <Select label="Old key stops working" value={grace} onChange={event => setGrace(event.target.value)}>
            <option value="0">Immediately</option>
            <option value="3600">In 1 hour</option>
            <option value="86400">In 24 hours</option>
          </Select>
        </Confirm>
      )}
    </>
  );
}
