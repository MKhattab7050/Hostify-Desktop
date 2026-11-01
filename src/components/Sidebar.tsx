import { Activity, Boxes, Database, Globe2, LayoutGrid, Plus, Server, Settings, Stethoscope } from "lucide-react";
import { useStore, type Page } from "../store";
import { cx } from "./ui";
import { useAi, type Page as AiPage } from "../ai/store";
import { Bot, BookOpen, Cable, ChartNoAxesCombined, HardDrive, LockKeyhole, MessageSquare } from "lucide-react";
import { isTauri } from "../lib/api";

type NavItem = { id: Page; label: string; icon: typeof Activity };
const GROUPS: { label?: string; items: NavItem[] }[] = [
  { items: [{ id: "overview", label: "Overview", icon: LayoutGrid }, { id: "websites", label: "Websites", icon: Server }] },
  { label: "Resources", items: [{ id: "databases", label: "Databases", icon: Database }, { id: "domains", label: "Domains", icon: Globe2 }, { id: "runtimes", label: "Runtimes", icon: Boxes }] },
  { label: "This PC", items: [{ id: "activity", label: "Activity", icon: Activity }, { id: "diagnostics", label: "Diagnostics", icon: Stethoscope }, { id: "settings", label: "Settings", icon: Settings }] },
];

