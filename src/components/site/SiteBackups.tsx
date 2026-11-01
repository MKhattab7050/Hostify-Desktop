import { useCallback, useEffect, useState } from "react";
import { Archive, CheckCircle2, Database, Download, RotateCcw, Trash2 } from "lucide-react";
import { api } from "../../lib/api";
import { useStore } from "../../store";
import type { DatabaseBackup, ManagedDatabase, Site, SiteSnapshot, SiteSnapshotSchedule } from "../../lib/types";
import { Button, Card, Confirm, Freshness, LoadError, Notice, Pill, SectionTitle, Segmented, Skeleton, Switch, fmtAgo, fmtBytes, fmtTime } from "../ui";

const EVERY = [{ value: "24", label: "Daily" }, { value: "72", label: "Every 3 days" }, { value: "168", label: "Weekly" }] as const;

/** File snapshots and database backups for one website, side by side, each stating what it covers. */
export function SiteBackups({ site }: { site: Site }) {
  return (
    <div className="grid gap-7">
      <Covers />
      <FileSnapshots site={site} />
      <SiteDatabases site={site} />
    </div>
  );
}

function Covers() {
  return (
    <div className="grid grid-cols-2 gap-4 max-[900px]:grid-cols-1">
      <div className="rounded-card border border-line bg-panel p-4">
        <p className="flex items-center gap-2 font-semibold"><Archive size={16} className="text-brand" aria-hidden />File snapshot</p>
        <p className="mt-1.5 text-[13px] text-ink2"><strong className="text-ink">Includes</strong> the website's files and the release Hostify runs.</p>
        <p className="mt-1 text-[13px] text-ink2"><strong className="text-ink">Excludes</strong> MySQL databases, secrets stored in Hostify, Cloudflare settings. Project files you added may still contain passwords.</p>
      </div>
      <div className="rounded-card border border-line bg-panel p-4">
        <p className="flex items-center gap-2 font-semibold"><Database size={16} className="text-brand" aria-hidden />Database backup</p>
        <p className="mt-1.5 text-[13px] text-ink2"><strong className="text-ink">Includes</strong> one MySQL database's tables and rows, taken on demand.</p>
        <p className="mt-1 text-[13px] text-ink2"><strong className="text-ink">Excludes</strong> website files and the database user's password. Not scheduled in this version.</p>
      </div>
      <p className="col-span-full text-[13px] text-ink3">Both are stored on this PC, so they don't protect against a disk failure. Export copies somewhere else. To recover a site fully, restore a file snapshot and a database backup taken around the same time.</p>
    </div>
  );
}

