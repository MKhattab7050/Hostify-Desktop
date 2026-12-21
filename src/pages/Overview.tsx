import { useEffect, useMemo, useState } from "react";
import { AlertTriangle, CheckCircle2, FolderOpen, LayoutTemplate, Plus, RefreshCw } from "lucide-react";
import { api, listen } from "../lib/api";
import type { ComponentName, Deployment } from "../lib/types";
import { tunnelFor, useStore, type Resource } from "../store";
import { evidence, siteProblems, verdictOf, type Problem } from "../lib/health";
import { publishPill } from "../lib/publish";
import { Button, Card, Freshness, Meter, Notice, PageHeader, Pill, SectionTitle, Skeleton, cx, fmtAgo, fmtBytes, useNow } from "../components/ui";
import { SiteBoard } from "../components/SiteBoard";
import { Logo } from "../components/Sidebar";

function useFleet() {
  const sites = useStore((s) => s.sites); const tunnels = useStore((s) => s.tunnels); const health = useStore((s) => s.health); const deployments = useStore((s) => s.deployments); const tunnelError = useStore((s) => s.meta.tunnels?.error);
  const now = useNow(15000);
  return useMemo(() => sites.map((site) => {
    const hops = evidence(site, tunnelFor(tunnels, site.id), health[site.id], site.publishDeploymentId ? deployments[site.publishDeploymentId] : undefined, now, tunnelError);
    return { site, hops, verdict: verdictOf(site, hops), problems: siteProblems(site, hops) };
  }), [sites, tunnels, health, deployments, now, tunnelError]);
}

export function Overview() {
  const sites = useStore((s) => s.sites); const openWizard = useStore((s) => s.openWizard);
  const meta = useStore((s) => s.meta); const refresh = useStore((s) => s.refresh);
  const checkAll = useStore((s) => s.checkAllHealth); const healthSupported = useStore((s) => s.healthSupported);
  const health = useStore((s) => s.health);
  const fleet = useFleet();
  const [checking, setChecking] = useState(false);

  const reachable = fleet.filter((f) => f.verdict === "healthy").length;
  const published = fleet.filter((f) => f.hops[3].state !== "idle").length;
  const lastProbe = Math.max(0, ...Object.values(health).map((h) => h.at ?? 0)) || undefined;
  const problems = fleet.flatMap((f) => f.problems).sort((a, b) => (a.severity === b.severity ? 0 : a.severity === "bad" ? -1 : 1));
  // Problems first, then the rest in their own order.
  const order = [...fleet].sort((a, b) => rank(a.verdict) - rank(b.verdict)).map((f) => f.site);

  if (sites.length === 0) return <FirstRun failed={meta.sites?.error} onRetry={refresh} />;

  return (
    <div className="mx-auto grid max-w-[1080px] gap-6">
      <PageHeader title="Overview" sub={
        <span className="flex flex-wrap items-center gap-x-2">
          <span>{sites.length} {sites.length === 1 ? "website" : "websites"}</span><span aria-hidden>·</span>
          <span>{published === 0 ? "none published" : healthSupported ? `${reachable} of ${published} published reachable` : `${published} published, public reachability not verified by this engine`}</span>
          {lastProbe && <><span aria-hidden>·</span><Freshness at={lastProbe} label="checked" /></>}
        </span>}>
        {healthSupported && <Button busy={checking} onClick={async () => { setChecking(true); await checkAll(); setChecking(false); }}><RefreshCw size={14} aria-hidden />Check all now</Button>}
        <Button variant="primary" onClick={() => openWizard()}><Plus size={15} aria-hidden />New website</Button>
      </PageHeader>

      <ComponentsBanner />
      {meta.sites?.error && <Notice tone="warn" title="Website list may be out of date" action={<Button size="sm" onClick={() => void refresh()}>Retry</Button>}>
        <Freshness at={meta.sites.at} error={meta.sites.error} /></Notice>}
      <PartialNotice />


      <section aria-labelledby="attn">
        <SectionTitle id="attn" title={problems.length ? `Needs attention (${problems.length})` : "Needs attention"} />
        {problems.length ? <Problems items={problems} /> : (
          <p className="flex items-center gap-2 text-ink2"><CheckCircle2 size={16} className="text-ok" aria-hidden />
            Nothing failing right now.{!healthSupported && " Public reachability isn't checked by this engine version, so a problem outside this PC wouldn't show here."}</p>)}
      </section>

      <section aria-labelledby="sites">
        <SectionTitle id="sites" title="Websites"><Freshness at={meta.sites?.at} error={meta.sites?.error} onRetry={refresh} /></SectionTitle>
        <SiteBoard sites={order.slice(0, 8)} caption="Websites and their route to the internet" />
        {sites.length > 8 && <button type="button" className="press mt-2 text-[13px] font-medium text-brand hover:underline" onClick={() => useStore.getState().go("websites")}>Show all {sites.length} websites</button>}
      </section>

      <div className="grid grid-cols-[minmax(0,1.35fr)_minmax(0,1fr)] gap-6 max-[1060px]:grid-cols-1">
        <RecentDeployments />
        <ThisPc />
      </div>
    </div>
  );
}