/** The mark: a point on this PC with a route leaving it. */
export function Logo({ size = 28 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 28 28" aria-hidden className="shrink-0">
      <rect width="28" height="28" rx="7" fill="var(--brand)" />
      <circle cx="8" cy="19" r="3" fill="var(--brand-ink)" />
      <path d="M11 19h4.5a3.5 3.5 0 0 0 3.5-3.5V12" fill="none" stroke="var(--brand-ink)" strokeWidth="2.2" strokeLinecap="round" />
      <path d="M15.5 9.5 19 6l3.5 3.5" fill="none" stroke="var(--brand-ink)" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

export function Sidebar() {
  const workspace = useAi(s => s.workspace); const setWorkspace = useAi(s => s.setWorkspace); const aiPage = useAi(s => s.page); const aiGo = useAi(s => s.go);
  const page = useStore((s) => s.page); const go = useStore((s) => s.go); const openWizard = useStore((s) => s.openWizard);
  const engine = useStore((s) => s.engine); const engineError = useStore((s) => s.engineError);
  const count = useStore((s) => s.sites.length);
  // Same evidence as the Overview's attention list: a crash, a stuck publish, or a failing probe.
  const attention = useStore((s) => s.sites.filter((x) => { const h = s.health[x.id]?.data;
    return x.status === "error" || x.publishState === "recovery_required" || h?.local.ok === false || h?.public.ok === false; }).length);
  const running = !!engine?.running && !engineError;
  return (
    <aside className="flex w-[208px] shrink-0 flex-col bg-rail text-railink max-[1060px]:w-[60px]" aria-label="Hostify">
      <div className="flex items-center gap-2.5 px-4 pb-5 pt-5 max-[1060px]:justify-center max-[1060px]:px-0">
        <Logo />
        <span className="font-display text-[19px] font-bold tracking-tight text-white max-[1060px]:hidden">Hostify</span>
      </div>

      <div className="workspace-switch px-2.5 pb-4"><div role="radiogroup" aria-label="Workspace" onKeyDown={e=>{if(["ArrowRight","ArrowDown","ArrowLeft","ArrowUp","Home","End"].includes(e.key)){e.preventDefault();const next=e.key==="Home"?"hosting":e.key==="End"?"ai":workspace==="ai"?"hosting":"ai";setWorkspace(next);e.currentTarget.querySelector<HTMLButtonElement>(`[data-workspace="${next}"]`)?.focus();}}}>{([["hosting","Hosting",Server],["ai","AI Studio",Bot]] as const).map(([id,label,Icon])=><button key={id} type="button" role="radio" data-workspace={id} aria-label={label} aria-checked={workspace===id} tabIndex={workspace===id?0:-1} title={label} onClick={()=>setWorkspace(id)}><Icon size={16} aria-hidden/><span>{label}</span><span className="workspace-tooltip" aria-hidden="true">{label}</span></button>)}</div></div>
      {workspace === "ai" ? <nav className="grid gap-0.5 px-2.5" aria-label="Main">{([['overview','Overview',LayoutGrid],['chat','Chat',MessageSquare],['models','Models',HardDrive],['assistants','Assistants',Bot],['knowledge','Knowledge',BookOpen],['api','API & integrations',Cable],['remote','Remote access',LockKeyhole],['activity','Activity & usage',ChartNoAxesCombined],['settings','Settings',Settings]] as const).map(([id,label,Icon]) => <button key={id} title={label} aria-current={aiPage===id?'page':undefined} onClick={()=>aiGo(id as AiPage)} className={cx('press relative flex h-9 items-center gap-2.5 rounded-ctl px-2.5 text-start max-[1060px]:justify-center max-[1060px]:px-0',aiPage===id?'ai-nav-active font-semibold':'hover:bg-railhover hover:text-white')}><Icon size={17} aria-hidden/><span className="max-[1060px]:sr-only">{label}</span></button>)}</nav> : <>
      <nav className="grid gap-4 px-2.5" aria-label="Main">
        {GROUPS.map((g, gi) => (
          <div key={gi} className="grid gap-0.5">
            {g.label && <p className="px-2.5 pb-1 text-[11.5px] font-medium text-railink/70 max-[1060px]:sr-only">{g.label}</p>}
            {g.items.map(({ id, label, icon: Icon }) => {
              const on = page === id || (id === "websites" && page === "site");
              return (
                <button key={id} type="button" onClick={() => go(id)} aria-current={on ? "page" : undefined} title={label}
                  className={cx("press relative flex h-9 items-center gap-2.5 rounded-ctl px-2.5 text-start max-[1060px]:justify-center max-[1060px]:px-0",
                    on ? "bg-railhover font-semibold text-white" : "hover:bg-railhover hover:text-white")}>
                  {on && <span className="absolute -start-2.5 top-2 h-5 w-[3px] rounded-e bg-brand" aria-hidden />}
                  <Icon size={17} aria-hidden /><span className="max-[1060px]:sr-only">{label}</span>
                  {id === "websites" && count > 0 && !attention && <span className="tnum ms-auto text-[12px] text-railink/80 max-[1060px]:hidden">{count}</span>}
                  {id === "websites" && attention > 0 && (
                    <span className="tnum ms-auto rounded-full bg-bad px-1.5 text-[11.5px] font-semibold leading-[18px] text-white max-[1060px]:absolute max-[1060px]:end-1 max-[1060px]:top-0.5"
                      role="img" aria-label={`${attention} ${attention === 1 ? "website needs" : "websites need"} attention`}>{attention}</span>)}
                </button>
              );
            })}
          </div>
        ))}
      </nav>

      <div className="mt-4 px-2.5">
        <button type="button" onClick={() => openWizard()} title="New website"
          className="press flex h-9 w-full items-center justify-center gap-2 rounded-ctl bg-brand font-semibold text-brandink hover:brightness-110">
          <Plus size={16} aria-hidden /><span className="max-[1060px]:sr-only">New website</span>
        </button>
      </div>

      </>}
      <div className="mt-auto grid gap-1 px-4 py-4 text-[12px] max-[1060px]:px-0 max-[1060px]:text-center">
        <span className="flex items-center gap-2 max-[1060px]:justify-center" title={engineError}>
          <span className={cx("h-2 w-2 shrink-0 rounded-full", running ? "bg-ok" : "bg-bad")} aria-hidden />
          <span className="max-[1060px]:sr-only">{running ? "Hosting engine running" : "Hosting engine offline"}</span>
        </span>
        {engine?.version && <span className="ps-4 text-railink/70 max-[1060px]:hidden">Engine {engine.version}</span>}
        {!isTauri && <span className="ps-4 text-[#f2c26b] max-[1060px]:hidden">Preview with sample data</span>}
      </div>
    </aside>
  );
}
