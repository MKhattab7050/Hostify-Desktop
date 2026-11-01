import { useCallback, useEffect, useState, type ReactNode } from "react";
import { ArrowLeft, Clipboard, ExternalLink, FolderOpen, GitBranch, Play, RefreshCw, Rocket, RotateCw, Square, Trash2, Upload } from "lucide-react";
import { useStore, type SiteTab } from "../store";
import { api } from "../lib/api";
import { holdsResources, isActive, publishPill } from "../lib/publish";
import { redact } from "../lib/redact";
import { siteProblems, VERDICT } from "../lib/health";
import type { Deployment, GithubPendingPush, GithubSource, Site, SourceKind } from "../lib/types";
import { Button, Card, Confirm, Empty, Field, Freshness, LoadError, Modal, Notice, Pill, SectionTitle, Skeleton, Tabs, cx, fmtAgo, fmtBytes, fmtFiles, fmtTime, tabPanelProps } from "../components/ui";
import { useSiteEvidence } from "../components/Route";
import { siteSubtitle } from "../components/SiteBoard";
import { useSiteActions } from "../components/siteActions";
import { PublishProgress } from "../components/PublishProgress";
import { BuildPanel } from "../components/BuildPanel";
import { EnvVars } from "../components/EnvVars";
import { AppLogs, AppSettingsForm } from "../components/AppDetails";
import { SiteBackups } from "../components/site/SiteBackups";
import { SiteMonitoring } from "../components/site/SiteMonitoring";

const TABS: { id: SiteTab; label: string }[] = [
  { id: "overview", label: "Overview" }, { id: "deployments", label: "Deployments" }, { id: "logs", label: "Logs" }, { id: "domains", label: "Domains" },
  { id: "environment", label: "Environment" }, { id: "backups", label: "Backups" }, { id: "monitoring", label: "Monitoring" }, { id: "settings", label: "Settings" },
];
const isApp = (s: Site) => !!s.kind && s.kind !== "static";

export function SiteWorkspace() {
  const siteId = useStore((s) => s.siteId); const site = useStore((s) => s.sites.find((x) => x.id === siteId));
  const tab = useStore((s) => s.siteTab); const setTab = useStore((s) => s.setSiteTab); const go = useStore((s) => s.go);
  const loadedAt = useStore((s) => s.meta.sites?.at);
  const check = useStore((s) => s.checkHealth);
  useEffect(() => { if (siteId) void check(siteId); }, [siteId, check]);

  if (!site) return (
    <div className="mx-auto max-w-[720px] pt-6"><Card><Empty icon={<ArrowLeft size={20} />} title="This website isn't here any more"
      body={loadedAt ? "It may have been removed. The list was refreshed " + fmtAgo(loadedAt) + "." : "The website list hasn't loaded."}
      action={<Button onClick={() => go("websites")}>Back to Websites</Button>} /></Card></div>
  );

  return (
    <div className="mx-auto grid max-w-[1080px] gap-5">
      <Header site={site} />
      <div>
        <Tabs label={`${site.name} sections`} idBase="site" value={tab} onChange={setTab} tabs={TABS} />
        <div {...tabPanelProps("site", tab)} className="pt-6 outline-none">
          {tab === "overview" && <OverviewTab site={site} />}
          {tab === "deployments" && <DeploymentsTab site={site} />}
          {tab === "logs" && <LogsTab site={site} />}
          {tab === "domains" && <DomainsTab site={site} />}
          {tab === "environment" && <EnvironmentTab site={site} />}
          {tab === "backups" && <SiteBackups site={site} />}
          {tab === "monitoring" && <SiteMonitoring site={site} />}
          {tab === "settings" && <SettingsTab site={site} />}
        </div>
      </div>
    </div>
  );
}

