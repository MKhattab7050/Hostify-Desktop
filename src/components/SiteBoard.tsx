import { ChevronRight, Play } from "lucide-react";
import { useStore } from "../store";
import type { Site } from "../lib/types";
import { HOP_LABEL } from "../lib/health";
import { RouteHops, useSiteEvidence } from "./Route";
import { IconButton, cx } from "./ui";
import { useSiteActions } from "./siteActions";

const KIND: Record<string, string> = { static: "Static", node: "Node.js", php: "PHP" };
export const GRID = "grid grid-cols-[minmax(150px,1.35fr)_repeat(4,minmax(0,1fr))_64px] items-center";

export function siteSubtitle(site: Site) {
  const host = site.publishHostname ?? site.publicUrl?.replace(/^https?:\/\//, "");
  return [host ?? "Local only", site.kind && site.kind !== "static" ? `${KIND[site.kind]}${site.runtimeVersion ? ` ${site.runtimeVersion.split("-")[0]}` : ""}` : undefined].filter(Boolean).join(" · ");
}

function Row({ site, act }: { site: Site; act: ReturnType<typeof useSiteActions> }) {
  const openSite = useStore((s) => s.openSite);
  const { hops } = useSiteEvidence(site);
  const checking = useStore((s) => !!s.health[site.id]?.checking);
  const busy = act.busy[site.id];
  return (
    <li className={cx(GRID, "group relative border-t border-line px-4 py-3 [--row-bg:var(--panel)] hover:bg-panel2 hover:[--row-bg:var(--panel-2)]")}>
      <div className="min-w-0 pe-3">
        <button type="button" onClick={() => openSite(site.id)} className="press block max-w-full truncate rounded text-start font-semibold hover:text-brand after:absolute after:inset-0 after:content-['']" title={site.name}>
          {site.name}
        </button>
        <p className="truncate text-[12.5px] text-ink3" title={siteSubtitle(site)}>{siteSubtitle(site)}</p>
      </div>
      <RouteHops hops={hops} compact probing={checking} />
      <div className="relative z-[2] flex justify-end gap-0.5">
        {(site.status === "stopped" || site.status === "error") && (
          <IconButton label={`Start ${site.name}`} disabled={!!busy} onClick={() => act.start(site)}><Play size={15} /></IconButton>)}
        <IconButton label={`Open ${site.name}`} onClick={() => openSite(site.id)}><ChevronRight size={16} className="rtl:rotate-180" /></IconButton>
      </div>
    </li>
  );
}

/** The fleet as a route board: one line per website from this PC to the public internet. */
export function SiteBoard({ sites, caption }: { sites: Site[]; caption: string }) {
  const act = useSiteActions();
  return (
    <div className="overflow-hidden rounded-card border border-line bg-panel" role="region" aria-label={caption}>
      <div className={cx(GRID, "bg-panel2 px-4 py-2 text-[12.5px] text-ink3")} aria-hidden>
        <span>Website</span><span>{HOP_LABEL.process}</span><span>{HOP_LABEL.local}</span><span>{HOP_LABEL.tunnel}</span><span title="Checked from this PC">{HOP_LABEL.public}</span><span />
      </div>
      <ul aria-label={caption}>{sites.map((s) => <Row key={s.id} site={s} act={act} />)}</ul>
    </div>
  );
}