const PART: Partial<Record<Resource, string>> = { tunnels: "tunnel status", domains: "domains", cf: "Cloudflare connection", activity: "activity" };
/** Some requests failed while others worked: name what's stale instead of showing it as empty or current. */
function PartialNotice() {
  const meta = useStore((s) => s.meta); const refresh = useStore((s) => s.refresh); const engineError = useStore((s) => s.engineError);
  const failed = (Object.keys(PART) as Resource[]).filter((r) => meta[r]?.error);
  if (!failed.length || engineError) return null;
  return (
    <Notice tone="warn" title={`Couldn't refresh ${failed.map((r) => PART[r]).join(", ")}`} action={<Button size="sm" onClick={() => void refresh()}>Retry</Button>}>
      Anything that depends on it is marked as not verified. {meta[failed[0]]?.error}
    </Notice>
  );
}

const rank = (v: string) => ({ down: 0, degraded: 1, publishing: 2, unverified: 3, healthy: 4, local: 5, stopped: 6 }[v] ?? 9);

function Problems({ items }: { items: Problem[] }) {
  const openSite = useStore((s) => s.openSite);
  return (
    <ul className="overflow-hidden rounded-card border border-line bg-panel">
      {items.map((p) => (
        <li key={p.id} className={cx("grid grid-cols-[3px_minmax(0,1fr)_auto] items-center gap-x-4 border-t border-line pe-4 first:border-0", "")}>
          <span className={cx("h-full", p.severity === "bad" ? "bg-bad" : "bg-warn")} aria-hidden />
          <div className="min-w-0 py-3">
            <p className="flex items-center gap-2 font-semibold"><AlertTriangle size={15} className={cx("shrink-0", p.severity === "bad" ? "text-bad" : "text-warn")} aria-label={p.severity === "bad" ? "Failing" : "Warning"} />
              <span className="truncate" title={p.title}>{p.title}</span></p>
            <p className="selectable mt-0.5 line-clamp-2 text-[13px] text-ink2">{p.detail}</p>
          </div>
          {p.siteId && p.action && <Button size="sm" onClick={() => openSite(p.siteId!, p.action!.tab)}>{p.action.label}</Button>}
        </li>
      ))}
    </ul>
  );
}

