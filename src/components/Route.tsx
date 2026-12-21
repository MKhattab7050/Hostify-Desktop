import { useMemo } from "react";
import { tunnelFor, useStore } from "../store";
import { evidence, verdictOf, type Hop } from "../lib/health";
import type { Site } from "../lib/types";
import { cx, fmtAgo, useNow } from "./ui";

/** Evidence for one website, recomputed as engine data, probes and the clock change. */
export function useSiteEvidence(site: Site) {
  const tunnel = useStore((s) => tunnelFor(s.tunnels, site.id));
  const health = useStore((s) => s.health[site.id]);
  const deployment = useStore((s) => (site.publishDeploymentId ? s.deployments[site.publishDeploymentId] : undefined));
  const tunnelError = useStore((s) => s.meta.tunnels?.error);
  const now = useNow(15000);
  return useMemo(() => {
    const hops = evidence(site, tunnel, health, deployment, now, tunnelError);
    return { hops, verdict: verdictOf(site, hops), health, tunnel, deployment };
  }, [site, tunnel, health, deployment, now, tunnelError]);
}

const WORD: Record<Hop["state"], string> = { ok: "verified", bad: "failing", wait: "in progress", idle: "not active", stale: "not verified" };

/** Accessible name for a hop: what it is, its state, the evidence and its age. */
export function hopLabel(h: Hop, now = Date.now()) {
  return `${h.label}: ${h.text}, ${WORD[h.state]}${h.at ? `, ${fmtAgo(h.at, now)}` : ""}`;
}

/** One row of the route: four hops joined by a wire. Used inside a 4-column grid track. */
export function RouteHops({ hops, compact, probing }: { hops: Hop[]; compact?: boolean; probing?: boolean }) {
  const now = useNow(15000);
  return (
    <>
      {hops.map((h, i) => (
        <div key={h.key} className={cx("hop pe-2", probing && (h.key === "local" || h.key === "public") && "probing")} data-state={h.state} data-first={i === 0 || undefined}
          role="img" aria-label={hopLabel(h, now)} title={h.detail ?? undefined}>
          <span className="hop-dot" aria-hidden />
          <span className={cx("hop-text min-w-0 truncate", compact ? "text-[13px]" : "text-[13.5px]")}>
            <span className={cx(h.state === "bad" ? "font-medium text-bad" : h.state === "idle" || h.state === "stale" ? "text-ink3" : "text-ink")}>{h.text}</span>
            {h.at && !compact && <span className="ms-1.5 text-[12px] text-ink3">{fmtAgo(h.at, now)}</span>}
          </span>
        </div>
      ))}
    </>
  );
}