function FileSnapshots({ site }: { site: Site }) {
  const toast = useStore((s) => s.toast); const tick = useStore((s) => s.siteTicks[site.id] ?? 0);
  const [list, setList] = useState<SiteSnapshot[]>(); const [sched, setSched] = useState<SiteSnapshotSchedule>();
  const [err, setErr] = useState<string>(); const [at, setAt] = useState<number>();
  const [busy, setBusy] = useState<string>(); const [restore, setRestore] = useState<SiteSnapshot>(); const [del, setDel] = useState<SiteSnapshot>();
  // Engines that report retention fields also implement delete_site_snapshot; older ones have neither.
  const canDelete = sched?.capacity !== undefined;

  const load = useCallback(async () => {
    const [l, s] = await Promise.allSettled([api.listSiteSnapshots(site.id), api.siteSnapshotSchedule(site.id)]);
    if (l.status === "fulfilled") setList(l.value); if (s.status === "fulfilled") setSched(s.value);
    const bad = [l, s].find((x) => x.status === "rejected") as PromiseRejectedResult | undefined;
    setErr(bad ? String((bad.reason as Error)?.message ?? bad.reason) : undefined); if (!bad) setAt(Date.now());
  }, [site.id]);
  useEffect(() => { void load(); }, [load, tick]);

  async function run(key: string, fn: () => Promise<void>) {
    setBusy(key); try { await fn(); } catch (e) { toast("error", (e as Error).message); } finally { setBusy(undefined); }
  }
  const retained = sched?.retained ?? list?.length ?? 0; const capacity = sched?.capacity ?? 5;
  const full = retained >= capacity;

  return (
    <section aria-labelledby="snap-t">
      <SectionTitle id="snap-t" title="File snapshots"><Freshness at={at} error={err} onRetry={() => void load()} /></SectionTitle>
      <Card className="divide-y divide-line">
        <div className="grid gap-3 p-4">
          {sched ? <>
            <Switch label="Scheduled snapshots" desc={sched.enabled ? `Runs ${EVERY.find((e) => e.value === String(sched.everyHours))?.label.toLowerCase()}. Last run ${sched.lastRunUnix ? fmtAgo(sched.lastRunUnix * 1000) : "never"}.` : "Off. Snapshots are taken only when you ask."}
              on={sched.enabled} disabled={!!busy} onChange={(v) => run("sched", async () => setSched(await api.setSiteSnapshotSchedule(site.id, v, sched.everyHours)))} />
            {sched.enabled && <div className="flex flex-wrap items-center gap-3"><span className="text-[13px] text-ink2">How often</span>
              <Segmented label="Snapshot frequency" value={String(sched.everyHours) as "24" | "72" | "168"} options={EVERY.map((e) => ({ ...e }))} disabled={!!busy}
                onChange={(v) => run("sched", async () => setSched(await api.setSiteSnapshotSchedule(site.id, true, Number(v) as 24 | 72 | 168)))} /></div>}
            {sched.pausedForCapacity && <Notice tone="warn" title="Schedule paused: storage limit reached">
              Hostify keeps at most {capacity} snapshots per website and never deletes one on its own. {canDelete ? "Delete an older snapshot below and the schedule resumes." : "This engine version has no delete action; update Hostify to manage retention."}</Notice>}
            {sched.lastError && <Notice tone="bad" title="The last scheduled snapshot failed">{sched.lastError}</Notice>}
          </> : err ? null : <Skeleton className="h-10" />}
          <div className="flex flex-wrap items-center gap-3">
            <Button variant="primary" busy={busy === "create"} disabled={!!busy || full} title={full ? `Limit of ${capacity} reached. Delete one first.` : undefined}
              onClick={() => run("create", async () => { const s = await api.createSiteSnapshot(site.id); setList((l) => [s, ...(l ?? [])]); toast("ok", "Snapshot saved on this PC"); void load(); })}>
              <Archive size={14} aria-hidden />Take snapshot now</Button>
            <span className="tnum text-[13px] text-ink2">{retained} of {capacity} kept{sched?.storageBytes !== undefined ? ` · ${fmtBytes(sched.storageBytes)} on disk` : ""}</span>
          </div>
        </div>
        {!list ? (err ? <LoadError what="snapshots" error={err} onRetry={() => void load()} /> : <div className="p-4"><Skeleton className="h-12" /></div>)
          : list.length === 0 ? <p className="p-4 text-ink2">No snapshots yet.</p>
          : <ul aria-label="Snapshots">{list.map((s) => (
            <li key={s.id} className="flex flex-wrap items-center gap-3 border-t border-line px-4 py-3 first:border-0">
              <div className="min-w-0 flex-1">
                <p className="font-medium">{fmtTime(s.createdAt)} <span className="ms-1 text-[12.5px] font-normal text-ink3">{fmtAgo(s.createdAt)}</span></p>
                <p className="text-[12.5px] text-ink3">{s.fileCount} files · {fmtBytes(s.archiveBytes)}{s.release ? ` · release ${s.release}` : ""}{s.mayContainSecrets ? " · may contain secrets" : ""}</p>
              </div>
              <div className="flex flex-wrap gap-1">
                <Button size="sm" variant="ghost" busy={busy === `v${s.id}`} disabled={!!busy} onClick={() => run(`v${s.id}`, async () => {
                  const r = await api.verifySiteSnapshot(site.id, s.id); if (!r.verified) throw new Error("Integrity check failed: the archive doesn't match its checksum."); toast("ok", "Checksum matches"); })}><CheckCircle2 size={13} aria-hidden />Verify</Button>
                <Button size="sm" variant="ghost" busy={busy === `e${s.id}`} disabled={!!busy} onClick={() => run(`e${s.id}`, async () => {
                  const dest = await api.pickSnapshotDestination(); if (!dest) return;
                  const r = await api.exportSiteSnapshot(site.id, s.id, dest); if (!r.exported) throw new Error("The snapshot wasn't exported.");
                  toast("ok", `Exported ${fmtBytes(r.archiveBytes)}. Store it securely; it may contain passwords.`); })}><Download size={13} aria-hidden />Export</Button>
                <Button size="sm" variant="ghost" disabled={!!busy || site.status !== "stopped"} title={site.status !== "stopped" ? "Stop the website before restoring" : undefined} onClick={() => setRestore(s)}><RotateCcw size={13} aria-hidden />Restore</Button>
                {canDelete && <Button size="sm" variant="ghost" disabled={!!busy} onClick={() => setDel(s)} aria-label={`Delete snapshot from ${fmtTime(s.createdAt)}`}><Trash2 size={13} aria-hidden />Delete</Button>}
              </div>
            </li>))}</ul>}
        {site.status !== "stopped" && list && list.length > 0 && <p className="px-4 py-2.5 text-[12.5px] text-ink3">Restoring replaces the running files, so stop the website first.</p>}
      </Card>
      {restore && <Confirm title={`Restore ${site.name} from ${fmtTime(restore.createdAt)}?`} action="Restore files" typeName={site.name} onClose={() => setRestore(undefined)}
        onConfirm={async () => {
          const r = await api.restoreSiteSnapshot(site.id, restore.id, site.name);
          toast("ok", r.requiresBuild ? "Files staged. Review, trust and build them before they run." : "Files restored. Start the website when ready.");
        }}>
        <p>The website's current files are replaced with this snapshot. Databases are not changed.</p>
        {(site.kind === "node" || site.kind === "php") && <p className="mt-2 text-ink2">Restored application code is staged and needs your trust and a build before it runs.</p>}
      </Confirm>}
      {del && <Confirm title="Delete this snapshot?" action="Delete snapshot" onClose={() => setDel(undefined)}
        onConfirm={async () => { await api.deleteSiteSnapshot(site.id, del.id); toast("ok", "Snapshot deleted"); await load(); }}>
        <p>The snapshot from {fmtTime(del.createdAt)} ({fmtBytes(del.archiveBytes)}) is removed from this PC. Exported copies elsewhere aren't affected. The live website isn't touched.</p>
      </Confirm>}
    </section>
  );
}

