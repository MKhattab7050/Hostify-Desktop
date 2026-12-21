// Evidence rules: a hop is "ok" only when something actually checked it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { evidence, siteProblems, verdictOf, HEALTH_STALE_MS } from "../../src/lib/health.ts";
import type { Site, SiteHealth, TunnelHealth } from "../../src/lib/types.ts";

const NOW = Date.parse("2026-11-01T12:00:00Z");
const site = (p: Partial<Site> = {}): Site => ({
  id: "s", name: "Shop", sourcePath: "x", localPort: 1, localUrl: "http://127.0.0.1:1", status: "running", autoStart: true,
  fileCount: 1, sizeBytes: 1, createdAt: "", updatedAt: "", publicUrl: "https://shop.example.test", publishState: "published", publishHostname: "shop.example.test", ...p,
});
const tunnel: TunnelHealth = { tunnelId: "t", name: "hostify-s", connected: true, connections: 4, lastChange: "" };
const probe = (local: boolean | null, pub: boolean | null, status = 200): SiteHealth => ({
  siteId: "s", checkedAt: new Date(NOW).toISOString(), process: { state: "running" },
  local: { ok: local, status: local === null ? undefined : 200, detail: "" }, public: { ok: pub, status: pub === null ? undefined : status, detail: "public detail", fromThisPc: true },
});

test("published + running + connected tunnel is NOT reported reachable without a fresh public check", () => {
  const hops = evidence(site(), tunnel, undefined, undefined, NOW);
  assert.equal(hops[3].state, "stale");
  assert.equal(hops[3].text, "Not verified");
  assert.equal(verdictOf(site(), hops), "unverified");
});

test("a passing fresh probe makes the site reachable", () => {
  const hops = evidence(site(), tunnel, { data: probe(true, true), at: NOW }, undefined, NOW);
  assert.deepEqual(hops.map((h) => h.state), ["ok", "ok", "ok", "ok"]);
  assert.equal(verdictOf(site(), hops), "healthy");
});

test("an old probe is shown as stale, not as current", () => {
  const hops = evidence(site(), tunnel, { data: probe(true, true), at: NOW - HEALTH_STALE_MS - 1 }, undefined, NOW + 0);
  assert.equal(hops[3].state, "stale");
  assert.equal(verdictOf(site(), hops), "unverified");
});

test("a failed refresh marks a previously passing probe stale", () => {
  const hops = evidence(site(), tunnel, { data: probe(true, true), at: NOW, error: "timed out" }, undefined, NOW);
  assert.equal(hops[1].state, "stale");
});

test("local OK but public 502 is down, with a specific problem", () => {
  const hops = evidence(site(), tunnel, { data: probe(true, false, 502), at: NOW }, undefined, NOW);
  assert.equal(hops[3].state, "bad");
  assert.equal(verdictOf(site(), hops), "down");
  const p = siteProblems(site(), hops);
  assert.equal(p.length, 1);
  assert.match(p[0].title, /answers on this PC but not at shop\.example\.test/);
});

test("a stopped site's failed local probe is 'not serving', not a failure", () => {
  const s = site({ status: "stopped", publicUrl: undefined, publishState: undefined, publishHostname: undefined });
  const hops = evidence(s, undefined, { data: probe(false, null), at: NOW }, undefined, NOW);
  assert.equal(hops[1].state, "idle");
  assert.equal(verdictOf(s, hops), "stopped");
  assert.deepEqual(siteProblems(s, hops), []);
});

test("a missing tunnel after a failed request says why", () => {
  const hops = evidence(site(), undefined, undefined, undefined, NOW, "request timed out");
  assert.equal(hops[2].state, "stale");
  assert.match(hops[2].detail ?? "", /couldn't be loaded: request timed out/);
});

test("a crash produces a problem even when published", () => {
  const s = site({ status: "error", statusDetail: "exit 255" });
  const hops = evidence(s, tunnel, undefined, undefined, NOW);
  assert.equal(verdictOf(s, hops), "down");
  assert.ok(siteProblems(s, hops).some((p) => p.id === "s-crash" && p.detail === "exit 255"));
});
