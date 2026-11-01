# Hosting Studio redesign: Claude + Codex coordination

Status: active (2026-11-01). Branch: `feature/windows-audit-fixes`.
No `AGENTS.md` existed in the repo when this started; this file is the shared agreement.

## How the agents communicate

Claude drives the session and delegates to Codex through the Codex CLI plugin
(`codex:codex-rescue`, codex-cli 0.164.0). Codex does not message Claude
directly: Claude writes a task, Codex works in the same working tree on the
files it owns below, and Claude reviews the resulting diff. Every Codex handoff
and Claude's review notes are recorded in the "Log" section at the bottom.
Nothing here claims a conversation that did not happen.

## Ownership (no simultaneous edits to the same file)

| Area | Owner | Files |
|---|---|---|
| Visual direction, IA, interaction, copy, a11y | Claude | `src/**` (all React, CSS, `src/lib/*.ts`), `index.html`, `tests/ui/**`, `tests/unit/**` |
| Engine, IPC, reliability, security, Rust tests | Codex | `crates/**`, `src-tauri/**` (Rust, `tauri.conf.json`, capabilities) |
| Shared docs | Owner of the change | `docs/IPC.md` (Codex updates for new methods), this file (both, append-only Log) |

`src/lib/types.ts` and `src/lib/api.ts` mirror the Rust contract. Claude edits
them; Codex states the contract here first, and Claude implements the TS side
to match.

## Data contracts agreed before parallel work

All new methods are forwarded by the shell with the existing `forward!` macro
and follow the existing camelCase JSON convention.

### 1. `site_health(siteId)` (new, Codex)

Fresh evidence for one website, never inferred from stored fields alone.

```ts
interface SiteHealth {
  siteId: string;
  checkedAt: string;                 // ISO, when this response was produced
  process: { state: SiteStatus; detail?: string };
  local:  Probe;                     // GET of the loopback URL (or app health path)
  public: Probe & { hostname?: string; fromThisPc: true };   // ok=null when not published
}
interface Probe { ok: boolean | null; status?: number; latencyMs?: number; detail: string; checkedAt?: string }
```

* `ok: null` means "not checked / not applicable", never "healthy".
* Public probe: HTTPS GET to the published hostname, short timeout (≤ 8 s),
  no redirects followed off-host, no secrets in the request. It is checked
  *from this PC*, which can differ from the outside world (DNS cache, hairpin);
  the UI says so.
* Must not block the IPC session (see 3).

Until it exists, the UI shows public reachability as "Not verified" with the
age of the last deployment verification, never "Online".

### 2. Site snapshot retention (Codex)

* `delete_site_snapshot(siteId, snapshotId)` → `{ deleted: true }`. Removes the
  archive and its record; refuses unknown ids; never touches the live site.
* `site_snapshot_schedule` gains `retained: number`, `capacity: number` (5 today),
  `storageBytes: number`, `lastError: string | null`.
* When the retained count drops below capacity, a capacity pause clears on the
  next scheduler tick (no silent deletion is ever added).

### 3. IPC concurrency and timeouts (Codex)

* One slow request must not stall other requests or pushed events on the shared
  shell connection. Dispatch requests concurrently per session with a bound,
  keep forwarding events while operations run, keep response ids correct.
* Shell and engine timeouts must agree: the shell must not report failure for an
  operation the engine is still running without saying so. Long operations
  either return quickly with an id to poll (preferred where already the case),
  or the shell timeout for that method exceeds the engine's own bound.
* Regression test in `crates/hostify-engine/tests/pipe_integration.rs`: a slow
  method in flight does not delay `ping` and events.

### 4. Settings, staleness, failures (Claude, frontend only)

* Store records per-resource `{ loadedAt, error }`; retained data after a failed
  refresh is labelled stale. Failure is never rendered as an empty list.
* Periodic refresh reloads settings when they are missing or failed.

## Validation responsibilities

* Claude: `pnpm lint`, `pnpm build`, `node --test tests/unit`, `pnpm test:ui`,
  screenshots (light, dark, 900×600) via Playwright + Edge.
* Codex: `cargo test --workspace` (offline tests), `cargo clippy` where it
  already passes; live tests stay opt-in and are reported as unverified.

## Log

* 2026-11-01 Claude: inspected repo, validated audit inputs (see
  `docs/REDESIGN_AUDIT_TRIAGE.md`), wrote this file, handed Codex task C1.
* Codex C1/C2 (engine): site_health, snapshot delete/retention, concurrent pipe dispatch, per-method shell timeouts, Rust redaction, Caddy headers/compression/.well-known, forwarded-header trust, version reporting. Results in docs/REDESIGN_AUDIT_ENGINE.md.
* Claude review of C1/C2: pipe.rs aborts in-flight tasks when a session ends (regression risk for mutations); site_health probes stopped sites. Sent as C3.
* Claude: design direction "Route board" chosen over "Ledger + inspector"; tokens, primitives, Overview, Websites, Site Workspace (8 tabs), Diagnostics, Settings, wizard source-first entry, mock states, unit tests (21 passing).
* Ownership change at the user's request (save Claude usage): Codex now also owns tests/ui/**, src/pages/{Domains,Databases,Runtimes,Activity}.tsx, src/components/{Onboarding,FastPublish,PublishProgress,BuildPanel,EnvVars,AppConfigForm}.tsx and docs/REDESIGN_AUDIT_TRIAGE.md (task C4). Claude reviews.
* Codex C3: pipe sessions detach (not abort) in-flight tasks on disconnect; site_health returns ok:null for stopped sites. Codex C4: restyled remaining pages/components, UI tests (12), triage doc.
* 2026-11-01 Claude final validation: lint 0, build 0, unit 21/21, UI 12/12, screenshot run with no page errors, pipe_integration 11/11. Codex reported cargo engine tests 270 passed / 26 ignored (3 DPAPI tests excluded). Nothing committed. Live Tauri/Cloudflare behaviour not verified.
