import { create } from "zustand";
import { api, listen } from "./lib/api";
import type {
  ComponentName, ActivityEntry, AppSettings, CloudflareAccount, Deployment, Domain, EngineStatus, Site, SiteHealth, SystemStats, TunnelHealth,
} from "./lib/types";

export type Page = "overview" | "websites" | "site" | "databases" | "domains" | "runtimes" | "activity" | "diagnostics" | "settings";
export type SiteTab = "overview" | "deployments" | "logs" | "domains" | "environment" | "backups" | "monitoring" | "settings";
/** Older call sites still say "dashboard" or "deployments". */
type PageAlias = Page | "dashboard" | "deployments";
export interface Toast { id: number; kind: "ok" | "error" | "info"; text: string }

/** When a resource was last loaded successfully, and why the latest attempt failed (if it did). */
export interface Meta { at?: number; error?: string }
export type Resource = "engine" | "settings" | "sites" | "domains" | "cf" | "tunnels" | "activity" | "stats";

export interface HealthEntry { data?: SiteHealth; at?: number; error?: string; checking?: boolean }

interface State {
  page: Page;
  siteId?: string;
  siteTab: SiteTab;
  wizardOpen: boolean;
  wizardSiteId?: string;
  wizardStart?: "template";
  engine?: EngineStatus;
  engineError?: string;
  sites: Site[];
  domains: Domain[];
  cf: CloudflareAccount;
  stats?: SystemStats;
  tunnels: TunnelHealth[];
  activity: ActivityEntry[];
  deployments: Record<string, Deployment>;
  settings?: AppSettings;
  meta: Partial<Record<Resource, Meta>>;
  health: Record<string, HealthEntry>;
  /** False once the engine says it has no `site_health` method; the UI then shows public reachability as unverified. */
  healthSupported: boolean;
  /** Bumped when the engine reports activity for a website, so per-site panels (Guardian, backups) reload. */
  siteTicks: Record<string, number>;
  toasts: Toast[];
  loaded: boolean;

  go: (p: PageAlias, siteId?: string, tab?: SiteTab) => void;
  openSite: (siteId: string, tab?: SiteTab) => void;
  setSiteTab: (tab: SiteTab) => void;
  openWizard: (siteId?: string, start?: "template") => void;
  closeWizard: () => void;
  toast: (kind: Toast["kind"], text: string) => void;
  dismissToast: (id: number) => void;
  refresh: () => Promise<void>;
  refreshStats: () => Promise<void>;
  refreshSettings: () => Promise<void>;
  setDeployment: (d: Deployment) => void;
  installComponents: (names?: ComponentName[]) => Promise<void>;
  refreshEngine: () => Promise<void>;
  saveSettings: (s: AppSettings) => Promise<boolean>;
  checkHealth: (siteId: string) => Promise<void>;
  checkAllHealth: () => Promise<void>;
  boot: () => Promise<void>;
}

let toastId = 1;
let booted = false;
const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));
const UNSUPPORTED = /unknown (method|command)|not found|not allowed|unsupported/i;

export const tunnelFor = (tunnels: TunnelHealth[], siteId: string) => tunnels.find((t) => t.name === `hostify-${siteId}`);