function Header({ site }: { site: Site }) {
  const go = useStore((s) => s.go); const openWizard = useStore((s) => s.openWizard);
  const act = useSiteActions(); const busy = act.busy[site.id];
  const { verdict } = useSiteEvidence(site); const v = VERDICT[verdict];
  const published = holdsResources(site.publishState) || !!site.publicUrl;
  return (
    <header className="grid gap-1">
      <button type="button" onClick={() => go("websites")} className="press flex w-fit items-center gap-1 rounded text-[13px] text-ink3 hover:text-ink"><ArrowLeft size={13} className="rtl:rotate-180" aria-hidden />Websites</button>
      <div className="flex flex-wrap items-start justify-between gap-x-6 gap-y-3">
        <div className="min-w-0">
          <h1 className="break-words text-[30px] font-bold leading-tight">{site.name}</h1>
          <p className="mt-1 flex flex-wrap items-baseline gap-x-2 text-ink2">
            <span className={cx("font-display text-[17px] font-semibold", { ok: "text-ok", bad: "text-bad", wait: "text-warn", idle: "text-ink2" }[v.tone])}>{v.text}</span>
            <span aria-hidden>·</span><span className="truncate">{siteSubtitle(site)}</span>
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          {site.status === "running"
            ? <><Button busy={busy === "restart"} disabled={!!busy} onClick={() => act.restart(site)}><RotateCw size={14} aria-hidden />Restart</Button>
                <Button busy={busy === "stop"} disabled={!!busy} onClick={() => act.stop(site)}><Square size={13} aria-hidden />Stop</Button></>
            : <Button busy={busy === "start"} disabled={!!busy || site.status === "starting"} onClick={() => act.start(site)}><Play size={14} aria-hidden />Start</Button>}
          {site.publicUrl ? <Button onClick={() => act.openPublic(site)}><ExternalLink size={14} aria-hidden />Visit</Button>
            : <Button busy={busy === "preview"} disabled={!!busy || site.status !== "running"} title={site.status !== "running" ? "Start the website to preview it" : undefined} onClick={() => act.preview(site)}><FolderOpen size={14} aria-hidden />Preview</Button>}
          {!published && !isActive(site.publishState) && <Button variant="primary" onClick={() => openWizard(site.id)}><Rocket size={14} aria-hidden />Publish</Button>}
        </div>
      </div>
    </header>
  );
}

// ---------- Overview ----------
function Stop({ label, children, detail, tone }: { label: string; children: ReactNode; detail?: ReactNode; tone: string }) {
  return (
    <div className="min-w-0 border-s border-line px-4 py-3.5 first:border-0">
      <p className="text-[12.5px] text-ink3">{label}</p>
      <p className={cx("mt-0.5 truncate font-display text-[18px] font-semibold", tone)}>{children}</p>
      {detail && <p className="truncate text-[12.5px] text-ink3">{detail}</p>}
    </div>
  );
}

