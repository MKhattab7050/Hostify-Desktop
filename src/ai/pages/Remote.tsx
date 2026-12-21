import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { Button, Card, Confirm, Disclosure, Field, LoadError, Modal, Notice, Pill, SectionTitle, Skeleton, Switch, fmtAgo, fmtTime, type Tone } from '../../components/ui';
import {
  aiAssistants,
  aiRemoteActivate,
  aiRemoteAudit,
  aiRemoteConfigure,
  aiRemoteDisable,
  aiRemoteLoginUnlock,
  aiRemoteOwnerSet,
  aiRemotePlan,
  aiRemoteSessionRevoke,
  aiRemoteSessions,
  aiRemoteSessionsRevokeAll,
  aiRemoteStatus,
  aiRemoteVerify,
} from '../api';
import { requestErrorText } from '../errors';
import { Head, primary } from '../components/shared';
import type { Assistant, RemoteAuditEvent, RemotePlan, RemoteSession, RemoteState, RemoteStatus } from '../types';

const MIN_PASSWORD = 12;
const MAX_PASSWORD = 1024;

export const STATE_LABEL: Record<RemoteState, { label: string; tone: Tone; body: string }> = {
  disabled: { label: 'AI is off', tone: 'idle', body: 'AI Studio is turned off, so nothing can be reached remotely.' },
  local_only: { label: 'Local only', tone: 'idle', body: 'AI remote access is not configured. This does not describe your hosted websites.' },
  prepared: { label: 'Prepared', tone: 'wait', body: 'The settings are ready, but nothing has been changed at Cloudflare and nothing can be reached from the internet.' },
  activating: { label: 'Activating', tone: 'wait', body: 'Hostify is applying the changes you approved.' },
  unverified: { label: 'Not externally verified', tone: 'wait', body: 'The tunnel and address exist, but the public checks have not passed. Do not rely on this address yet.' },
  active: { label: 'Active', tone: 'ok', body: 'Public DNS and HTTPS checks passed from this PC. Availability from another network has not been independently verified.' },
  disabling: { label: 'Turning off', tone: 'wait', body: 'Hostify is closing remote access and stopping remote requests.' },
  error: { label: 'Needs attention', tone: 'bad', body: 'Something went wrong. The details are below.' },
};

/** Technical strings stay left to right, even inside Arabic text. */
function Code({ children }: { children: string }) {
  return <code dir="ltr" className="break-all rounded bg-panel2 px-1.5 py-0.5 text-[13px]">{children}</code>;
}

function Step({ number, title, done, children }: { number: number; title: string; done?: boolean; children: ReactNode }) {
  return (
    <Card className="mb-4 p-4">
      <div className="mb-3 flex items-center gap-3">
        <span className="ai-step" aria-hidden>{number}</span>
        <h2 className="text-[17px] font-semibold">{title}</h2>
        {done && <Pill tone="ok">Done</Pill>}
      </div>
      {children}
    </Card>
  );
}

