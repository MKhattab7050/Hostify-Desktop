import { useEffect, useState } from "react";
import { ArrowLeft } from "lucide-react";
import { api } from "../lib/api";
import type { AppTemplate } from "../lib/types";
import { useStore } from "../store";
import { Button, Field, LoadError, Skeleton, cx } from "./ui";

const KIND = { static: "Static", node: "Node.js", php: "PHP" } as const;

/** Built-in starters. They ship with Hostify, so nothing is downloaded; application templates still need your trust and a build. */
export function TemplatePicker({ onBack }: { onBack: () => void }) {
  const refresh = useStore((s) => s.refresh); const openSite = useStore((s) => s.openSite); const closeWizard = useStore((s) => s.closeWizard);
  const [templates, setTemplates] = useState<AppTemplate[]>(); const [err, setErr] = useState<string>();
  const [pick, setPick] = useState<AppTemplate>(); const [name, setName] = useState(""); const [busy, setBusy] = useState(false); const [createErr, setCreateErr] = useState<string>();
  const load = () => { setErr(undefined); api.listAppTemplates().then((t) => setTemplates(t ?? [])).catch((e) => setErr((e as Error).message)); };
  useEffect(load, []);

  async function create() {
    if (!pick) return; setBusy(true); setCreateErr(undefined);
    try {
      const site = await api.createSiteFromTemplate(pick.id, name.trim() || pick.name);
      await refresh(); closeWizard(); openSite(site.id, pick.requiresTrust ? "deployments" : "overview");
    } catch (e) { setCreateErr((e as Error).message); } finally { setBusy(false); }
  }

  return (
    <div className="grid gap-4">
      <button type="button" onClick={onBack} className="press flex w-fit items-center gap-1 rounded text-[13px] text-ink3 hover:text-ink"><ArrowLeft size={13} className="rtl:rotate-180" aria-hidden />Other sources</button>
      <p className="text-ink2">Starters ship with Hostify, so nothing is downloaded. Application starters run code, so you review and trust them before the first build.</p>
      {err ? <LoadError what="templates" error={err} onRetry={load} /> : !templates ? <div className="grid grid-cols-2 gap-3"><Skeleton className="h-24" /><Skeleton className="h-24" /></div> : templates.length === 0 ? <p className="text-ink2">No starters are bundled with this version.</p> : (
        <div role="radiogroup" aria-label="Starter" className="grid grid-cols-2 gap-3 max-[640px]:grid-cols-1">
          {templates.map((t) => (
            <button key={t.id} type="button" role="radio" aria-checked={pick?.id === t.id} onClick={() => { setPick(t); setName(t.name); }}
              className={cx("press rounded-card border p-3.5 text-start", pick?.id === t.id ? "border-brand bg-brandsoft" : "border-line bg-panel hover:border-linestrong")}>
              <span className="flex items-baseline justify-between gap-2"><span className="font-semibold">{t.name}</span><span className="text-[12px] text-ink3">{KIND[t.kind]}</span></span>
              <span className="mt-1 block text-[13px] text-ink2">{t.description}</span>
              {t.requiresTrust && <span className="mt-1.5 block text-[12px] text-ink3">Needs a runtime, your trust and a build before it starts.</span>}
            </button>))}
        </div>)}
      {pick && <div className="grid gap-3 border-t border-line pt-4">
        <Field label="Website name" value={name} maxLength={200} onChange={(e) => setName(e.target.value)} error={!name.trim() ? "Give the website a name." : undefined} />
        {createErr && <p role="alert" className="selectable text-bad">{createErr}</p>}
        <div className="flex justify-end"><Button variant="primary" busy={busy} disabled={!name.trim()} onClick={create}>Create {name.trim() || pick.name}</Button></div>
      </div>}
    </div>
  );
}
