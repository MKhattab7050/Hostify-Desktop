import { useMemo, useState } from "react";
import { Plus, RefreshCw, Search, Server } from "lucide-react";
import { tunnelFor, useStore } from "../store";
import { evidence, verdictOf, VERDICT, type Verdict } from "../lib/health";
import { Button, Card, Empty, Freshness, LoadError, PageHeader, useNow, cx } from "../components/ui";
import { SiteBoard } from "../components/SiteBoard";

const FILTERS: { id: "all" | "attention" | "published" | "local" | "stopped"; label: string; test: (v: Verdict, published: boolean) => boolean }[] = [
  { id: "all", label: "All", test: () => true },
  { id: "attention", label: "Needs attention", test: (v) => v === "down" || v === "degraded" },
  { id: "published", label: "Published", test: (_v, p) => p },
  { id: "local", label: "Local only", test: (v, p) => !p && v !== "stopped" },
  { id: "stopped", label: "Stopped", test: (v) => v === "stopped" },
];

export function Websites() {
  const sites = useStore((s) => s.sites); const tunnels = useStore((s) => s.tunnels); const health = useStore((s) => s.health); const deployments = useStore((s) => s.deployments); const tunnelError = useStore((s) => s.meta.tunnels?.error);
  const openWizard = useStore((s) => s.openWizard); const meta = useStore((s) => s.meta.sites); const refresh = useStore((s) => s.refresh);
  const checkAll = useStore((s) => s.checkAllHealth); const healthSupported = useStore((s) => s.healthSupported);
  const [q, setQ] = useState(""); const [filter, setFilter] = useState<(typeof FILTERS)[number]["id"]>("all"); const [checking, setChecking] = useState(false);
  const now = useNow(15000);

  const rows = useMemo(() => sites.map((site) => {
    const hops = evidence(site, tunnelFor(tunnels, site.id), health[site.id], site.publishDeploymentId ? deployments[site.publishDeploymentId] : undefined, now, tunnelError);
    return { site, verdict: verdictOf(site, hops), published: hops[3].state !== "idle" };
  }), [sites, tunnels, health, deployments, now, tunnelError]);

  const counts = Object.fromEntries(FILTERS.map((f) => [f.id, rows.filter((r) => f.test(r.verdict, r.published)).length]));
  const needle = q.trim().toLowerCase();
  const shown = rows.filter((r) => FILTERS.find((f) => f.id === filter)!.test(r.verdict, r.published)
    && (!needle || [r.site.name, r.site.publishHostname, r.site.publicUrl, r.site.localUrl, r.site.kind].some((x) => x?.toLowerCase().includes(needle))))
    .sort((a, b) => a.site.name.localeCompare(b.site.name)).map((r) => r.site);

  if (sites.length === 0) return (
    <div className="mx-auto grid max-w-[1080px] gap-5"><PageHeader title="Websites" />
      <Card>{meta?.error ? <LoadError what="your websites" error={meta.error} onRetry={() => void refresh()} />
        : <Empty icon={<Server size={20} />} title="No websites yet" body="Add a folder, a ZIP or a template. Hostify keeps its own copy, so your original stays untouched."
          action={<Button variant="primary" onClick={() => openWizard()}>New website</Button>} />}</Card>
    </div>
  );

  return (
    <div className="mx-auto grid max-w-[1080px] gap-5">
      <PageHeader title="Websites" sub={<Freshness at={meta?.at} error={meta?.error} onRetry={() => void refresh()} label="List updated" />}>
        {healthSupported && <Button busy={checking} onClick={async () => { setChecking(true); await checkAll(); setChecking(false); }}><RefreshCw size={14} aria-hidden />Check all now</Button>}
        <Button variant="primary" onClick={() => openWizard()}><Plus size={15} aria-hidden />New website</Button>
      </PageHeader>

      <div className="flex flex-wrap items-center gap-3">
        <label className="relative min-w-[220px] flex-1"><span className="sr-only">Search websites</span>
          <Search size={14} className="pointer-events-none absolute start-2.5 top-[10px] text-ink3" aria-hidden />
          <input type="search" value={q} onChange={(e) => setQ(e.target.value)} placeholder="Name, domain or type"
            className="h-9 w-full rounded-ctl border border-line bg-panel ps-8 pe-2 text-ink placeholder:text-ink3 focus:border-brand" /></label>
        <div role="group" aria-label="Filter websites" className="flex flex-wrap gap-1">
          {FILTERS.map((f) => (
            <button key={f.id} type="button" aria-pressed={filter === f.id} onClick={() => setFilter(f.id)}
              className={cx("press h-8 rounded-full border px-3 text-[13px]", filter === f.id ? "border-brand bg-brandsoft font-semibold text-brand" : "border-line bg-panel text-ink2 hover:border-linestrong")}>
              {f.label} <span className="tnum opacity-75">{counts[f.id]}</span>
            </button>))}
        </div>
      </div>

      {!healthSupported && <p className="text-[13px] text-ink3">This engine version can't run fresh reachability checks. Public status shows the last publish verification only.</p>}

      {shown.length ? <SiteBoard sites={shown} caption={`${shown.length} websites`} />
        : <Card><Empty icon={<Search size={20} />} title="No websites match" body={`Nothing is ${FILTERS.find((f) => f.id === filter)!.label.toLowerCase()}${needle ? ` and matches “${q}”` : ""}.`}
            action={<Button onClick={() => { setQ(""); setFilter("all"); }}>Clear search and filters</Button>} /></Card>}
      <p className="sr-only" aria-live="polite">{shown.length} of {sites.length} websites shown</p>
      <Legend />
    </div>
  );
}

function Legend() {
  return (
    <ul className="flex flex-wrap gap-x-5 gap-y-1 text-[12.5px] text-ink3 [--row-bg:var(--chalk)]" aria-label="How to read the route">
      {(["ok", "bad", "wait", "stale", "idle"] as const).map((s) => (
        <li key={s} className="hop" data-state={s} data-first><span className="hop-dot" aria-hidden /><span className="hop-text">{{ ok: "Checked and working", bad: "Checked and failing", wait: "In progress", stale: "Not verified or out of date", idle: "Not in use" }[s]}</span></li>))}
      <li>Public is checked from this PC.</li>
    </ul>
  );
}
export { VERDICT };