function OwnerStep({ status, onChange }: { status: RemoteStatus; onChange: () => void }) {
  const [editing, setEditing] = useState(!status.ownerSet);
  const [password, setPassword] = useState('');
  const [repeat, setRepeat] = useState('');
  const [touched, setTouched] = useState(false);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const bytes = new TextEncoder().encode(password).length;
  const passwordError = !touched ? '' : bytes < MIN_PASSWORD ? `Use at least ${MIN_PASSWORD} UTF-8 bytes.` : bytes > MAX_PASSWORD ? 'This password is too long.' : '';
  const repeatError = touched && repeat !== password ? 'The passwords do not match.' : '';
  const submit = async () => {
    setTouched(true);
    if (bytes < MIN_PASSWORD || bytes > MAX_PASSWORD || repeat !== password) return;
    setBusy(true);
    setError('');
    try {
      await aiRemoteOwnerSet(password);
      setPassword('');
      setRepeat('');
      setTouched(false);
      setEditing(false);
      onChange();
    } catch (e) {
      setError(requestErrorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Step number={1} title="Owner password" done={status.ownerSet}>
      <p className="mb-3 text-sm text-ink2">
        This password signs you in to the remote chat. There is one owner and no public registration.
        If you forget it, set a new one here. There is no email reset.
      </p>
      {!editing && <Button size="sm" onClick={() => setEditing(true)}>Change password</Button>}
      {editing && (
        <form className="grid gap-3 sm:max-w-[360px]" onSubmit={event => { event.preventDefault(); void submit(); }}>
          <Field label="New password" type="password" autoComplete="new-password" value={password} error={passwordError} hint={`At least ${MIN_PASSWORD} UTF-8 bytes; non-English characters can use several bytes.`} onChange={event => setPassword(event.target.value)} onBlur={() => password && setTouched(true)} />
          <Field label="Repeat password" type="password" autoComplete="new-password" value={repeat} error={repeatError} onChange={event => setRepeat(event.target.value)} />
          {status.ownerSet && <Notice tone="warn">Changing the password signs out every device and stops their running replies.</Notice>}
          {error && <Notice tone="bad" title="Password not saved">{error}</Notice>}
          <div className="flex gap-2">
            <Button type="submit" className={primary} size="sm" busy={busy}>Save password</Button>
            {status.ownerSet && <Button size="sm" onClick={() => setEditing(false)}>Cancel</Button>}
          </div>
        </form>
      )}
    </Step>
  );
}

function AccessStep({ status, assistants, onChange }: { status: RemoteStatus; assistants: Assistant[]; onChange: () => void }) {
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const published = assistants.filter(assistant => assistant.publishedVersion != null);
  const apply = async (config: { webAssistantIds?: string[]; plainChat?: boolean }) => {
    setBusy(true);
    setError('');
    try {
      await aiRemoteConfigure(config);
      onChange();
    } catch (e) {
      setError(requestErrorText(e));
    } finally {
      setBusy(false);
    }
  };
  const toggle = (id: string) => void apply({
    webAssistantIds: status.webAssistantIds.includes(id) ? status.webAssistantIds.filter(item => item !== id) : [...status.webAssistantIds, id],
  });
  return (
    <Step number={2} title="What the remote chat can use" done={status.webAssistantIds.length > 0 || status.plainChat}>
      <p className="mb-3 text-sm text-ink2">
        Signed-in devices see your existing conversations, but can only send messages through what you allow here.
        Model downloads, settings, API keys and hosted websites stay on this PC.
      </p>
      <fieldset disabled={busy} className="mb-2">
        <legend className="mb-2 text-[13px] font-medium">Published assistants</legend>
        {published.length === 0 && <p className="text-sm text-ink2">No published assistants yet. Publish one in Assistants, or allow plain chat below.</p>}
        <div className="grid gap-2">
          {published.map(assistant => (
            <label key={assistant.id} className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={status.webAssistantIds.includes(assistant.id)} onChange={() => toggle(assistant.id)} />
              <span dir="auto">{assistant.name}</span>
            </label>
          ))}
        </div>
      </fieldset>
      <Switch
        label="Allow plain chat"
        desc="Lets signed-in devices chat with your default model, with no assistant instructions or knowledge sources."
        on={status.plainChat}
        disabled={busy}
        onChange={value => void apply({ plainChat: value })}
      />
      {error && <Notice tone="bad" title="Not saved" className="mt-2">{error}</Notice>}
    </Step>
  );
}

const TUNNEL_ACTION: Record<RemotePlan['tunnel']['action'], string> = {
  create: 'Create a new tunnel',
  reuse_owned: 'Reuse the tunnel Hostify created earlier',
  conflict: 'Blocked: a tunnel with this name exists and Hostify did not create it',
};
const DNS_ACTION: Record<RemotePlan['dns']['action'], string> = {
  create: 'Create a new CNAME record',
  reuse: 'Already correct, no change',
  update_own: 'Update the record Hostify created earlier',
  conflict: 'Blocked: this address already has a DNS record that Hostify did not create',
};

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid gap-1 border-t border-line py-2.5 sm:grid-cols-[150px_minmax(0,1fr)] sm:gap-3">
      <dt className="text-[13px] font-medium text-ink2">{label}</dt>
      <dd className="min-w-0 text-sm">{children}</dd>
    </div>
  );
}

