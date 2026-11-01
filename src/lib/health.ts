// Turns engine data into per-hop evidence: process, local HTTP, tunnel, public.
// Rule: a hop is "ok" only when something actually checked it. Inference from stored
// fields (publicUrl, a past deployment) is shown as "unverified", never as working.
import type { Deployment, Site, TunnelHealth } from "./types";
import type { HealthEntry, SiteTab } from "../store";
import { holdsResources, isActive, isVerifying } from "./publish";

export type HopState = "ok" | "bad" | "wait" | "idle" | "stale";
export type HopKey = "process" | "local" | "tunnel" | "public";
export interface Hop { key: HopKey; label: string; state: HopState; text: string; detail?: string; at?: string | number }

export const HOP_LABEL: Record<HopKey, string> = { process: "Process", local: "Local HTTP", tunnel: "Tunnel", public: "Public" };
/** A probe older than this is shown as stale even if it passed. */
export const HEALTH_STALE_MS = 3 * 60_000;

export const isPublished = (s: Site) => !!s.publicUrl || holdsResources(s.publishState);
const probeText = (status?: number, ms?: number) => [status ? String(status) : undefined, ms !== undefined ? `${ms} ms` : undefined].filter(Boolean).join(" · ");

export function evidence(site: Site, tunnel: TunnelHealth | undefined, health: HealthEntry | undefined, deployment: Deployment | undefined, now = Date.now(), tunnelError?: string): Hop[] {
  const h = health?.data; const old = !!health?.at && now - health.at > HEALTH_STALE_MS;
  const stale = (s: HopState): HopState => (s === "ok" && (old || !!health?.error) ? "stale" : s);

  const process: Hop = { key: "process", label: HOP_LABEL.process,
    ...(site.status === "running" ? { state: "ok", text: "Running" }
      : site.status === "error" ? { state: "bad", text: "Crashed" }
      : site.status === "starting" || site.status === "deploying" ? { state: "wait", text: site.status === "starting" ? "Starting" : "Updating" }
      : { state: "idle", text: "Stopped" }),
    detail: site.statusDetail };

  let local: Hop;
  // A stopped process isn't a failing local check; it simply isn't serving.
  if (site.status !== "running") local = { key: "local", label: HOP_LABEL.local, state: "idle", text: "Not serving" };
  else if (h && h.local.ok !== null) local = { key: "local", label: HOP_LABEL.local, state: stale(h.local.ok ? "ok" : "bad"), text: h.local.ok ? probeText(h.local.status, h.local.latencyMs) || "Answering" : h.local.status ? String(h.local.status) : "No answer", detail: h.local.detail, at: h.local.checkedAt ?? h.checkedAt };

  else local = { key: "local", label: HOP_LABEL.local, state: "stale", text: health?.checking ? "Checking" : "Not checked", detail: health?.error ?? "No local check has run yet." };

  const published = isPublished(site);
  let tun: Hop;
  if (!published && !isActive(site.publishState)) tun = { key: "tunnel", label: HOP_LABEL.tunnel, state: "idle", text: "Not published" };
  else if (!tunnel) tun = { key: "tunnel", label: HOP_LABEL.tunnel, state: "stale", text: "Unknown", detail: tunnelError ? `Tunnel status couldn't be loaded: ${tunnelError}` : "Cloudflare hasn't reported this tunnel yet." };
  else tun = { key: "tunnel", label: HOP_LABEL.tunnel, state: tunnel.connected ? "ok" : "bad", text: tunnel.connected ? `${tunnel.connections} ${tunnel.connections === 1 ? "link" : "links"}` : "Disconnected", at: tunnel.lastChange };

  let pub: Hop;
  const lastVerified = deployment?.verification?.lastCheckedAt;
  if (!published && !isActive(site.publishState)) pub = { key: "public", label: HOP_LABEL.public, state: "idle", text: "Local only" };
  else if (isVerifying(site.publishState) || isActive(site.publishState)) pub = { key: "public", label: HOP_LABEL.public, state: "wait", text: "Verifying", detail: deployment?.verification?.message };
  else if (site.publishState === "recovery_required") pub = { key: "public", label: HOP_LABEL.public, state: "bad", text: "Not verified", detail: deployment?.verification?.message ?? "Publishing stopped before the public check passed." };
  else if (h && h.public.ok !== null) pub = { key: "public", label: HOP_LABEL.public, state: stale(h.public.ok ? "ok" : "bad"), text: h.public.ok ? probeText(h.public.status, h.public.latencyMs) || "Reachable" : h.public.status ? String(h.public.status) : "Unreachable", detail: h.public.detail, at: h.public.checkedAt ?? h.checkedAt };
  else pub = { key: "public", label: HOP_LABEL.public, state: "stale", text: health?.checking ? "Checking" : "Not verified",
    detail: lastVerified ? "Verified when it was published, not checked since." : "No public check has run in this session.", at: lastVerified };

  return [process, local, tun, pub];
}