function OverviewTab({ site }: { site: Site }) {
  const { hops, deployment, health } = useSiteEvidence(site); const openSite = useStore((s) => s.openSite); const openWizard = useStore((s) => s.openWizard);
  const problems = siteProblems(site, hops);
  const tone = (s: string) => ({ ok: "text-ok", bad: "text-bad", wait: "text-warn", idle: "text-ink3", stale: "text-ink2" }[s] ?? "");
  return (
    <div className="grid gap-6">
      <section aria-label="Route from this PC to the internet">
        <div className="grid grid-cols-4 overflow-hidden rounded-card border border-line bg-panel max-[900px]:grid-cols-2">
          {hops.map((h) => <Stop key={h.key} label={h.key === "public" ? "Public, from this PC" : h.label} tone={tone(h.state)}
            detail={h.at ? fmtAgo(h.at) : h.state === "stale" ? "not verified" : undefined}>{h.text}</Stop>)}
        </div>
        <div className="mt-2 flex items-center justify-between gap-3"><Freshness at={health?.at} error={health?.error} label="Checked" /></div>
      </section>

      {problems.map((p) => (
        <Notice key={p.id} tone={p.severity} title={p.title} action={p.action?.tab && p.action.tab !== "overview" ? <Button size="sm" onClick={() => openSite(site.id, p.action!.tab)}>{p.action.label}</Button> : undefined}>{p.detail}</Notice>))}

      {deployment && (isActive(site.publishState) || site.publishState === "recovery_required") && (
        <section aria-labelledby="pub-t"><SectionTitle id="pub-t" title={`Publishing ${deployment.hostname ?? ""}`} />
          <Card className="p-4"><PublishProgress deployment={deployment} onRepublish={() => openWizard(site.id)} /></Card></section>)}

      <section aria-labelledby="facts-t">
        <SectionTitle id="facts-t" title="Details" />
        <Card><dl className="grid grid-cols-[180px_minmax(0,1fr)] px-4 py-1 [&>dd]:ps-4 [&>dd]:border-t [&>dd]:border-line [&>dd]:py-2.5 [&>dt]:border-t [&>dt]:border-line [&>dt]:py-2.5 [&>dt]:text-ink2 [&>*:nth-child(-n+2)]:border-0">
          <dt>Public address</dt><dd className="selectable break-all">{site.publicUrl ?? site.publishHostname ?? "Not published"}</dd>
          <dt>On this PC</dt><dd className="selectable break-all">{site.localUrl}</dd>
          <dt>Type</dt><dd>{site.kind === "node" ? "Node.js application" : site.kind === "php" ? "PHP application" : "Static website"}{site.runtimeVersion ? `, runtime ${site.runtimeVersion}` : ""}</dd>
          <dt>Files</dt><dd>{fmtFiles(site.fileCount)}, {fmtBytes(site.sizeBytes)}</dd>
          <dt>Last published</dt><dd>{deployment?.finishedAt && deployment.state === "published" ? `${fmtTime(deployment.finishedAt)} (history, not current status)` : site.publishState === "published" ? "Yes" : "Never"}</dd>
          <dt>Starts with Hostify</dt><dd>{site.autoStart ? "Yes" : "No"}</dd>
          <dt>Updated</dt><dd>{fmtTime(site.updatedAt)}</dd>
        </dl></Card>
      </section>
    </div>
  );
}

// ---------- Deployments ----------
function DeploymentsTab({ site }: { site: Site }) {
  const openWizard = useStore((s) => s.openWizard); const setDeployment = useStore((s) => s.setDeployment);
  const current = useStore((s) => (site.publishDeploymentId ? s.deployments[site.publishDeploymentId] : undefined));
  const [list, setList] = useState<Deployment[]>(); const [err, setErr] = useState<string>(); const [updating, setUpdating] = useState(false);
  const load = useCallback(() => { api.listDeployments(site.id).then((l) => { setList(l ?? []); setErr(undefined); }).catch((e) => setErr((e as Error).message)); }, [site.id]);
  useEffect(load, [load, site.publishState]);
  useEffect(() => { if (site.publishDeploymentId && !current) api.getDeployment(site.publishDeploymentId).then((d) => d && setDeployment(d)).catch(() => {}); }, [site.publishDeploymentId, current, setDeployment]);
  const published = holdsResources(site.publishState);
  return (
    <div className="grid gap-7">
      <section aria-labelledby="ship-t">
        <SectionTitle id="ship-t" title="Ship a new version" />
        <Card className="grid gap-4 p-4">
          <p className="text-[13.5px] text-ink2">Swap in new files from a folder or ZIP. The current version keeps running until the new one is in place{isApp(site) ? ", and application code must be trusted and built before it runs" : ""}.</p>
          <div className="flex flex-wrap gap-2">
            <Button onClick={() => setUpdating(true)}><Upload size={14} aria-hidden />Update files</Button>
            {!published && !isActive(site.publishState) && <Button variant="primary" onClick={() => openWizard(site.id)}><Rocket size={14} aria-hidden />Publish to a domain</Button>}
          </div>
          {isApp(site) && <div className="border-t border-line pt-4"><BuildPanel site={site} compact={false} /></div>}
        </Card>
      </section>
      {current && (isActive(current.state) || current.state === "recovery_required" || current.state === "failed") && (
        <section aria-labelledby="cur-t"><SectionTitle id="cur-t" title={`Current publish: ${current.hostname ?? ""}`} />
          <Card className="p-4"><PublishProgress deployment={current} onRepublish={() => openWizard(site.id)} /></Card>
          <p className="mt-2 text-[12.5px] text-ink3">You can leave this screen. Publishing continues in the hosting engine and its state is kept here.</p></section>)}
      <section aria-labelledby="hist-t">
        <SectionTitle id="hist-t" title="Publish history" />
        <Card>
          {err ? <LoadError what="publish history" error={err} onRetry={load} />
            : !list ? <div className="p-4"><Skeleton className="h-10" /></div>
            : list.length === 0 ? <p className="p-4 text-ink2">Never published. This website runs on this PC only.</p>
            : <ul>{list.map((d) => { const pill = publishPill(d.state); return (
                <li key={d.id} className="flex flex-wrap items-center gap-3 border-t border-line px-4 py-3 first:border-0">
                  <div className="min-w-0 flex-1"><p className="truncate font-medium">{d.hostname ?? "Unknown domain"}</p>
                    <p className="text-[12.5px] text-ink3">Started {fmtTime(d.startedAt)}{d.finishedAt ? `, finished ${fmtTime(d.finishedAt)}` : ""}{d.error ? ` · ${d.error}` : ""}</p></div>
                  <Pill tone={pill.tone} busy={pill.busy}>{pill.text}</Pill>
                </li>); })}</ul>}
        </Card>
        <p className="mt-2 text-[12.5px] text-ink3">History records what happened at the time. Whether the website works now is on the Overview tab.</p>
      </section>
      {updating && <UpdateFiles site={site} onClose={() => setUpdating(false)} />}
    </div>
  );
}

