# Redesign audit triage

Source inspection and mock-browser checks; live provider calls, installations and real user data were not exercised. “Fixed” means the identified path was changed, not that all related failures are impossible.

## Frontend findings

| Finding | Classification | Evidence and limits |
|---|---|---|
| Short Bearer tokens and URL passwords leaked in diagnostics | Confirmed defect (fixed) | `src/lib/redact.ts:26`; `tests/unit/redact.test.ts:1` covers both. Pattern-based redaction cannot guarantee removal of arbitrary secrets. |
| Signal path inferred public health | Confirmed defect (fixed) | `src/lib/health.ts:19` uses probes and freshness; `src/store.ts:135` loads site health. A PC-local public probe is not independent external monitoring. |
| Settings did not reload after engine recovery | Confirmed defect (fixed) | `src/store.ts:110` retries missing or failed settings. |
| Refresh failures were silent | Confirmed defect (fixed) | `src/store.ts:110` retains last good data and records errors; `src/components/ui.tsx:194` labels stale data. Activity and server logs now expose failures in `src/pages/Activity.tsx:18`. |
| Guardian did not refresh | Confirmed defect (fixed) | `src/components/site/SiteMonitoring.tsx:50` uses site ticks and a 30-second poll. |
| Snapshot retention stopped at five without deletion | Confirmed defect (fixed) | `src/components/site/SiteBackups.tsx:113` deletes after confirmation; retention still pauses at capacity. |
| Dashboard prioritized catalog and duplicated website cards | Confirmed defect (fixed) | `src/pages/Overview.tsx:48` puts attention before the board; `src/components/PublishWizard.tsx:173` offers sources in the wizard. |
| Theme radios lacked arrow keys | Confirmed defect (fixed) | `src/components/ui.tsx:106` implements keyboard navigation. |
| No error boundary | Confirmed defect (fixed) | `src/components/ui.tsx:355` provides a boundary. Browser crash injection was not added to production. |
| GitHub has no ingestion listener or deployment workflow | Confirmed defect (open) | `src/pages/SiteWorkspace.tsx:329` states that no listener, download, build or deployment is present; `crates/hostify-engine/src/state.rs:892` exposes source management. |
| File snapshots and databases have separate recovery paths | Product recommendation | `src/components/site/SiteBackups.tsx:11` presents both and explains their separate scope. Coordinated recovery remains a product decision. |
| No scheduled database backup | Product recommendation | `src/components/site/SiteBackups.tsx:29` says database backups are on demand. |

## Engine findings

| Finding | Classification | Evidence and limits |
|---|---|---|
| Shared IPC blocking | Confirmed defect (fixed) | `crates/hostify-engine/src/pipe.rs:98`; concurrent dispatch has a regression test in `crates/hostify-engine/tests/pipe_integration.rs`. |
| Shell and engine timeouts disagree | Confirmed defect (open) | `src-tauri/src/engine.rs:170` reports ambiguous completion; bounds at `src-tauri/src/engine.rs:221` do not establish that every child process finishes within them. Partly fixed. |
| Trusted proxy and forwarded headers | Requires live verification | `crates/hostify-core/src/caddy.rs:65` restricts trust to loopback; loopback is not an identity boundary. Verify tunnel, direct preview and framework behavior. |
| Signed delivery | Product recommendation | `crates/hostify-core/src/runtimes.rs:60` pins hashes; publisher signatures and installer/update provenance are separate. |
| Hosted application isolation | Requires live verification | `crates/hostify-engine/src/supervisor.rs:1` supervises processes; no independent sandbox was established. Treat code as running with user privileges. |
| Availability across sleep, sign-out, reboot and update | Product recommendation | `crates/hostify-engine/src/cli.rs:33` creates a logon task; the service path is disabled at line 84. Validate Windows behavior. |
| Desktop single instance | Confirmed defect (open) | `src-tauri/src/lib.rs:171` sets up tray behavior without a desktop single-instance plugin; engine locking exists at `crates/hostify-engine/src/cli.rs:141`. Tray and upgrades need live verification. |
| Cleanup and uninstall disclosure | Product recommendation | `crates/hostify-engine/src/state.rs:1569` unlinks databases and optionally deletes site files. Backup, log and external-resource lifecycle needs decisions; uninstall needs live verification. |
| Environment secret handling | Confirmed defect (open) | `crates/hostify-core/src/env_vars.rs:141` detects URL credentials on import; plain values and arbitrary script output may still contain secrets. Partly fixed. |
| Synchronous filesystem operations | Confirmed defect (fixed) | Identified import/inspection paths use blocking workers at `crates/hostify-engine/src/state.rs:787` and `:1310`; other operations were not exhaustively profiled. |
| Caddy static behavior | Confirmed defect (open) | `crates/hostify-core/src/caddy.rs:65` adds compression, headers and well-known handling; real Caddy validation remains. An opt-in SPA fallback is a product recommendation, not a blanket default. |
| Version mismatch | Confirmed defect (open) | `crates/hostify-engine/src/state.rs:470` reports product version; engine package metadata remains separately versioned. Partly fixed. |
| Generated artifacts | Product recommendation | `Cargo.toml:1` describes the workspace; audit found no tracked `target/**`, `dist/**`, or `gen/**`, without establishing every possible generated path. |
| Clean offline build | Requires live verification | `Cargo.toml:1` uses external dependencies; a cached build does not prove a clean offline Windows toolchain works. |
| GitHub inbox ingestion | Confirmed defect (open) | `crates/hostify-core/src/github_webhooks.rs:1` has validation/persistence primitives; `crates/hostify-engine/src/state.rs:892` manages sources, with no listener identified. |
| Rust redaction | Confirmed defect (fixed) | `crates/hostify-core/src/diagnostics.rs:29`, `crates/hostify-core/src/cloudflare.rs:344` and `crates/hostify-engine/src/mysql.rs:270` cover known patterns; arbitrary secrets are not guaranteed. |

## Follow-up work

1. Add independent external monitoring and notifications with clear probe provenance.
2. Verify Windows hosting readiness across sleep, power, startup, sign-out, reboot and updates.
3. Add scheduled database backups and off-device storage with tested recovery.
4. Implement GitHub polling and a build, preview, approve and deploy workflow.
5. Make rollback reliable across crashes and interrupted file swaps; exercise real recovery.
6. Provide protected preview links with explicit access controls.
7. Add per-site metrics with clear collection and retention limits.
8. Deliver signed updates and verify publisher and installer provenance.