function SiteDatabases({ site }: { site: Site }) {
  const go = useStore((s) => s.go); const toast = useStore((s) => s.toast);
  const [dbs, setDbs] = useState<ManagedDatabase[]>(); const [err, setErr] = useState<string>();
  const [backups, setBackups] = useState<Record<string, DatabaseBackup[]>>({}); const [backupErrors, setBackupErrors] = useState<Record<string, string>>({}); const [busy, setBusy] = useState<string>();
  const load = useCallback(() => {
    api.listDatabases().then((l) => { const mine = (l ?? []).filter((d) => d.siteId === site.id); setDbs(mine); setErr(undefined);
      mine.forEach((d) => api.listBackups(d.name).then((b) => { setBackups((x) => ({ ...x, [d.name]: b ?? [] })); setBackupErrors((x) => { const next = { ...x }; delete next[d.name]; return next; }); }).catch((e) => setBackupErrors((x) => ({ ...x, [d.name]: (e as Error).message })))); })
      .catch((e) => setErr((e as Error).message));
  }, [site.id]);
  useEffect(load, [load]);
  return (
    <section aria-labelledby="db-t">
      <SectionTitle id="db-t" title="Databases"><Button size="sm" variant="ghost" onClick={() => go("databases")}>Manage databases</Button></SectionTitle>
      <Card>
        {err ? <LoadError what="databases" error={err} onRetry={load} />
          : !dbs ? <div className="p-4"><Skeleton className="h-10" /></div>
          : dbs.length === 0 ? <p className="p-4 text-ink2">No database is linked to this website.</p>
          : <ul>{dbs.map((d) => {
              const b = backups[d.name];
              return (
                <li key={d.name} className="flex flex-wrap items-center gap-3 border-t border-line px-4 py-3 first:border-0">
                  <div className="min-w-0 flex-1"><p className="font-medium">{d.name} {d.connectionOk === false && <Pill tone="bad">Can't connect</Pill>}</p>
                    <p className="text-[12.5px] text-ink3">{d.sizeBytes !== undefined ? `${fmtBytes(d.sizeBytes)} · ` : ""}{backupErrors[d.name] ? `Backups couldn't be loaded: ${backupErrors[d.name]}` : b ? `${b.length} ${b.length === 1 ? "backup" : "backups"}${d.lastBackupAt ? `, newest ${fmtAgo(d.lastBackupAt)}` : ", none yet"}` : "Backups loading"}</p></div>
                  <Button size="sm" busy={busy === d.name} disabled={!!busy} onClick={async () => {
                    setBusy(d.name); try { await api.backupDatabase(d.name); toast("ok", `Backed up ${d.name}`); load(); } catch (e) { toast("error", (e as Error).message); } finally { setBusy(undefined); } }}>
                    <Database size={13} aria-hidden />Back up now</Button>
                </li>);
            })}</ul>}
      </Card>
    </section>
  );
}