export const useStore = create<State>((set, get) => {
  const ok = (r: Resource) => set((s) => ({ meta: { ...s.meta, [r]: { at: Date.now() } } }));
  const fail = (r: Resource, e: unknown) => set((s) => ({ meta: { ...s.meta, [r]: { at: s.meta[r]?.at, error: msg(e) } } }));

  return {
    page: "overview", siteTab: "overview",
    wizardOpen: false,
    sites: [], domains: [], cf: { connected: false }, tunnels: [], activity: [], deployments: {}, toasts: [], loaded: false,
    meta: {}, health: {}, healthSupported: true, siteTicks: {},

    go: (p, siteId, tab) => {
      if ((p === "websites" || p === "site") && siteId) { set({ page: "site", siteId, siteTab: tab ?? "overview" }); return; }
      const page: Page = p === "dashboard" ? "overview" : p === "deployments" ? "websites" : p === "site" ? "websites" : p;
      set({ page });
    },
    openSite: (siteId, tab) => set({ page: "site", siteId, siteTab: tab ?? "overview" }),
    setSiteTab: (siteTab) => set({ siteTab }),
    openWizard: (wizardSiteId, wizardStart) => set({ wizardOpen: true, wizardSiteId, wizardStart }),
    closeWizard: () => { set({ wizardOpen: false, wizardSiteId: undefined, wizardStart: undefined }); void get().refresh(); },
    toast: (kind, text) => {
      const id = toastId++;
      set((s) => ({ toasts: [...s.toasts, { id, kind, text }] }));
      setTimeout(() => get().dismissToast(id), kind === "error" ? 9000 : 4500);
    },
    dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),
    setDeployment: (d) => set((s) => ({
      deployments: { ...s.deployments, [d.id]: d },
      sites: s.sites.map((x) => (x.id === d.siteId ? { ...x, publishState: d.state, publishDeploymentId: d.id, publishHostname: d.hostname ?? x.publishHostname } : x)),
    })),
    installComponents: async (names) => { set({ engine: await api.ensureComponents(names), engineError: undefined }); ok("engine"); },
    refreshEngine: async () => {
      try { set({ engine: await api.engineStatus(), engineError: undefined }); ok("engine"); }
      catch (e) { set({ engineError: msg(e) }); fail("engine", e); }
    },
    refreshSettings: async () => {
      try { set({ settings: await api.getSettings() }); ok("settings"); } catch (e) { fail("settings", e); }
    },

    // Each resource keeps its last good value when a refresh fails, and records the failure so screens can say the data is stale.
    refresh: async () => {
      const jobs: [Resource, Promise<unknown>][] = [
        ["sites", api.listSites()], ["domains", api.listDomains()], ["cf", api.cfStatus()], ["tunnels", api.tunnelHealth()], ["activity", api.listActivity(60)],
      ];
      const { settings, meta } = get();
      // Settings fail to load while the engine is down; pick them up again once it recovers.
      if (!settings || meta.settings?.error) jobs.push(["settings", api.getSettings()]);
      const results = await Promise.allSettled(jobs.map(([, p]) => p));
      const patch: Partial<State> = {};
      results.forEach((r, i) => {
        const key = jobs[i][0];
        if (r.status === "rejected") { fail(key, r.reason); return; }
        ok(key);
        const v = r.value as never;
        if (key === "sites") patch.sites = v; else if (key === "domains") patch.domains = v; else if (key === "cf") patch.cf = v;
        else if (key === "tunnels") patch.tunnels = v; else if (key === "activity") patch.activity = v; else if (key === "settings") patch.settings = v;
      });
      set(patch);
    },
    refreshStats: async () => {
      try { set({ stats: await api.systemStats() }); ok("stats"); } catch (e) { fail("stats", e); }
    },
    saveSettings: async (settings) => {
      try { set({ settings: await api.saveSettings(settings) }); ok("settings"); return true; }
      catch (e) { get().toast("error", `Settings weren't saved: ${msg(e)}`); return false; }
    },

    checkHealth: async (siteId) => {
      if (!get().healthSupported) return;
      set((s) => ({ health: { ...s.health, [siteId]: { ...s.health[siteId], checking: true } } }));
      try {
        const data = await api.siteHealth(siteId);
        set((s) => ({ health: { ...s.health, [siteId]: { data, at: Date.now() } } }));
      } catch (e) {
        if (UNSUPPORTED.test(msg(e))) { set((s) => ({ healthSupported: false, health: { ...s.health, [siteId]: {} } })); return; }
        set((s) => ({ health: { ...s.health, [siteId]: { ...s.health[siteId], checking: false, error: msg(e) } } }));
      }
    },
    checkAllHealth: async () => { await Promise.all(get().sites.map((s) => get().checkHealth(s.id))); },

    boot: async () => {
      if (booted) return; // React re-runs mount effects in development; timers and listeners must exist once.
      booted = true;
      await Promise.all([get().refreshEngine(), get().refreshSettings()]);
      await Promise.all([get().refresh(), get().refreshStats()]);
      set({ loaded: true });
      void get().checkAllHealth();

      await listen<Site>("site-status", (site) => {
        set((s) => ({ sites: s.sites.some((x) => x.id === site.id) ? s.sites.map((x) => (x.id === site.id ? site : x)) : [site, ...s.sites] }));
        void get().checkHealth(site.id);
      });
      await listen<Deployment>("deployment-update", (d) => {
        const before = get().deployments[d.id]?.state;
        get().setDeployment(d);
        if (before !== d.state && (d.state === "published" || d.state === "recovery_required" || d.state === "failed")) { void get().refresh(); void get().checkHealth(d.siteId); }
      });
      await listen<ActivityEntry>("activity", (a) => set((s) => ({
        activity: [a, ...s.activity].slice(0, 200),
        siteTicks: a.siteId ? { ...s.siteTicks, [a.siteId]: (s.siteTicks[a.siteId] ?? 0) + 1 } : s.siteTicks,
      })));

      // A hidden window polls nothing. Health probes reach the internet, so they run least often.
      const visible = () => !document.hidden;
      setInterval(() => { if (visible() && get().page === "overview") void get().refreshStats(); }, 3000);
      setInterval(() => { if (visible()) void get().refreshEngine(); }, 5000);
      setInterval(() => { if (visible()) void get().refresh(); }, 10000);
      setInterval(() => { if (visible()) void get().checkAllHealth(); }, 60000);
      const wake = () => { if (visible()) { void get().refreshEngine(); void get().refresh(); } };
      window.addEventListener("focus", wake);
      document.addEventListener("visibilitychange", wake);
    },
  };
});