export type Verdict = "down" | "degraded" | "publishing" | "unverified" | "healthy" | "local" | "stopped";
export const VERDICT: Record<Verdict, { text: string; tone: "ok" | "bad" | "wait" | "idle" }> = {
  down: { text: "Down", tone: "bad" }, degraded: { text: "Degraded", tone: "wait" }, publishing: { text: "Publishing", tone: "wait" },
  unverified: { text: "Unverified", tone: "idle" }, healthy: { text: "Reachable", tone: "ok" }, local: { text: "Local only", tone: "ok" }, stopped: { text: "Stopped", tone: "idle" },
};

export function verdictOf(site: Site, hops: Hop[]): Verdict {
  const [p, l, t, pub] = hops;
  if (p.state === "bad") return "down";
  if (isActive(site.publishState)) return "publishing";
  if (p.state === "idle") return isPublished(site) ? "down" : "stopped";
  if (pub.state === "bad") return "down";
  if (l.state === "bad" || t.state === "bad") return "degraded";
  if (!isPublished(site)) return l.state === "ok" ? "local" : "unverified";
  if (pub.state === "ok" && l.state === "ok") return "healthy";
  return "unverified";
}

export interface Problem { id: string; siteId?: string; severity: "bad" | "warn"; title: string; detail: string; action?: { label: string; tab?: SiteTab } }

/** What a person should look at first, most severe first. Only real evidence produces a problem. */
export function siteProblems(site: Site, hops: Hop[]): Problem[] {
  const [p, l, t, pub] = hops; const out: Problem[] = []; const host = site.publishHostname ?? site.publicUrl?.replace(/^https?:\/\//, "");
  if (p.state === "bad") out.push({ id: `${site.id}-crash`, siteId: site.id, severity: "bad", title: `${site.name} has stopped unexpectedly`, detail: site.statusDetail ?? "The process exited. Its logs say why.", action: { label: "View logs", tab: "logs" } });
  else if (p.state === "idle" && isPublished(site)) out.push({ id: `${site.id}-stopped`, siteId: site.id, severity: "bad", title: `${site.name} is published but stopped`, detail: `Visitors to ${host ?? "its domain"} get an error until you start it.`, action: { label: "Open website" } });
  if (site.publishState === "recovery_required") out.push({ id: `${site.id}-recovery`, siteId: site.id, severity: "bad", title: `Publishing ${host ?? site.name} needs your attention`, detail: pub.detail ?? "The public check didn't pass in time.", action: { label: "See what's wrong", tab: "deployments" } });
  else if (site.publishState === "failed") out.push({ id: `${site.id}-failed`, siteId: site.id, severity: "warn", title: `Publishing ${site.name} failed`, detail: "The website still runs on this computer. Nothing public changed.", action: { label: "See what happened", tab: "deployments" } });
  if (p.state === "ok" && pub.state === "bad" && site.publishState !== "recovery_required") out.push({ id: `${site.id}-public`, siteId: site.id, severity: "bad",
    title: l.state === "ok" ? `${site.name} answers on this PC but not at ${host}` : `${host ?? site.name} isn't reachable`, detail: pub.detail ?? `Public check returned ${pub.text}.`, action: { label: "Diagnose", tab: "monitoring" } });
  if (p.state === "ok" && l.state === "bad") out.push({ id: `${site.id}-local`, siteId: site.id, severity: "bad", title: `${site.name} is running but not answering`, detail: l.detail ?? `Local check returned ${l.text}.`, action: { label: "View logs", tab: "logs" } });
  if (t.state === "bad") out.push({ id: `${site.id}-tunnel`, siteId: site.id, severity: "bad", title: `Tunnel for ${site.name} is disconnected`, detail: "Hostify keeps reconnecting. Check this PC's internet connection and firewall.", action: { label: "Open website" } });
  return out;
}
