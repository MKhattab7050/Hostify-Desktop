import { useCallback, useEffect, useState } from "react";
import { Activity, HeartPulse, RefreshCw, ShieldCheck } from "lucide-react";
import { api } from "../../lib/api";
import { useStore } from "../../store";
import type { DoctorReport, GuardianStatus, Site } from "../../lib/types";
import { useSiteEvidence, hopLabel } from "../Route";
import { Button, Card, Freshness, LoadError, Notice, SectionTitle, Skeleton, Switch, cx, fmtAgo, useNow } from "../ui";
import { AppStatusPanel } from "../AppDetails";

export function SiteMonitoring({ site }: { site: Site }) {
  return (
    <div className="grid gap-7">
      <Checks site={site} />
      {site.kind && site.kind !== "static" && <section aria-labelledby="proc-t"><SectionTitle id="proc-t" title="Process" /><Card className="p-4"><AppStatusPanel site={site} /></Card></section>}
      <Guardian site={site} />
      <Doctor site={site} />
    </div>
  );
}

function Checks({ site }: { site: Site }) {
  const { hops, health } = useSiteEvidence(site); const check = useStore((s) => s.checkHealth); const supported = useStore((s) => s.healthSupported);
  const now = useNow();
  return (
    <section aria-labelledby="chk-t">
      <SectionTitle id="chk-t" title="Reachability">
        {supported && <Button size="sm" busy={!!health?.checking} onClick={() => void check(site.id)}><RefreshCw size={13} aria-hidden />Check now</Button>}
      </SectionTitle>
      <Card>
        <ul>{hops.map((h) => (
          <li key={h.key} className="grid grid-cols-[130px_minmax(0,1fr)] gap-3 border-t border-line px-4 py-3 first:border-0" aria-label={hopLabel(h, now)}>
            <span className="text-ink2">{h.label}</span>
            <div className="min-w-0">
              <p className={cx("font-medium", h.state === "bad" ? "text-bad" : h.state === "ok" ? "text-ok" : h.state === "wait" ? "text-warn" : "text-ink2")}>{h.text}
                {h.at && <span className="ms-2 text-[12.5px] font-normal text-ink3">{fmtAgo(h.at, now)}</span>}</p>
              {h.detail && <p className="selectable text-[13px] text-ink2">{h.detail}</p>}
            </div>
          </li>))}</ul>
      </Card>
      <p className="mt-2 text-[12.5px] text-ink3">
        {supported ? "Public checks run from this PC. A result here can differ from what visitors elsewhere see, for example while DNS caches update. Hostify doesn't monitor from outside this computer yet."
          : "This engine version doesn't run fresh reachability checks. Process and tunnel state are live; public status comes from the last publish verification."}
        {health?.error && ` Last check failed: ${health.error}`}
      </p>
    </section>
  );
}