function UpdateFiles({ site, onClose }: { site: Site; onClose: () => void }) {
  const toast = useStore((s) => s.toast); const refresh = useStore((s) => s.refresh);
  const [busy, setBusy] = useState<SourceKind>(); const [err, setErr] = useState<string>();
  async function pick(kind: SourceKind) {
    setBusy(kind); setErr(undefined);
    try {
      const path = await api.pickPath(kind); if (!path) return;
      const rep = await api.validateSource(path, kind);
      if (!rep.ok) { setErr(rep.errors[0] ?? "Those files can't be hosted."); return; }
      await api.updateSiteFiles(site.id, path, kind); await refresh();
      toast("ok", isApp(site) ? "New files staged. Trust and build them on the Deployments tab." : "Files updated. The previous version is kept."); onClose();
    } catch (e) { setErr((e as Error).message); } finally { setBusy(undefined); }
  }
  return (
    <Modal title={`Update ${site.name}`} onClose={onClose}>
      <p className="mb-4 text-ink2">Hostify checks the new files, then swaps them in one step. If anything fails, the current version keeps running.</p>
      <div className="grid grid-cols-2 gap-3">
        <Button busy={busy === "directory"} disabled={!!busy} onClick={() => pick("directory")}><FolderOpen size={15} aria-hidden />Choose folder</Button>
        <Button busy={busy === "zip"} disabled={!!busy} onClick={() => pick("zip")}><Upload size={15} aria-hidden />Choose ZIP</Button>
      </div>
      {err && <p role="alert" className="selectable mt-3 text-bad">{err}</p>}
    </Modal>
  );
}

// ---------- Logs ----------
function LogsTab({ site }: { site: Site }) {
  if (isApp(site)) return <Card className="p-4"><AppLogs site={site} /></Card>;
  return <StaticLogs site={site} />;
}
function StaticLogs({ site }: { site: Site }) {
  const toast = useStore((s) => s.toast);
  const [lines, setLines] = useState<string[]>(); const [err, setErr] = useState<string>(); const [at, setAt] = useState<number>();
  const load = useCallback(() => { api.siteLogs(site.id, 300).then((l) => { setLines(l ?? []); setErr(undefined); setAt(Date.now()); }).catch((e) => setErr((e as Error).message)); }, [site.id]);
  useEffect(() => { load(); const t = setInterval(() => { if (!document.hidden) load(); }, 5000); return () => clearInterval(t); }, [load]);
  return (
    <section aria-labelledby="log-t">
      <SectionTitle id="log-t" title="Request log"><Freshness at={at} error={lines ? err : undefined} onRetry={load} />
        <Button size="sm" variant="ghost" disabled={!lines?.length} onClick={async () => {
          try { await navigator.clipboard.writeText(redact(lines!.join("\n"))); toast("ok", "Copied. Common secret patterns were masked; check before sharing."); } catch { toast("error", "Windows blocked clipboard access."); } }}>
          <Clipboard size={13} aria-hidden />Copy</Button></SectionTitle>
      <Card>{!lines ? (err ? <LoadError what="the log" error={err} onRetry={load} /> : <div className="p-4"><Skeleton className="h-24" /></div>)
        : <pre className="selectable max-h-[52vh] overflow-auto whitespace-pre-wrap break-all p-4 font-mono text-[12px] leading-5 text-ink2">{lines.length ? lines.join("\n") : "No requests logged yet."}</pre>}</Card>
    </section>
  );
}

