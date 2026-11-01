// Store behaviour around failures: retained data is labelled stale, failures are never turned into empty lists,
// and settings come back once the engine recovers. Uses the preview data layer with injected failures.
import { test, beforeEach } from "node:test";
import assert from "node:assert/strict";
import { api } from "../../src/lib/api.ts";
import { useStore } from "../../src/store.ts";

type Api = Record<string, (...a: unknown[]) => Promise<unknown>>;
const real = { ...(api as unknown as Api) };
const fail = (name: string, message = "Hosting engine is unavailable") => { (api as unknown as Api)[name] = async () => { throw new Error(message); }; };
const restore = () => Object.assign(api, real);
const s = () => useStore.getState();

beforeEach(() => { restore(); useStore.setState({ sites: [], settings: undefined, meta: {}, health: {}, healthSupported: true }); });

test("a failed refresh keeps the last good list and records the failure instead of emptying it", async () => {
  await s().refresh();
  const before = s().sites.length; const at = s().meta.sites?.at;
  assert.ok(before > 0); assert.ok(at);
  fail("listSites", "Hosting engine request timed out");
  await s().refresh();
  assert.equal(s().sites.length, before, "sites were dropped on failure");
  assert.equal(s().meta.sites?.error, "Hosting engine request timed out");
  assert.equal(s().meta.sites?.at, at, "the last-good time must not move on failure");
});

test("one failing resource doesn't block the others (partial failure)", async () => {
  fail("tunnelHealth");
  await s().refresh();
  assert.ok(s().sites.length > 0);
  assert.ok(s().meta.tunnels?.error);
  assert.equal(s().meta.sites?.error, undefined);
});

test("settings load on a later refresh after the engine recovers", async () => {
  fail("getSettings");
  await s().refreshSettings();
  assert.equal(s().settings, undefined);
  assert.ok(s().meta.settings?.error);
  restore();
  await s().refresh(); // the periodic refresh, not a reboot
  assert.ok(s().settings, "settings stayed unavailable after recovery");
  assert.equal(s().meta.settings?.error, undefined);
});

test("refresh doesn't re-request settings once they're loaded", async () => {
  await s().refreshSettings();
  let calls = 0; (api as unknown as Api).getSettings = async () => { calls++; return real.getSettings(); };
  await s().refresh();
  assert.equal(calls, 0);
});

test("an engine without site_health is detected once, not shown as a failing check", async () => {
  await s().refresh();
  fail("siteHealth", "Unknown method site_health");
  await s().checkHealth(s().sites[0].id);
  assert.equal(s().healthSupported, false);
  assert.equal(s().health[s().sites[0].id]?.error, undefined);
});

test("a failed health check keeps the previous evidence and records the error", async () => {
  await s().refresh(); const id = s().sites[0].id;
  await s().checkHealth(id);
  const prev = s().health[id]?.data; assert.ok(prev);
  fail("siteHealth", "network down");
  await s().checkHealth(id);
  assert.equal(s().health[id]?.data, prev);
  assert.equal(s().health[id]?.error, "network down");
  assert.equal(s().health[id]?.checking, false);
});

test("a failed settings save reports failure and keeps the old settings", async () => {
  await s().refreshSettings(); const before = s().settings!;
  fail("saveSettings", "disk full");
  const ok = await s().saveSettings({ ...before, theme: "dark" });
  assert.equal(ok, false);
  assert.equal(s().settings, before);
  assert.ok(s().toasts.some((t) => t.kind === "error" && /disk full/.test(t.text)));
});