/** Publication history is not availability: these rows say when something was published, the board says whether it works now. */
function RecentDeployments() {
  const sites = useStore((s) => s.sites); const openSite = useStore((s) => s.openSite);
  const ids = sites.filter((s) => s.publishDeploymentId || s.publishState).map((s) => s.id).slice(0, 12).join(",");
  const [rows, setRows] = useState<Deployment[]>(); const [failed, setFailed] = useState(0); const [error, setError] = useState<string>();
  useEffect(() => {
    let live = true; const list = ids ? ids.split(",") : [];
    Promise.allSettled(list.map((id) => api.listDeployments(id))).then((r) => {
      if (!live) return;
      const ok = r.flatMap((x) => (x.status === "fulfilled" ? x.value ?? [] : []));
      const bad = r.filter((x) => x.status === "rejected") as PromiseRejectedResult[];
      setFailed(bad.length); setError(bad[0] ? String((bad[0].reason as Error)?.message ?? bad[0].reason) : undefined);
      setRows(ok.sort((a, b) => Date.parse(b.startedAt) - Date.parse(a.startedAt)).slice(0, 5));
    });
    return () => { live = false; };
  }, [ids]);
  const name = (id: string) => sites.find((s) => s.id === id)?.name ?? "Removed website";
  return (
    <section aria-labelledby="deps">
      <SectionTitle id="deps" title="Recent deployments" />
      <Card className="px-4 py-1">
        {!rows ? <div className="grid gap-2 py-3" role="status" aria-label="Loading deployments"><Skeleton className="h-5" /><Skeleton className="h-5" /></div>
          : rows.length === 0 && !failed ? <p className="py-3 text-ink2">Nothing published yet. Websites run on this PC until you publish them to a domain.</p>
          : <ul>{rows.map((d) => {
              const pill = publishPill(d.state);
              return (
                <li key={d.id} className="flex items-center gap-3 border-t border-line py-2.5 first:border-0">
                  <div className="min-w-0 flex-1">
                    <button type="button" className="press max-w-full truncate rounded text-start font-medium hover:text-brand" onClick={() => openSite(d.siteId, "deployments")}>{d.hostname ?? name(d.siteId)}</button>
                    <p className="truncate text-[12.5px] text-ink3">{name(d.siteId)} · started {fmtAgo(d.startedAt)}</p>
                  </div>
                  <Pill tone={pill.tone} busy={pill.busy}>{pill.text}</Pill>
                </li>);
            })}</ul>}
        {failed > 0 && <p role="status" className="border-t border-line py-2.5 text-[12.5px] text-warn">History for {failed} {failed === 1 ? "website" : "websites"} couldn't load: {error}</p>}
      </Card>
    </section>
  );
}

function ThisPc() {
  const stats = useStore((s) => s.stats); const meta = useStore((s) => s.meta.stats); const engine = useStore((s) => s.engine);
  const free = stats ? stats.diskTotalBytes - stats.diskUsedBytes : 0;
  return (
    <section aria-labelledby="pc">
      <SectionTitle id="pc" title="This PC"><Freshness at={meta?.at} error={meta?.error} label="" /></SectionTitle>
      <Card className="grid gap-3 p-4">
        {stats ? <>
          <Meter label="Processor" value={stats.cpuPercent} detail={`${stats.cpuPercent.toFixed(0)}%`} />
          <Meter label="Memory" value={(stats.ramUsedBytes / stats.ramTotalBytes) * 100} detail={`${fmtBytes(stats.ramUsedBytes)} of ${fmtBytes(stats.ramTotalBytes)}`} />
          <Meter label="Disk" value={(stats.diskUsedBytes / stats.diskTotalBytes) * 100} detail={`${fmtBytes(free)} free`} />
          {stats.diskTotalBytes > 0 && free < 5e9 && <p role="status" className="text-[13px] text-bad">Less than 5 GB free. Updates and backups can fail until you free space.</p>}
          <p className="text-[12.5px] text-ink3">Hostify data: {fmtBytes(stats.hostifyDataBytes)}{engine?.dataDir ? ` in ${engine.dataDir}` : ""}. Visitor traffic isn't measured.</p>
        </> : meta?.error ? <p className="text-[13px] text-warn">Usage couldn't be read: {meta.error}</p>
          : <div className="grid gap-3" role="status" aria-label="Reading system usage"><Skeleton className="h-4" /><Skeleton className="h-4" /><Skeleton className="h-4" /></div>}
      </Card>
    </section>
  );
}

function FirstRun({ failed, onRetry }: { failed?: string; onRetry: () => void }) {
  const openWizard = useStore((s) => s.openWizard);
  if (failed) return (
    <div className="mx-auto grid max-w-[720px] gap-4 pt-6">
      <PageHeader title="Overview" />
      <Notice tone="bad" title="Your websites couldn't be loaded" action={<Button size="sm" onClick={onRetry}>Try again</Button>}>
        This is a connection problem with the hosting engine, not an empty list. {failed}
      </Notice>
    </div>
  );
  return (
    <div className="mx-auto grid max-w-[760px] gap-8 pt-10">
      <ComponentsBanner />
      <div className="grid gap-4">
        <Logo size={40} />
        <h1 className="text-[34px] font-bold leading-[1.1]">Put your first website online</h1>
        <p className="max-w-[56ch] text-[15px] text-ink2">Hostify runs it on this PC first, so you can check it privately. Publishing to your own domain is a separate step you approve.</p>
      </div>
      <ol className="grid grid-cols-4 rounded-card border border-line bg-panel px-5 py-4 [--row-bg:var(--panel)] max-[760px]:grid-cols-2 max-[760px]:gap-y-3" aria-label="The route a website takes">
        {["Your files", "Runs on this PC", "Secure tunnel", "Your domain"].map((t, i) => (
          <li key={t} className="hop" data-state="idle" data-first={i === 0 || undefined}><span className="hop-dot" aria-hidden /><span className="hop-text text-[13.5px] text-ink2">{t}</span></li>
        ))}
      </ol>
      <div className="flex flex-wrap gap-3">
        <Button variant="primary" onClick={() => openWizard()}><FolderOpen size={15} aria-hidden />Add a folder or ZIP</Button>
        <Button onClick={() => openWizard(undefined, "template")}><LayoutTemplate size={15} aria-hidden />Start from a template</Button>
      </div>
    </div>
  );
}

function ComponentsBanner() {
  const engine = useStore((s) => s.engine); const installComponents = useStore((s) => s.installComponents); const toast = useStore((s) => s.toast);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<{ name: string; percent: number }>();
  useEffect(() => {
    let off: (() => void) | undefined; let dead = false;
    listen<{ name: string; percent: number }>("components-progress", setProgress).then((u) => (dead ? u() : (off = u)));
    return () => { dead = true; off?.(); };
  }, []);
  if (!engine) return null;
  const caddyOk = engine.caddy?.ready ?? engine.componentsReady;
  const tunnelOk = engine.cloudflared?.ready ?? engine.componentsReady;
  if (caddyOk && tunnelOk) return null;
  const names: ComponentName[] = [...(caddyOk ? [] : ["caddy" as const]), ...(tunnelOk ? [] : ["cloudflared" as const])];
  async function install() {
    setBusy(true);
    try { await installComponents(names); toast("ok", names.length === 2 ? "Web server and tunnel connector installed" : `${names[0] === "caddy" ? "Caddy" : "cloudflared"} installed`); }
    catch (e) { toast("error", (e as Error).message); }
    finally { setBusy(false); setProgress(undefined); }
  }
  const problem = (c?: { error?: string }) => (c?.error ? ` (${c.error})` : "");
  const blocking = !caddyOk;
  return (
    <Notice tone={blocking ? "bad" : "warn"} title={!caddyOk && !tunnelOk ? "Caddy and cloudflared aren't installed" : !caddyOk ? `Caddy, the web server, is missing or can't run${problem(engine.caddy)}` : `cloudflared is missing${problem(engine.cloudflared)}`}
      action={<Button variant={blocking ? "primary" : "secondary"} busy={busy} onClick={install}>
        {busy ? `Installing${progress ? ` ${progress.name}: ${progress.percent}%` : ""}` : names.length === 2 ? "Install both" : `Install ${names[0] === "caddy" ? "Caddy" : "cloudflared"}`}</Button>}>
      {!caddyOk ? "Websites can't start until it's installed." : "Hosting on this PC works. You need it only to publish to a domain."} Downloaded from the official release and checked against a pinned checksum.
    </Notice>
  );
}