// ---------- Domains ----------
function DomainsTab({ site }: { site: Site }) {
  const domains = useStore((s) => s.domains.filter((d) => d.siteId === site.id || d.id === site.domainId));
  const cf = useStore((s) => s.cf); const openWizard = useStore((s) => s.openWizard); const toast = useStore((s) => s.toast); const refresh = useStore((s) => s.refresh);
  const go = useStore((s) => s.go);
  const [unpublishing, setUnpublishing] = useState(false);
  const published = holdsResources(site.publishState);
  const dns = { unconfigured: "Not set up", pending: "Waiting", configured: "In place", conflict: "Conflicts with an existing record", error: "Error" } as const;
  return (
    <div className="grid gap-6">
      {domains.length === 0 && !site.publishHostname
        ? <Card><Empty icon={<Rocket size={20} />} title="No domain yet" body={cf.connected ? "Publish this website to a domain in your Cloudflare account. You approve the DNS change first." : "Connect Cloudflare, then publish this website to one of your domains. You approve the DNS change first."}
            action={<Button variant="primary" disabled={isActive(site.publishState)} onClick={() => openWizard(site.id)}>Publish to a domain</Button>} /></Card>
        : <Card><ul>{(domains.length ? domains : [{ id: "pending", hostname: site.publishHostname!, dnsStatus: "pending" as const, httpsVerified: false, zoneName: "", zoneId: "" }]).map((d) => (
            <li key={d.id} className="flex flex-wrap items-center gap-3 border-t border-line px-4 py-3 first:border-0">
              <div className="min-w-0 flex-1"><p className="selectable truncate font-semibold">{d.hostname}</p>
                <p className="text-[12.5px] text-ink3">DNS record: {dns[d.dnsStatus]} · HTTPS {d.httpsVerified ? "verified at publish" : "not verified yet"}</p></div>
              {site.publicUrl && <Button size="sm" onClick={() => api.openExternal(site.publicUrl!)}><ExternalLink size={13} aria-hidden />Visit</Button>}
            </li>))}</ul></Card>}
      {published && <section aria-labelledby="unp-t"><SectionTitle id="unp-t" title="Unpublish" />
        <Card className="flex flex-wrap items-center justify-between gap-3 p-4"><p className="max-w-[60ch] text-[13.5px] text-ink2">Removes the DNS record and tunnel route Hostify created. The website keeps running on this PC. Records Hostify didn't create are left alone.</p>
          <Button variant="danger" disabled={isActive(site.publishState)} title={isActive(site.publishState) ? "Wait for publishing to finish or stop" : undefined} onClick={() => setUnpublishing(true)}>Unpublish</Button></Card></section>}
      <p className="text-[12.5px] text-ink3">All domains and your Cloudflare connection are on the <button type="button" className="font-medium text-brand hover:underline" onClick={() => go("domains")}>Domains</button> page.</p>
      {unpublishing && <Confirm title={`Unpublish ${site.publishHostname ?? site.name}?`} action="Unpublish" onClose={() => setUnpublishing(false)}
        onConfirm={async () => { await api.unpublishSite(site.id); await refresh(); toast("ok", "Unpublished. The website still runs on this PC."); }}>
        <p>Visitors to {site.publishHostname ?? "the domain"} will stop reaching this website once DNS caches expire. Hostify removes only the DNS record and tunnel route it created.</p>
      </Confirm>}
    </div>
  );
}