function ActivateDialog({ plan, onClose, onDone }: { plan: RemotePlan; onClose: () => void; onDone: () => void }) {
  const [typed, setTyped] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    setError('');
    try {
      await aiRemoteActivate(plan.planId, plan.planHash, typed);
      onDone();
    } catch (e) {
      setError(requestErrorText(e));
      setBusy(false);
    }
  };
  return (
    <Modal title="Make this address public?" onClose={onClose} footer={<>
      <Button onClick={onClose}>Cancel</Button>
      <Button className={primary} busy={busy} disabled={typed !== plan.hostname} onClick={() => void submit()}>Apply changes and activate</Button>
    </>}>
      <p className="mb-3 text-sm">
        Hostify will change your Cloudflare account as listed in the plan, and anyone on the internet will be able to reach the sign-in page at this address.
        Your conversations stay behind the owner password.
      </p>
      <Field label={`Type ${plan.hostname} to confirm`} dir="ltr" autoComplete="off" spellCheck={false} value={typed} onChange={event => setTyped(event.target.value)} />
      {error && <Notice tone="bad" title="Not activated" className="mt-3">{error}</Notice>}
    </Modal>
  );
}

function PlanReview({ plan, onRecheck, busy, onActivated }: { plan: RemotePlan; onRecheck: () => void; busy: boolean; onActivated: () => void }) {
  const [confirming, setConfirming] = useState(false);
  const expired = new Date(plan.expiresAt).getTime() < Date.now();
  const blocked = plan.blockers.length > 0 || plan.tunnel.action === 'conflict' || plan.dns.action === 'conflict';
  return (
    <div className="mt-4 rounded-card border border-line p-3.5">
      <h3 className="font-semibold">Planned changes, awaiting your approval</h3>
      <p className="mb-2 text-sm text-ink2">Nothing below has been done. Checking this plan only read your Cloudflare account.</p>
      <dl>
        <Row label="Address"><Code>{plan.hostname}</Code></Row>
        <Row label="Cloudflare account"><span dir="auto">{plan.account.name}</span></Row>
        <Row label="Zone"><Code>{plan.zone.name}</Code></Row>
        <Row label="Tunnel">{TUNNEL_ACTION[plan.tunnel.action]}: <Code>{plan.tunnel.name}</Code></Row>
        <Row label="Tunnel route"><Code>{plan.hostname}</Code> to <Code>{plan.ingress.service}</Code>, on this PC only</Row>
        <Row label="DNS">
          {DNS_ACTION[plan.dns.action]}
          {plan.dns.existing && <> (now <Code>{`${plan.dns.existing.kind} ${plan.dns.existing.content}`}</Code>)</>}
        </Row>
        <Row label="Sign-in">{plan.auth}</Row>
        <Row label="Reachable">
          <ul className="list-disc ps-4">{plan.exposure.reachable.map(item => <li key={item}>{item}</li>)}</ul>
        </Row>
        <Row label="Stays private">
          <ul className="list-disc ps-4">{plan.exposure.private.map(item => <li key={item}>{item}</li>)}</ul>
        </Row>
        <Row label="If you undo this">
          <ul className="list-disc ps-4">{plan.cleanup.map(item => <li key={item}>{item}</li>)}</ul>
        </Row>
      </dl>
      {plan.blockers.length > 0 && (
        <Notice tone="bad" title="Fix these before activating" className="mt-3">
          <ul className="list-disc ps-4">{plan.blockers.map(blocker => <li key={blocker.code}>{blocker.message}</li>)}</ul>
        </Notice>
      )}
      {expired && <Notice tone="warn" title="This plan expired" className="mt-3">Check the address again to see current details.</Notice>}
      <div className="mt-3 flex flex-wrap gap-2">
        <Button size="sm" busy={busy} onClick={onRecheck}>Check again</Button>
        <Button
          size="sm"
          className={primary}
          disabled={blocked || expired}
          title={blocked ? 'Fix the blocked items first' : expired ? 'Check the address again' : undefined}
          onClick={() => setConfirming(true)}
        >
          Review and activate
        </Button>
      </div>
      {confirming && <ActivateDialog plan={plan} onClose={() => setConfirming(false)} onDone={() => { setConfirming(false); onActivated(); }} />}
    </div>
  );
}

