import { useState, type ReactNode } from "react";
import { useStore } from "../store";
import { Button, Card, Field, Freshness, LoadError, PageHeader, Pill, Segmented, Switch, fmtBytes, fmtVersion } from "../components/ui";
import { CloudflareCard } from "./Domains";
import type { AppSettings, ComponentName, ComponentStatus } from "../lib/types";

const SECTIONS = [["appearance", "Appearance"], ["startup", "Startup"], ["engine", "Hosting engine"], ["components", "Components"], ["cloudflare", "Cloudflare"], ["storage", "Storage"], ["security", "How Hostify protects you"], ["about", "About"]] as const;

function Section({ id, title, children }: { id: string; title: string; children: ReactNode }) {
  return <section id={id} aria-labelledby={`${id}-t`} className="scroll-mt-4"><h2 id={`${id}-t`} className="mb-2.5 text-[17px] font-semibold">{title}</h2>{children}</section>;
}
function Row({ k, children }: { k: string; children: ReactNode }) {
  return <><dt className="text-ink2">{k}</dt><dd className="selectable min-w-0 break-words">{children}</dd></>;
}

function ComponentRow({ name, label, status }: { name: ComponentName; label: string; status?: ComponentStatus }) {
  const install = useStore((s) => s.installComponents); const toast = useStore((s) => s.toast);
  const [busy, setBusy] = useState(false);
  const ready = !!status?.ready;
  return (
    <div className="flex items-center justify-between gap-4 py-3">
      <div className="min-w-0"><div className="flex items-center gap-2 font-medium">{label}<Pill tone={ready ? "ok" : "bad"}>{ready ? "Ready" : status?.installed ? "Can't run" : "Not installed"}</Pill></div>
        <div className="selectable break-all text-[13px] text-ink2">{ready ? `Version ${fmtVersion(status?.version)}` : status?.error ?? "Downloaded from the official release and checked against a pinned checksum."}</div></div>
      {!ready && <Button size="sm" busy={busy} onClick={async () => { setBusy(true); try { await install([name]); toast("ok", `${label} installed`); } catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); } }}>Install {label}</Button>}
    </div>
  );
}

type SaveState = { state: "idle" | "saving" | "saved" | "failed"; retry?: () => void };