// ---------- Environment ----------
function EnvironmentTab({ site }: { site: Site }) {
  const openSite = useStore((s) => s.openSite);
  if (!isApp(site)) return <Card><Empty icon={<Rocket size={20} />} title="Static websites don't use environment variables" body="Files are served as they are. Node.js and PHP applications read variables you set here when they start." /></Card>;
  return (
    <div className="grid gap-3">
      <p className="text-[13.5px] text-ink2">Secret values are stored encrypted and only shown when you ask. Changes apply the next time the website starts.</p>
      <Card className="p-4"><EnvVars site={site} /></Card>
      <p className="text-[12.5px] text-ink3">Database credentials linked from the Databases page are added here automatically. <button type="button" className="font-medium text-brand hover:underline" onClick={() => openSite(site.id, "backups")}>See linked databases</button></p>
    </div>
  );
}

// ---------- Settings ----------
function SettingsTab({ site }: { site: Site }) {
  const [removing, setRemoving] = useState(false);
  const published = holdsResources(site.publishState);
  return (
    <div className="grid gap-7">
      {isApp(site) && <section aria-labelledby="app-t"><SectionTitle id="app-t" title="Application" /><Card className="p-4"><AppSettingsForm site={site} onRebuild={() => {}} /></Card></section>}
      <section aria-labelledby="src-t"><SectionTitle id="src-t" title="Source" />
        <Card className="grid gap-1 p-4"><p className="text-[13.5px] text-ink2">Imported from</p><p className="selectable break-all">{site.sourcePath}</p>
          <p className="mt-1 text-[12.5px] text-ink3">Hostify works on its own copy. The original is never changed.</p></Card></section>
      <GithubSourceSection site={site} />
      <section aria-labelledby="rm-t"><SectionTitle id="rm-t" title="Remove website" />
        <Card className="flex flex-wrap items-center justify-between gap-3 border-bad/40 p-4">
          <p className="max-w-[60ch] text-[13.5px] text-ink2">{published ? "Unpublish it on the Domains tab first. Hostify won't remove a website that still has Cloudflare resources." : "Stops the website and removes it from Hostify. You choose what happens to its files."}</p>
          <Button variant="danger" disabled={published || isActive(site.publishState)} title={published ? "Unpublish first" : undefined} onClick={() => setRemoving(true)}><Trash2 size={14} aria-hidden />Remove…</Button>
        </Card></section>
      {removing && <RemoveDialog site={site} onClose={() => setRemoving(false)} />}
    </div>
  );
}

