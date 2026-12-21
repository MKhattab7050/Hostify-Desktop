import { useEffect, useState } from "react";
import { useAi } from "./ai/store";
import { Studio } from "./ai/Studio";
import { RefreshCw } from "lucide-react";
import { useStore } from "./store";
import { Sidebar } from "./components/Sidebar";
import { Button, ErrorBoundary, Skeleton, Toasts, fmtAgo } from "./components/ui";
import { PublishWizard } from "./components/PublishWizard";
import { Onboarding } from "./components/Onboarding";
import { Overview } from "./pages/Overview";
import { Websites } from "./pages/Websites";
import { SiteWorkspace } from "./pages/SiteWorkspace";
import { Domains } from "./pages/Domains";
import { Databases } from "./pages/Databases";
import { Runtimes } from "./pages/Runtimes";
import { Activity } from "./pages/Activity";
import { Diagnostics } from "./pages/Diagnostics";
import { Settings } from "./pages/Settings";

function useTheme() {
  const theme = useStore((s) => s.settings?.theme ?? "system");
  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => document.documentElement.setAttribute("data-theme", theme === "system" ? (mq.matches ? "dark" : "light") : theme);
    apply(); mq.addEventListener("change", apply); return () => mq.removeEventListener("change", apply);
  }, [theme]);
}

const ONBOARDED = "hostify-onboarded";
function readOnboarded() { try { return localStorage.getItem(ONBOARDED) === "1"; } catch { return false; } }
function writeOnboarded() { try { localStorage.setItem(ONBOARDED, "1"); } catch { /* shown again next launch; harmless */ } }

function Loading() {
  return (
    <div className="mx-auto grid max-w-[1080px] gap-4" role="status" aria-label="Loading">
      <Skeleton className="h-8 w-72" /><Skeleton className="h-20" /><Skeleton className="h-56" /><Skeleton className="h-32" />
    </div>
  );
}

/** The engine is the source of truth. When it's unreachable everything on screen is old, and we say so once, here. */
function EngineBanner() {
  const engineError = useStore((s) => s.engineError); const at = useStore((s) => s.meta.sites?.at);
  const refreshEngine = useStore((s) => s.refreshEngine); const refresh = useStore((s) => s.refresh);
  const [busy, setBusy] = useState(false);
  if (!engineError) return null;
  return (
    <div role="alert" className="mx-auto mb-5 flex max-w-[1080px] flex-wrap items-start gap-x-4 gap-y-2 rounded-card border border-bad/40 bg-badsoft p-4">
      <div className="min-w-0 flex-1">
        <p className="font-semibold">Hostify can't reach its hosting engine</p>
        <p className="mt-0.5 text-[13.5px] text-ink2">Your websites may still be online; this window just can't see them. {at ? `What you see is from ${fmtAgo(at)}.` : "Nothing has loaded yet."}</p>
        <p className="selectable mt-1 text-[12.5px] text-ink3">{engineError}</p>
      </div>
      <Button size="sm" busy={busy} onClick={async () => { setBusy(true); await refreshEngine(); await refresh(); setBusy(false); }}><RefreshCw size={13} aria-hidden />Reconnect</Button>
    </div>
  );
}

export default function App() {
  const workspace = useAi(s => s.workspace);
  const page = useStore((s) => s.page); const siteId = useStore((s) => s.siteId); const wizardOpen = useStore((s) => s.wizardOpen); const boot = useStore((s) => s.boot);
  const loaded = useStore((s) => s.loaded); const hasSites = useStore((s) => s.sites.length > 0);
  const [onboarded, setOnboarded] = useState(readOnboarded);
  useTheme();
  useEffect(() => { void boot(); }, [boot]);

  // Onboarding replaces the app rather than covering it, so nothing behind it can take focus.
  if (loaded && !onboarded && !hasSites) return <ErrorBoundary where="Setup"><Onboarding onFinish={() => { writeOnboarded(); setOnboarded(true); }} /></ErrorBoundary>;

  const view = `${page}:${siteId ?? ""}`;
  return (
    <div className="flex h-full">
      <a href="#main" className="skip-link rounded-ctl bg-brand px-3 py-2 font-semibold text-brandink">Skip to content</a>
      <Sidebar />
      <main id="main" tabIndex={-1} className="min-w-0 flex-1 overflow-y-auto px-8 py-7 outline-none max-[1060px]:px-5 max-[1060px]:py-5">
        {workspace === "ai" ? <ErrorBoundary where="AI Studio"><Studio /></ErrorBoundary> : <><EngineBanner />
        {!loaded ? <Loading /> : (
          <ErrorBoundary resetKey={view} where={page === "site" ? "The website workspace" : undefined}>
            <div key={view} className="rise">
              {page === "overview" && <Overview />}
              {page === "websites" && <Websites />}
              {page === "site" && <SiteWorkspace />}
              {page === "domains" && <Domains />}
              {page === "databases" && <Databases />}
              {page === "runtimes" && <Runtimes />}
              {page === "activity" && <Activity />}
              {page === "diagnostics" && <Diagnostics />}
              {page === "settings" && <Settings />}
            </div>
          </ErrorBoundary>
        )}</>}
      </main>
      {wizardOpen && <ErrorBoundary where="Publishing"><PublishWizard /></ErrorBoundary>}
      <Toasts />
    </div>
  );
}