export function Settings() {
  const settings = useStore((s) => s.settings); const engine = useStore((s) => s.engine); const saveSettings = useStore((s) => s.saveSettings);
  const stats = useStore((s) => s.stats); const meta = useStore((s) => s.meta.settings); const refreshSettings = useStore((s) => s.refreshSettings);
  const [port, setPort] = useState<string>(); const [save, setSave] = useState<SaveState>({ state: "idle" });

  if (!settings) return (
    <div className="mx-auto grid max-w-[760px] gap-5"><PageHeader title="Settings" />
      <Card>{meta?.error ? <LoadError what="settings" error={`${meta.error} Settings live in the hosting engine, so they come back when it reconnects.`} onRetry={() => void refreshSettings()} />
        : <p className="p-4 text-ink2" role="status">Loading settings…</p>}</Card></div>
  );

  const set = async (p: Partial<AppSettings>) => {
    const run = async () => { setSave({ state: "saving" }); const ok = await saveSettings({ ...settings, ...p }); setSave(ok ? { state: "saved" } : { state: "failed", retry: run }); };
    await run();
  };
  const portText = port ?? String(settings.basePortStart); const portNum = Number(portText);
  const portOk = Number.isInteger(portNum) && portNum >= 1024 && portNum <= 65000;

  return (
    <div className="mx-auto grid max-w-[920px] grid-cols-[170px_minmax(0,1fr)] gap-8 max-[1060px]:grid-cols-1">
      <nav aria-label="Settings sections" className="sticky top-0 grid content-start gap-0.5 self-start max-[1060px]:hidden">
        <h1 className="mb-3 text-[28px] font-bold">Settings</h1>
        {SECTIONS.map(([id, label]) => <a key={id} href={`#${id}`} className="press rounded-ctl px-2.5 py-1.5 text-ink2 hover:bg-panel2 hover:text-ink">{label}</a>)}
      </nav>
      <div className="grid gap-7">
        <div className="hidden max-[1060px]:block"><PageHeader title="Settings" /></div>
        <p role="status" aria-live="polite" className="-mb-4 min-h-5 text-[13px]">
          {save.state === "saving" && <span className="text-ink2">Saving…</span>}
          {save.state === "saved" && <span className="text-ok">Saved</span>}
          {save.state === "failed" && <span className="text-bad">Not saved. Your previous settings are still in effect. <button type="button" className="font-medium underline" onClick={() => save.retry?.()}>Try again</button></span>}
          {save.state === "idle" && meta?.error && <Freshness at={meta.at} error={meta.error} onRetry={() => void refreshSettings()} />}
        </p>
        <Section id="appearance" title="Appearance">
          <Card className="flex flex-wrap items-center justify-between gap-3 p-4">
            <span id="theme-label" className="font-medium">Theme</span>
            <Segmented label="Theme" value={settings.theme} disabled={save.state === "saving"} onChange={(theme) => void set({ theme })}
              options={[{ value: "system", label: "Match Windows" }, { value: "light", label: "Light" }, { value: "dark", label: "Dark" }]} />
          </Card>
        </Section>
        <Section id="startup" title="Startup">
          <Card className="divide-y divide-line px-4">
            <Switch label="Start hosting when I sign in to Windows" desc="Websites come back after a restart once you sign in. They're offline while the PC is signed out, asleep or installing updates." on={settings.launchOnLogin} disabled={save.state === "saving"} onChange={(v) => void set({ launchOnLogin: v })} />
            <Switch label="Keep hosting when the window is closed" desc="Closing Hostify hides it to the tray. Your websites stay online." on={settings.closeToTray} disabled={save.state === "saving"} onChange={(v) => void set({ closeToTray: v })} />
          </Card>
        </Section>
        <Section id="engine" title="Hosting engine">
          <Card className="p-4">
            <dl className="grid grid-cols-[150px_minmax(0,1fr)] gap-y-1.5">
              <Row k="Status">{engine?.running ? `Running in ${engine.mode === "service" ? "service" : "user"} mode` : "Not running"}</Row>
              <Row k="Version">{engine?.version ?? "Unknown"}</Row>
            </dl>
            <div className="mt-4 max-w-[280px]">
              <Field label="First port for new websites" inputMode="numeric" value={portText} onChange={(e) => setPort(e.target.value)}
                error={!portOk ? "Enter a whole number from 1024 to 65000." : undefined} hint="Used only on this PC. Existing websites keep their port. Saved when you leave the field."
                onBlur={() => { if (portOk && portNum !== settings.basePortStart) void set({ basePortStart: portNum }); }} />
            </div>
          </Card>
        </Section>
        <Section id="components" title="Components">
          <Card className="divide-y divide-line px-4">
            <ComponentRow name="caddy" label="Caddy" status={engine?.caddy} />
            <ComponentRow name="cloudflared" label="cloudflared" status={engine?.cloudflared} />
          </Card>
        </Section>
        <Section id="cloudflare" title="Cloudflare"><CloudflareCard /></Section>
        <Section id="storage" title="Storage">
          <Card className="p-4"><dl className="grid grid-cols-[150px_minmax(0,1fr)] gap-y-1.5">
            <Row k="Used by Hostify">{stats ? fmtBytes(stats.hostifyDataBytes) : "Not measured yet"}</Row>
            <Row k="Data folder">{engine?.dataDir ?? "Unknown"}</Row>
            <Row k="Components folder">{engine?.binDir ?? "Unknown"}</Row>
          </dl><p className="mt-3 text-[13px] text-ink2">Uninstalling keeps this folder by default. The uninstaller's opt-in checkbox deletes only the websites' served files; Hostify's database, MySQL data, backups, snapshots, logs and the component cache stay either way. Delete the folder yourself to remove everything. Credentials in Windows Credential Manager and Cloudflare records stay until you disconnect Cloudflare and unpublish each website.</p></Card>
        </Section>
        <Section id="security" title="How Hostify protects you">
          <Card className="p-4"><ul className="grid list-disc gap-1.5 ps-4 text-ink2">
            <li>Your Cloudflare token and tunnel credentials are kept in Windows Credential Manager, not in Hostify's database.</li>
            <li>Websites listen only on this PC's loopback address. The web server's admin API is off.</li>
            <li>The tunnel makes outbound connections only, so no router ports are opened.</li>
            <li>Only your Windows account can talk to the hosting engine.</li>
            <li>Applications run as your Windows user. Only host code you trust.</li>
          </ul></Card>
        </Section>
        <Section id="about" title="About">
          <Card className="p-4"><p className="font-medium">Hostify {engine?.version}</p>
            <p className="mt-1 text-ink2">Hosts static websites and Node.js and PHP applications, with MySQL databases, from your Windows PC. Uses Caddy and cloudflared, both under the Apache License 2.0; their licence texts are in the install folder.</p></Card>
        </Section>
      </div>
    </div>
  );
}