function RemoveDialog({ site, onClose }: { site: Site; onClose: () => void }) {
  const toast = useStore((s) => s.toast); const refresh = useStore((s) => s.refresh); const go = useStore((s) => s.go);
  const [deleteFiles, setDeleteFiles] = useState(false);
  return (
    <Confirm title={`Remove ${site.name}?`} action={`Remove ${site.name}`} typeName={site.name} onClose={onClose}
      onConfirm={async () => { await api.removeSite(site.id, deleteFiles); toast("ok", `${site.name} removed`); go("websites"); await refresh(); }}>
      <p className="font-medium">What's deleted</p>
      <ul className="mt-1 list-disc ps-5 text-ink2"><li>The website's entry, publish history and environment variables (including secrets)</li>{deleteFiles && <li>Hostify's copy of the files</li>}</ul>
      <p className="mt-3 font-medium">What stays on this PC</p>
      <ul className="mt-1 list-disc ps-5 text-ink2"><li>Linked databases and their backups (they're unlinked, not deleted)</li><li>File snapshots and logs in Hostify's data folder</li>{!deleteFiles && <li>Hostify's copy of the files</li>}<li>Your original folder or ZIP</li></ul>
      <label className="mt-4 flex items-center gap-2"><input type="checkbox" checked={deleteFiles} onChange={(e) => setDeleteFiles(e.target.checked)} />Also delete Hostify's copy of the files</label>
    </Confirm>
  );
}

/** Honest scope: this records a repository and lets you reject pushes. It does not fetch, build or deploy. */
function GithubSourceSection({ site }: { site: Site }) {
  const toast = useStore((s) => s.toast);
  const [src, setSrc] = useState<GithubSource>(); const [pushes, setPushes] = useState<GithubPendingPush[]>(); const [err, setErr] = useState<string>();
  const [draft, setDraft] = useState({ repository: "", branch: "main" }); const [busy, setBusy] = useState(false);
  const load = useCallback(() => {
    Promise.all([api.githubSourceStatus(site.id), api.githubPendingPushes(site.id)]).then(([s, p]) => { setSrc(s); setDraft({ repository: s.repository, branch: s.branch || "main" }); setPushes(p ?? []); setErr(undefined); })
      .catch((e) => setErr((e as Error).message));
  }, [site.id]);
  useEffect(load, [load]);
  const valid = /^[a-z0-9_.-]+\/[a-z0-9_.-]+$/i.test(draft.repository) && /^[a-z0-9_./-]+$/i.test(draft.branch) && !draft.branch.includes("..") && !/^\/|\/$|\/\//.test(draft.branch);
  async function save(enabled: boolean) {
    setBusy(true);
    try { const s = await api.githubConfigureSource(site.id, draft.repository, draft.branch, enabled); setSrc(s); toast("ok", enabled ? "Push review on. Nothing is built or deployed automatically." : "Push review off. Pending pushes were rejected."); load(); }
    catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
  }
  const waiting = pushes?.filter((p) => p.state === "awaiting_review") ?? [];
  return (
    <section aria-labelledby="gh-t">
      <SectionTitle id="gh-t" title="GitHub push review" />
      <Card className="grid gap-3 p-4">
        <p className="flex items-start gap-2 text-[13.5px] text-ink2"><GitBranch size={15} className="mt-0.5 shrink-0" aria-hidden />
          Records which repository and branch this website comes from, and keeps a review list of signed pushes. This version has no webhook listener on this PC, so pushes arrive only if something else delivers them, and nothing is downloaded, built or deployed from GitHub.</p>
        {err ? <LoadError what="GitHub settings" error={err} onRetry={load} /> : !src ? <Skeleton className="h-16" /> : <>
          <div className="grid grid-cols-2 gap-3 max-[900px]:grid-cols-1">
            <Field label="Repository" placeholder="owner/repository" value={draft.repository} disabled={busy} onChange={(e) => setDraft({ ...draft, repository: e.target.value.trim() })}
              error={draft.repository && !/^[a-z0-9_.-]+\/[a-z0-9_.-]+$/i.test(draft.repository) ? "Use the form owner/repository." : undefined} />
            <Field label="Branch" value={draft.branch} disabled={busy} onChange={(e) => setDraft({ ...draft, branch: e.target.value.trim() })} />
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {src.enabled ? <><Button busy={busy} disabled={!valid} onClick={() => save(true)}>Save</Button><Button variant="danger" disabled={busy} onClick={() => save(false)}>Turn off and reject pending</Button></>
              : <Button variant="primary" busy={busy} disabled={!valid} title={!valid ? "Enter a repository and branch first" : undefined} onClick={() => save(true)}>Turn on push review</Button>}
            <span className="text-[13px] text-ink3">{src.enabled ? `On for ${src.repository}@${src.branch}` : "Off"}</span>
          </div>
          {src.enabled && <div className="border-t border-line pt-3">
            <div className="flex items-center justify-between"><p className="font-medium">Waiting for review ({waiting.length})</p><Button size="sm" variant="ghost" onClick={load}><RefreshCw size={13} aria-hidden />Refresh</Button></div>
            {waiting.length === 0 ? <p className="text-[13px] text-ink3">No pushes waiting.</p> : <ul className="mt-1">{waiting.map((p) => (
              <li key={p.deliveryId} className="flex items-center gap-3 py-1.5"><span className="selectable font-mono text-[12.5px]">{p.commitSha.slice(0, 12)}</span><span className="flex-1 text-[12.5px] text-ink3">{p.branch}</span>
                <Button size="sm" variant="danger" onClick={async () => { try { await api.githubRejectPush(site.id, p.deliveryId); load(); } catch (e) { toast("error", (e as Error).message); } }}>Reject</Button></li>))}</ul>}
          </div>}
        </>}
      </Card>
    </section>
  );
}