function Guardian({ site }: { site: Site }) {
  const tick = useStore((s) => s.siteTicks[site.id] ?? 0);
  const [g, setG] = useState<GuardianStatus>(); const [err, setErr] = useState<string>(); const [at, setAt] = useState<number>(); const [busy, setBusy] = useState<"toggle" | "check">();
  const load = useCallback(() => { api.guardianStatus(site.id).then((v) => { setG(v); setErr(undefined); setAt(Date.now()); }).catch((e) => setErr((e as Error).message)); }, [site.id]);
  // Guardian changes state in the background; reload on the site's engine activity and every 30 s while visible.
  useEffect(() => { load(); const t = setInterval(() => { if (!document.hidden) load(); }, 30000); return () => clearInterval(t); }, [load, tick]);
  async function act(kind: "toggle" | "check") {
    setBusy(kind); setErr(undefined);
    try { setG(kind === "toggle" ? await api.guardianEnable(site.id, !g?.enabled) : await api.guardianCheckNow(site.id)); setAt(Date.now()); }
    catch (e) { setErr((e as Error).message); } finally { setBusy(undefined); }
  }
  const cantEnable = !g?.enabled && !site.autoStart;
  return (
    <section aria-labelledby="g-t">
      <SectionTitle id="g-t" title="Guardian"><Freshness at={at} error={g ? err : undefined} onRetry={load} /></SectionTitle>
      <Card className="px-4">
        {!g ? (err ? <LoadError what="Guardian status" error={err} onRetry={load} /> : <div className="py-4"><Skeleton className="h-10" /></div>) : <>
          <Switch label="Restart this website if it stops answering" on={g.enabled} disabled={!!busy || cantEnable}
            disabledReason={cantEnable ? "Guardian only watches websites that start with Hostify, and this one is set not to." : undefined}
            desc="Checks health regularly. After three failed checks in a row it restarts the website, at most once every 15 minutes. It never changes files, DNS or databases." onChange={() => void act("toggle")} />
          <div className="flex flex-wrap items-center gap-3 border-t border-line py-3">
            <ShieldCheck size={16} className={g.enabled ? "text-ok" : "text-ink3"} aria-hidden />
            <p className="min-w-0 flex-1 text-[13.5px]">{g.lastResult ?? "No checks yet"}
              <span className="ms-2 text-[12.5px] text-ink3">{g.lastCheckedAt ? `checked ${fmtAgo(g.lastCheckedAt)}` : ""}{g.consecutiveFailures ? ` · ${g.consecutiveFailures} failed in a row` : ""}{g.recoveryAttempts ? ` · ${g.recoveryAttempts} restarts so far` : ""}</span></p>
            <Button size="sm" busy={busy === "check"} disabled={!!busy || !g.enabled || site.status !== "running"}
              title={!g.enabled ? "Turn Guardian on first" : site.status !== "running" ? "Start the website first" : undefined} onClick={() => void act("check")}><Activity size={13} aria-hidden />Check now</Button>
          </div>
        </>}
      </Card>
      {g && err && <p role="alert" className="mt-2 text-[13px] text-bad">{err}</p>}
    </section>
  );
}

function Doctor({ site }: { site: Site }) {
  const [r, setR] = useState<DoctorReport>(); const [busy, setBusy] = useState(false); const [err, setErr] = useState<string>(); const [at, setAt] = useState<number>();
  async function run() { setBusy(true); setErr(undefined); try { setR(await api.doctorAnalyze(site.id)); setAt(Date.now()); } catch (e) { setErr((e as Error).message); } finally { setBusy(false); } }
  const order = { high: 0, medium: 1, low: 2 } as const;
  return (
    <section aria-labelledby="d-t">
      <SectionTitle id="d-t" title="Log doctor"><Freshness at={at} label="Ran" /></SectionTitle>
      <Card className="grid gap-3 p-4">
        <p className="text-[13.5px] text-ink2">Reads this website's recent logs on this PC and matches them against known error patterns. Nothing is uploaded and nothing is changed. It only recognises problems it has a rule for, so a clean result isn't proof the website is fine.</p>
        <div><Button busy={busy} onClick={run}><HeartPulse size={14} aria-hidden />{r ? "Analyse again" : "Analyse logs"}</Button></div>
        {err && <Notice tone="bad" title="The analysis didn't run">{err}</Notice>}
        {r && (r.issues.length === 0
          ? <p className="text-[13.5px]">No known problem patterns in the last {r.linesReviewed} log lines.</p>
          : <ul className="grid gap-2">{[...r.issues].sort((a, b) => order[a.severity] - order[b.severity]).map((i) => (
              <li key={i.id} className={cx("rounded-ctl border-s-[3px] bg-panel2 p-3", i.severity === "high" ? "border-bad" : "border-warn")}>
                <p className="font-semibold">{i.headline}</p>
                <p className="mt-0.5 text-[13px] text-ink2">{i.explanation}</p>
                <p className="mt-1.5 text-[13px]"><strong>Try:</strong> {i.action}</p>
              </li>))}</ul>)}
      </Card>
    </section>
  );
}
