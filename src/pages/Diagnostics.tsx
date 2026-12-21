import { useCallback, useEffect, useState } from "react";
import { Clipboard, RefreshCw, ShieldAlert } from "lucide-react";
import { api } from "../lib/api";
import { useStore } from "../store";
import { redact } from "../lib/redact";
import type { SecurityPosture } from "../lib/types";
import { Button, Card, Freshness, LoadError, Notice, PageHeader, SectionTitle, Skeleton, cx } from "../components/ui";

const ORDER = { block: 0, warn: 1, unverified: 2 } as const;
const STATUS_TEXT = { block: "Blocks safe hosting", warn: "Warning", unverified: "Couldn't be checked" } as const;

export function Diagnostics() {
  const sites = useStore((s) => s.sites); const openSite = useStore((s) => s.openSite);
  const [r, setR] = useState<SecurityPosture>(); const [err, setErr] = useState<string>(); const [busy, setBusy] = useState(false);
  const load = useCallback(async () => { setBusy(true); try { setR(await api.securityPosture()); setErr(undefined); } catch (e) { setErr((e as Error).message); } finally { setBusy(false); } }, []);
  useEffect(() => { void load(); }, [load]);
  const name = (id?: string | null) => sites.find((s) => s.id === id)?.name;
  const findings = r ? [...r.findings].sort((a, b) => ORDER[a.status] - ORDER[b.status]) : [];

  return (
    <div className="mx-auto grid max-w-[920px] gap-7">
      <PageHeader title="Diagnostics" sub="Prioritised findings about this PC and your websites, and a copy of the state to share when asking for help." />

      <section aria-labelledby="sec-t">
        <SectionTitle id="sec-t" title="Security review"><Freshness at={r?.checkedAt} error={r ? err : undefined} label="Checked" />
          <Button size="sm" busy={busy} onClick={() => void load()}><RefreshCw size={13} aria-hidden />Check again</Button></SectionTitle>
        <p className="mb-3 text-[13.5px] text-ink2">Looks at local evidence only: settings, files and what the engine knows. It doesn't scan from the internet, test your application's code, or read secret values. An empty list means none of its checks failed, not that the websites are secure.</p>
        {!r ? (err ? <Card><LoadError what="the security review" error={err} onRetry={() => void load()} /></Card> : <Skeleton className="h-28" />) : <>
          <div className="mb-3 flex flex-wrap gap-x-6 gap-y-1 text-[13.5px]">
            <span><strong className={cx("font-display text-[20px]", r.blockingFindings ? "text-bad" : "")}>{r.blockingFindings}</strong> blocking</span>
            <span><strong className={cx("font-display text-[20px]", r.warningFindings ? "text-warn" : "")}>{r.warningFindings}</strong> warnings</span>
            <span><strong className="font-display text-[20px]">{r.unverifiedChecks}</strong> couldn't be checked</span>
            <span className="text-ink3">across {r.inspectedSites} {r.inspectedSites === 1 ? "website" : "websites"}</span>
          </div>
          {findings.length === 0 ? <Notice tone="info">No findings from the checks that ran.</Notice> : (
            <Card><ul>{findings.map((f, i) => (
              <li key={`${f.id}-${f.siteId ?? "pc"}-${i}`} className="grid grid-cols-[3px_minmax(0,1fr)] gap-x-4 border-t border-line pe-4 first:border-0">
                <span className={f.status === "block" ? "bg-bad" : f.status === "warn" ? "bg-warn" : "bg-linestrong"} aria-hidden />
                <div className="py-3">
                  <p className="font-semibold">{f.title}</p>
                  <p className="text-[12.5px] text-ink3">{STATUS_TEXT[f.status]} · {f.siteId ? name(f.siteId) ?? "A removed website" : "This PC"}</p>
                  <p className="mt-1 text-[13.5px] text-ink2">{f.detail}</p>
                  <p className="mt-1.5 text-[13.5px]"><strong>Next:</strong> {f.recommendedAction}</p>
                  {f.siteId && name(f.siteId) && <Button size="sm" variant="ghost" className="mt-1 -ms-3" onClick={() => openSite(f.siteId!, "settings")}>Open {name(f.siteId)}</Button>}
                </div>
              </li>))}</ul></Card>)}
        </>}
      </section>

      <section aria-labelledby="doc-t">
        <SectionTitle id="doc-t" title="Website logs" />
        <Card className="flex flex-wrap items-center gap-3 p-4">
          <ShieldAlert size={16} className="text-ink2" aria-hidden />
          <p className="min-w-0 flex-1 text-[13.5px] text-ink2">The log doctor runs per website, under Monitoring. It matches known error patterns in local logs.</p>
          {sites.length > 0 && <select aria-label="Open a website's monitoring" defaultValue="" onChange={(e) => e.target.value && openSite(e.target.value, "monitoring")} className="h-8 rounded-ctl border border-line bg-panel px-2">
            <option value="" disabled>Choose a website</option>{sites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}</select>}
        </Card>
      </section>

      <CopyDiagnostics />
    </div>
  );
}

function CopyDiagnostics() {
  const engine = useStore((s) => s.engine); const tunnels = useStore((s) => s.tunnels); const stats = useStore((s) => s.stats);
  const sites = useStore((s) => s.sites); const activity = useStore((s) => s.activity); const toast = useStore((s) => s.toast); const meta = useStore((s) => s.meta);
  const [preview, setPreview] = useState<string>();
  const build = () => redact(JSON.stringify({
    engine, tunnels, stats, refreshErrors: Object.fromEntries(Object.entries(meta).filter(([, m]) => m?.error).map(([k, m]) => [k, m!.error])),
    sites: sites.map((s) => ({ id: s.id, kind: s.kind, status: s.status, detail: s.statusDetail, port: s.localPort, publishState: s.publishState, hostname: s.publishHostname })),
    recentActivity: activity.slice(0, 40).map((a) => `${a.ts} ${a.level} ${a.message}`),
  }, null, 2));
  return (
    <section aria-labelledby="copy-t">
      <SectionTitle id="copy-t" title="Share diagnostics" />
      <Card className="grid gap-3 p-4">
        <p className="text-[13.5px] text-ink2">Engine status, website states and recent activity. Hostify masks values that look like passwords, tokens and connection strings, but pattern matching can miss things. Read it before you share it.</p>
        <div className="flex flex-wrap gap-2">
          <Button onClick={() => setPreview(build())}>Preview</Button>
          <Button variant="primary" onClick={async () => { try { await navigator.clipboard.writeText(build()); toast("ok", "Diagnostics copied. Review before sharing."); } catch { toast("error", "Windows blocked clipboard access. Use Preview and copy from there."); } }}>
            <Clipboard size={14} aria-hidden />Copy diagnostics</Button>
        </div>
        {preview && <pre className="selectable max-h-72 overflow-auto rounded-ctl bg-sunk p-3 font-mono text-[12px] leading-5 text-ink2">{preview}</pre>}
      </Card>
    </section>
  );
}