function AddressStep({ status, plan, setPlan, onActivated }: {
  status: RemoteStatus;
  plan: RemotePlan | null;
  setPlan: (plan: RemotePlan | null) => void;
  onActivated: () => void;
}) {
  const [hostname, setHostname] = useState(status.hostname ?? plan?.hostname ?? '');
  const [touched, setTouched] = useState(false);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const value = hostname.trim().toLowerCase();
  const invalid = touched && !/^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.){2,}[a-z]{2,}$/.test(value) ? 'Enter a full subdomain, such as chat.example.com.' : '';
  const check = async () => {
    setTouched(true);
    if (!/^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.){2,}[a-z]{2,}$/.test(value)) return;
    setBusy(true);
    setError('');
    try {
      setPlan(await aiRemotePlan(value));
    } catch (e) {
      setPlan(null);
      setError(requestErrorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Step number={3} title="Address">
      <p className="mb-3 text-sm text-ink2">
        Use a subdomain of a domain in your Cloudflare account. It gets its own tunnel, separate from your hosted websites.
      </p>
      <form className="flex flex-wrap items-end gap-2" onSubmit={event => { event.preventDefault(); void check(); }}>
        <div className="min-w-[240px] flex-1 sm:max-w-[360px]">
          <Field label="Address" dir="ltr" autoComplete="off" spellCheck={false} placeholder="chat.example.com" value={hostname} error={invalid} onChange={event => { setHostname(event.target.value); setTouched(false); setPlan(null); }} />
        </div>
        <Button type="submit" size="sm" busy={busy}>Check address</Button>
      </form>
      {error && <Notice tone="bad" title="Could not check this address" className="mt-3">{error}</Notice>}
      {plan && <PlanReview plan={plan} busy={busy} onRecheck={() => void check()} onActivated={onActivated} />}
    </Step>
  );
}

