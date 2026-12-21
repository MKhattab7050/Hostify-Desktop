// Preview-only sample data. Nothing here contacts Cloudflare, changes DNS or opens a listener.
// Choose a state with ?remote=<state> in the preview URL.
import type { RemoteAuditEvent, RemotePlan, RemoteSession, RemoteState, RemoteStatus } from './types';

const preview = new URLSearchParams(typeof location === 'undefined' ? '' : location.search).get('remote');
const now = () => new Date().toISOString();
const ago = (minutes: number) => new Date(Date.now() - minutes * 60000).toISOString();
const HOST = 'chat.example.com';
const live = preview === 'active' || preview === 'unverified';
const owned = { tunnelId: 'preview-tunnel', tunnelCreated: true, dnsId: 'preview-dns', dnsCreated: true };

const initial = (): RemoteStatus => ({
  state: (preview as RemoteState) || 'local_only',
  ownerSet: !!preview && preview !== 'local_only',
  hostname: preview && preview !== 'local_only' ? HOST : null,
  publicUrl: live ? `https://${HOST}` : null,
  apiBaseUrl: live ? `https://${HOST}/v1` : null,
  port: 18435,
  webAssistantIds: [],
  plainChat: !!preview && preview !== 'local_only',
  listenerRunning: live,
  connectorConnected: live ? true : null,
  webAssetsPresent: true,
  activeSessions: live ? 2 : 0,
  activeRequests: 0,
  loginLocked: preview === 'locked',
  verification: preview === 'active'
    ? {
      verifiedAt: ago(4),
      lastCheckedAt: ago(4),
      checks: [
        { name: 'DNS route', passed: true, detail: 'Public DNS answers for this address.' },
        { name: 'HTTPS certificate', passed: true, detail: 'The certificate is valid.' },
        { name: 'Reaches this PC', passed: true, detail: 'The verification marker matched.' },
        { name: 'Sign-in required', passed: true, detail: 'An anonymous request got 401.' },
        { name: 'Admin routes closed', passed: true, detail: 'Management paths returned 404.' },
      ],
    }
    : preview === 'unverified'
      ? { verifiedAt: null, lastCheckedAt: ago(1), checks: [{ name: 'DNS route', passed: false, detail: 'Public DNS has not answered for this address yet.' }] }
      : null,
  ownedResources: live || preview === 'error' ? owned : null,
  error: preview === 'error' ? { code: 'activation_failed', message: 'Activation stopped after the tunnel was created. Turn off remote access to remove it.' } : null,
});

let status = initial();
let sessions: RemoteSession[] = live
  ? [
    { id: 'preview-phone', deviceLabel: 'Chrome on Android', createdAt: ago(2000), lastSeenAt: ago(3), expiresAt: new Date(Date.now() + 20 * 86400000).toISOString() },
    { id: 'preview-laptop', deviceLabel: 'Edge on Windows', createdAt: ago(9000), lastSeenAt: ago(800), expiresAt: new Date(Date.now() + 5 * 86400000).toISOString() },
  ]
  : [];
let audit: RemoteAuditEvent[] = live
  ? [
    { id: 2, at: ago(3), event: 'login_success', detail: 'Chrome on Android' },
    { id: 1, at: ago(30), event: 'login_failure', detail: '' },
  ]
  : [];
let nextAudit = 3;
const record = (event: string, detail = '') => {
  audit = [{ id: nextAudit++, at: now(), event, detail }, ...audit];
};
const fail = (code: string, message: string) => ({ code, message });

function plan(hostname: string): RemotePlan {
  const taken = hostname.startsWith('taken.');
  const blockers = [
    ...(status.ownerSet ? [] : [{ code: 'owner_missing', message: 'Set the owner password.' }]),
    ...(status.webAssistantIds.length > 0 || status.plainChat ? [] : [{ code: 'nothing_allowed', message: 'Allow at least one assistant or plain chat.' }]),
  ];
  return {
    planId: 'preview-plan',
    planHash: 'preview-hash',
    hostname,
    expiresAt: new Date(Date.now() + 600000).toISOString(),
    account: { name: 'Preview account' },
    zone: { name: hostname.split('.').slice(1).join('.') },
    tunnel: { name: 'hostify-remote-ai-0a1b2c3d', action: 'create' },
    ingress: { service: `http://127.0.0.1:${status.port}` },
    dns: taken ? { action: 'conflict', existing: { kind: 'A', content: '203.0.113.10' } } : { action: 'create' },
    auth: 'Owner password in Hostify, with secure session cookies. A tunnel alone does not sign anyone in.',
    exposure: {
      reachable: ['The sign-in page and chat app', 'Your conversations and allowed assistants, after sign-in', 'The API, with a scoped key only'],
      private: ['Desktop administration and settings', 'Model downloads and removal', 'Website management', 'Ollama', 'Files on this PC'],
    },
    cleanup: ['Hostify removes only the tunnel and DNS record listed here, if it created them.', 'Records you made yourself stay as they are.'],
    blockers,
  };
}

export function mockRemote(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case 'ai_remote_status':
      return { ...status, activeSessions: sessions.length };
    case 'ai_remote_owner_set': {
      const wasSet = status.ownerSet;
      status = { ...status, ownerSet: true };
      sessions = [];
      record('password_changed');
      return { ok: true, revoked: wasSet };
    }
    case 'ai_remote_configure':
      status = { ...status, ...args };
      return status;
    case 'ai_remote_sessions':
      return sessions;
    case 'ai_remote_session_revoke':
      sessions = sessions.filter(session => session.id !== args.id);
      record('session_revoked');
      return { ok: true };
    case 'ai_remote_sessions_revoke_all':
      sessions = [];
      record('sessions_revoked_all');
      return { ok: true };
    case 'ai_remote_login_unlock':
      status = { ...status, loginLocked: false };
      return { ok: true };
    case 'ai_remote_plan': {
      const hostname = String(args.hostname ?? '');
      if (hostname.startsWith('unknown.')) throw fail('zone_not_found', 'This domain is not in your Cloudflare account.');
      const next = plan(hostname);
      if (next.blockers.length === 0 && next.dns.action !== 'conflict') status = { ...status, state: 'prepared', hostname };
      return next;
    }
    case 'ai_remote_activate':
      if (args.confirmHostname !== status.hostname) throw fail('invalid_input', 'The address does not match.');
      status = {
        ...status,
        state: 'unverified',
        publicUrl: `https://${status.hostname}`,
        apiBaseUrl: `https://${status.hostname}/v1`,
        listenerRunning: true,
        connectorConnected: true,
        ownedResources: owned,
        verification: { verifiedAt: null, lastCheckedAt: null, checks: [] },
      };
      record('remote_enabled', 'Preview only');
      return status;
    case 'ai_remote_verify':
      status = {
        ...status,
        verification: { verifiedAt: null, lastCheckedAt: now(), checks: [{ name: 'DNS route', passed: false, detail: 'Preview only: nothing was checked on the internet.' }] },
      };
      return status;
    case 'ai_remote_disable':
      sessions = [];
      status = {
        ...status,
        state: 'local_only',
        publicUrl: null,
        apiBaseUrl: null,
        listenerRunning: false,
        connectorConnected: null,
        verification: null,
        error: null,
        ownedResources: args.cleanup ? null : status.ownedResources,
      };
      record('remote_disabled');
      return status;
    case 'ai_remote_audit':
      return audit;
    default:
      throw fail('not_found', 'Unknown AI method');
  }
}