function VerificationCard({ status, onChange }: { status: RemoteStatus; onChange: () => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const run = async () => {
    setBusy(true);
    setError('');
    try {
      await aiRemoteVerify();
      onChange();
    } catch (e) {
      setError(requestErrorText(e));
    } finally {
      setBusy(false);
    }
  };
  const result = status.verification;
  return (
    <Card className="mb-4 p-4">
      <SectionTitle title="Public checks">
        <Button size="sm" busy={busy} onClick={() => void run()}>Run checks</Button>
      </SectionTitle>
      <p className="mb-3 text-sm text-ink2">
        These checks go out through public DNS from this PC. They confirm the address works and that private routes are closed.
        They do not test from another network.
      </p>
      {error && <Notice tone="bad" title="The checks could not run" className="mb-3">{error}</Notice>}
      {(!result || result.checks.length === 0) && <p className="text-sm font-medium">Not externally verified.</p>}
      {result && result.checks.length > 0 && (
        <ul className="grid gap-2">
          {result.checks.map(check => (
            <li key={check.name} className="flex flex-wrap items-start gap-2 text-sm">
              <Pill tone={check.passed ? 'ok' : 'bad'}>{check.passed ? 'Passed' : 'Failed'}</Pill>
              <span className="min-w-0 flex-1"><span className="font-medium">{check.name}.</span> {check.detail}</span>
            </li>
          ))}
        </ul>
      )}
      {result?.lastCheckedAt && <p className="mt-3 text-[13px] text-ink3">Last run {fmtAgo(result.lastCheckedAt)}.{result.verifiedAt ? ` Last passed ${fmtAgo(result.verifiedAt)}.` : ' No run has passed.'}</p>}
    </Card>
  );
}

function SessionsCard({ sessions, onChange }: { sessions: RemoteSession[]; onChange: () => void }) {
  const [confirmAll, setConfirmAll] = useState(false);
  const [revoking, setRevoking] = useState<RemoteSession | null>(null);
  return (
    <Card className="mb-4 p-4">
      <SectionTitle title="Signed-in devices">
        {sessions.length > 0 && <Button size="sm" onClick={() => setConfirmAll(true)}>Sign out everywhere</Button>}
      </SectionTitle>
      {sessions.length === 0 && <p className="text-sm text-ink2">No devices are signed in.</p>}
      <ul className="divide-y divide-line">
        {sessions.map(session => (
          <li key={session.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5">
            <div className="min-w-0">
              <p className="text-sm font-medium" dir="auto">{session.deviceLabel}</p>
              <p className="text-[13px] text-ink3">Last seen {fmtAgo(session.lastSeenAt)}. Expires {fmtTime(session.expiresAt)}.</p>
            </div>
            <Button size="sm" onClick={() => setRevoking(session)}>Sign out</Button>
          </li>
        ))}
      </ul>
      {revoking && (
        <Confirm title="Sign out this device?" action="Sign out" onClose={() => setRevoking(null)} onConfirm={async () => { await aiRemoteSessionRevoke(revoking.id); onChange(); }}>
          <p><span dir="auto">{revoking.deviceLabel}</span> must sign in again, and its running replies stop now. Partial text is kept.</p>
        </Confirm>
      )}
      {confirmAll && (
        <Confirm title="Sign out every device?" action="Sign out everywhere" onClose={() => setConfirmAll(false)} onConfirm={async () => { await aiRemoteSessionsRevokeAll(); onChange(); }}>
          <p>Every device must sign in again, and their running replies stop now. Chat on this PC is not affected.</p>
        </Confirm>
      )}
    </Card>
  );
}

function ApiCard({ status }: { status: RemoteStatus }) {
  return (
    <Card className="mb-4 p-4">
      <SectionTitle title="Remote API" />
      {status.apiBaseUrl
        ? <p className="mb-2 text-sm">Base URL: <Code>{status.apiBaseUrl}</Code></p>
        : <p className="mb-2 text-sm text-ink2">A base URL appears here after activation.</p>}
      <p className="text-sm text-ink2">
        It uses the scoped keys from API &amp; integrations, with the same limits. Call it from your own backend and keep the key in an environment variable.
        Never put a key in browser code or a mobile app. Revoking a key there stops its running requests at once.
      </p>
    </Card>
  );
}

function DisableDialog({ status, onClose, onDone }: { status: RemoteStatus; onClose: () => void; onDone: () => void }) {
  const owned = status.ownedResources;
  const canCleanUp = !!owned && (owned.tunnelCreated || owned.dnsCreated);
  const [cleanup, setCleanup] = useState(canCleanUp);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    setError('');
    try {
      await aiRemoteDisable(cleanup);
      onDone();
    } catch (e) {
      setError(requestErrorText(e));
      setBusy(false);
    }
  };
  return (
    <Modal title="Turn off remote access?" onClose={onClose} footer={<>
      <Button onClick={onClose}>Cancel</Button>
      <Button variant="danger" busy={busy} onClick={() => void submit()}>Turn off</Button>
    </>}>
      <p className="mb-3 text-sm">
        The remote chat and remote API stop now, and running remote replies stop with their partial text kept.
        Chat on this PC, the local API, your hosted websites and Ollama keep running.
      </p>
      {canCleanUp && (
        <fieldset className="grid gap-2 text-sm">
          <legend className="mb-1 font-medium">Cloudflare resources</legend>
          <label className="flex items-start gap-2">
            <input type="radio" name="remote-cleanup" className="mt-1" checked={cleanup} onChange={() => setCleanup(true)} />
            <span>Remove what Hostify created{owned?.dnsCreated ? ': the DNS record' : ''}{owned?.tunnelCreated ? `${owned.dnsCreated ? ' and' : ':'} the tunnel` : ''}. Records Hostify did not create are left alone.</span>
          </label>
          <label className="flex items-start gap-2">
            <input type="radio" name="remote-cleanup" className="mt-1" checked={!cleanup} onChange={() => setCleanup(false)} />
            <span>Keep them, to turn this on again later. The address stops answering until then.</span>
          </label>
        </fieldset>
      )}
      {error && <Notice tone="bad" title="Not finished" className="mt-3">{error} You can try again; Hostify remembers what is left to remove.</Notice>}
    </Modal>
  );
}

function AuditList({ events }: { events: RemoteAuditEvent[] }) {
  if (events.length === 0) return <p className="mt-2 text-sm text-ink2">Nothing recorded yet.</p>;
  return (
    <ul className="mt-2 divide-y divide-line">
      {events.map(event => (
        <li key={event.id} className="flex flex-wrap justify-between gap-2 py-2 text-sm">
          <span>{event.event.replace(/_/g, ' ')}{event.detail ? `: ${event.detail}` : ''}</span>
          <span className="text-[13px] text-ink3">{fmtAgo(event.at)}</span>
        </li>
      ))}
    </ul>
  );
}

export function RemotePage() {
  const [status, setStatus] = useState<RemoteStatus | null>(null);
  const [assistants, setAssistants] = useState<Assistant[]>([]);
  const [sessions, setSessions] = useState<RemoteSession[]>([]);
  const [audit, setAudit] = useState<RemoteAuditEvent[]>([]);
  const [plan, setPlan] = useState<RemotePlan | null>(null);
  const [error, setError] = useState('');
  const [disabling, setDisabling] = useState(false);
  const [unlockError, setUnlockError] = useState('');

  const load = useCallback(async () => {
    try {
      const [nextStatus, nextAssistants, nextSessions, nextAudit] = await Promise.all([
        aiRemoteStatus(), aiAssistants(), aiRemoteSessions(), aiRemoteAudit(50),
      ]);
      setStatus(nextStatus);
      setAssistants(nextAssistants);
      setSessions(nextSessions);
      setAudit(nextAudit);
      setError('');
    } catch (e) {
      setError(requestErrorText(e));
    }
  }, []);
  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), 15000);
    return () => window.clearInterval(timer);
  }, [load]);

  if (!status) {
    return (
      <>
        <Head title="Remote access" />
        {error ? <LoadError what="remote access" error={error} onRetry={() => void load()} /> : <Skeleton className="h-40" />}
      </>
    );
  }

  const state = STATE_LABEL[status.state];
  const live = status.state === 'active' || status.state === 'unverified';
  const setup = status.state === 'local_only' || status.state === 'prepared' || status.state === 'error';
  const canDisable = live || status.state === 'error' || !!status.ownedResources;

  return (
    <>
      <Head title="Remote access" description="Use your assistants from a phone or another computer. The model keeps running on this PC." />
      <Card className="mb-4 p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="text-[17px] font-semibold">Status</h2>
          <Pill tone={state.tone} busy={status.state === 'activating' || status.state === 'disabling'}>{state.label}</Pill>
        </div>
        <p className="mt-2 text-sm text-ink2">{state.body}</p>
        {status.publicUrl && live && (
          <p className="mt-3 text-sm">Address: <Code>{status.publicUrl}</Code></p>
        )}
        {status.error && <Notice tone="bad" title="What went wrong" className="mt-3">{requestErrorText(status.error)}</Notice>}
        {status.loginLocked && (
          <Notice
            tone="warn"
            title="New sign-ins are paused"
            className="mt-3"
            action={<Button size="sm" onClick={() => { setUnlockError(''); aiRemoteLoginUnlock().then(load).catch(e => setUnlockError(requestErrorText(e))); }}>Allow sign-ins</Button>}
          >
            Too many wrong passwords were tried. Devices already signed in keep working.
            {unlockError && <span className="block text-bad" role="alert">{unlockError}</span>}
          </Notice>
        )}
        {!status.webAssetsPresent && (
          <Notice tone="warn" title="The remote chat is missing from this build" className="mt-3">
            This version of Hostify was built without the web chat files, so remote access cannot be activated.
          </Notice>
        )}
        {canDisable && (
          <Button className="mt-3" size="sm" variant="danger" onClick={() => setDisabling(true)}>Turn off remote access</Button>
        )}
      </Card>

      {setup && (
        <>
          <OwnerStep status={status} onChange={() => void load()} />
          <AccessStep status={status} assistants={assistants} onChange={() => void load()} />
          <AddressStep status={status} plan={plan} setPlan={setPlan} onActivated={() => { setPlan(null); void load(); }} />
        </>
      )}
      {!setup && <AccessStep status={status} assistants={assistants} onChange={() => void load()} />}
      {live && <VerificationCard status={status} onChange={() => void load()} />}
      {live && <OwnerStep status={status} onChange={() => void load()} />}
      {(live || sessions.length > 0) && <SessionsCard sessions={sessions} onChange={() => void load()} />}
      <ApiCard status={status} />

      <Disclosure title="Privacy and what can see your data" className="mb-4">
        <ul className="mt-2 list-disc space-y-1 ps-4 text-sm text-ink2">
          <li>The model runs on this PC. Your prompts are not sent to an AI company.</li>
          <li>"Local AI" does not mean no one else is involved. Remote traffic passes through Cloudflare, which ends HTTPS at its edge and can process it. Cloudflare's own terms and retention apply.</li>
          <li>Conversations are saved on this PC only. Prompts and replies are not written to Hostify's logs.</li>
          <li>This PC must be on and connected for the remote chat to answer.</li>
          <li>Someone who knows the address can try passwords and keep new sign-ins paused. Devices already signed in keep working.</li>
        </ul>
      </Disclosure>
      <Disclosure title="Recent security events" className="mb-4">
        <AuditList events={audit} />
      </Disclosure>

      {disabling && <DisableDialog status={status} onClose={() => setDisabling(false)} onDone={() => { setDisabling(false); void load(); }} />}
    </>
  );
}
