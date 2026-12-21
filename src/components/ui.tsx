import { Component, useEffect, useId, useRef, useState, type ButtonHTMLAttributes, type ErrorInfo, type InputHTMLAttributes, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AlertTriangle, CheckCircle2, ChevronDown, Info, Loader2, RefreshCw, X } from "lucide-react";
import { useStore } from "../store";

export function cx(...c: (string | false | undefined | null)[]) { return c.filter(Boolean).join(" "); }

export function fmtBytes(n: number) {
  if (!Number.isFinite(n) || n <= 0) return "0 B";
  const u = ["B", "KB", "MB", "GB", "TB"]; const i = Math.min(u.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
  return `${(n / 1024 ** i).toFixed(i === 0 ? 0 : 1)} ${u[i]}`;
}
export const fmtFiles = (n: number) => `${n} ${n === 1 ? "file" : "files"}`;
// Components report extra build text ("v2.11.7 h1:...", "cloudflared version 2026.10.6 (built ...)").
export const fmtVersion = (v?: string) => v?.match(/\d+\.\d+(\.\d+)?/)?.[0] ?? v ?? "unknown";
export function fmtTime(iso: string) {
  const d = new Date(iso); if (isNaN(+d)) return "";
  return d.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
}
/** "12 s ago", "4 min ago", "3 h ago", then a date. Strings live here so they can be localised in one place. */
export function fmtAgo(iso?: string | number | null, now = Date.now()) {
  if (iso === undefined || iso === null) return "never";
  const t = typeof iso === "number" ? iso : Date.parse(iso); if (!Number.isFinite(t)) return "unknown";
  const s = Math.max(0, Math.round((now - t) / 1000));
  if (s < 5) return "just now"; if (s < 60) return `${s} s ago`;
  const m = Math.round(s / 60); if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60); if (h < 36) return `${h} h ago`;
  return fmtTime(new Date(t).toISOString());
}
/** Re-renders every few seconds so relative times stay honest. */
export function useNow(ms = 5000) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const t = setInterval(() => setNow(Date.now()), ms); return () => clearInterval(t); }, [ms]);
  return now;
}

type BtnProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: "primary" | "secondary" | "ghost" | "danger"; busy?: boolean; size?: "sm" | "md";
};
export function Button({ variant = "secondary", size = "md", busy, children, className, disabled, type = "button", ...p }: BtnProps) {
  const v = {
    primary: "bg-brand text-brandink border-transparent font-semibold hover:brightness-110",
    secondary: "bg-panel text-ink border-line hover:bg-panel2 hover:border-linestrong",
    ghost: "bg-transparent text-ink2 border-transparent hover:bg-panel2 hover:text-ink",
    danger: "bg-panel text-bad border-line hover:bg-badsoft hover:border-bad",
  }[variant];
  return (
    <button {...p} type={type} disabled={disabled || busy} aria-busy={busy || undefined}
      className={cx("press inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-ctl border disabled:opacity-50 disabled:pointer-events-none",
        size === "sm" ? "h-8 px-3 text-[13px]" : "h-9 px-4", v, className)}>
      {busy && <Loader2 size={15} className="spin" aria-hidden />}
      {children}
    </button>
  );
}

export function IconButton({ label, children, className, type = "button", ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return (
    <button {...p} type={type} aria-label={label} title={p.title ?? label}
      className={cx("press grid h-8 w-8 place-items-center rounded-ctl text-ink2 hover:bg-panel2 hover:text-ink disabled:opacity-40 disabled:pointer-events-none", className)}>
      {children}
    </button>
  );
}

export function Card({ children, className, ...p }: { children: ReactNode; className?: string } & React.HTMLAttributes<HTMLElement>) {
  return <section {...p} className={cx("rounded-card border border-line bg-panel", className)}>{children}</section>;
}

export function Field({ label, hint, error, ...p }: InputHTMLAttributes<HTMLInputElement> & { label: string; hint?: string; error?: string }) {
  const auto = useId(); const id = p.id ?? auto; const note = `${id}-note`;
  return (
    <div className="grid gap-1.5">
      <label htmlFor={id} className="text-[13px] font-medium text-ink">{label}</label>
      <input id={id} {...p} aria-invalid={!!error} aria-describedby={error || hint ? note : undefined}
        className={cx("h-9 rounded-ctl border bg-panel px-3 text-ink transition-colors placeholder:text-ink3 focus:border-brand",
          error ? "border-bad" : "border-line", p.className)} />
      {error ? <p id={note} className="text-[13px] text-bad" role="alert">{error}</p> : hint && <p id={note} className="text-[13px] text-ink3">{hint}</p>}
    </div>
  );
}

export function Select({ label, children, className, ...p }: React.SelectHTMLAttributes<HTMLSelectElement> & { label: string }) {
  return (
    <label className={cx("flex items-center gap-2 text-[13px] text-ink2", className)}>{label}
      <select {...p} className="h-8 rounded-ctl border border-line bg-panel px-2 text-ink transition-colors hover:border-linestrong">{children}</select>
    </label>
  );
}

export function Switch({ label, desc, on, onChange, disabled, disabledReason }: { label: string; desc?: string; on: boolean; onChange: (v: boolean) => void; disabled?: boolean; disabledReason?: string }) {
  const id = useId();
  return (
    <div className="flex items-center justify-between gap-6 py-3.5">
      <div><div className="font-medium" id={`${id}-l`}>{label}</div>{desc && <div className="text-[13px] text-ink2" id={`${id}-d`}>{desc}</div>}
        {disabled && disabledReason && <div className="text-[13px] text-ink3">{disabledReason}</div>}</div>
      <button type="button" role="switch" aria-checked={on} aria-labelledby={`${id}-l`} aria-describedby={desc ? `${id}-d` : undefined} disabled={disabled} onClick={() => onChange(!on)}
        className={cx("relative h-[22px] w-10 shrink-0 rounded-full transition-colors disabled:opacity-50", on ? "bg-brand" : "bg-linestrong")}>
        <span className="absolute start-0.5 top-0.5 h-[18px] w-[18px] rounded-full bg-white shadow-sm" style={{ transform: on ? "translateX(18px)" : "none", transition: "transform var(--base) var(--spring)" }} />
      </button>
    </div>
  );
}

/** Radio group with roving focus: arrow keys move and select, Tab leaves the group. */
export function Segmented<T extends string>({ label, value, options, onChange, disabled }: { label: string; value: T; options: { value: T; label: string }[]; onChange: (v: T) => void; disabled?: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  function onKey(e: ReactKeyboardEvent) {
    if (disabled) return;
    const keys: Record<string, number> = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };
    let i = options.findIndex((o) => o.value === value);
    if (e.key in keys) i = (i + keys[e.key] + options.length) % options.length;
    else if (e.key === "Home") i = 0; else if (e.key === "End") i = options.length - 1; else return;
    e.preventDefault(); onChange(options[i].value);
    ref.current?.querySelectorAll<HTMLButtonElement>("[role=radio]")[i]?.focus();
  }
  return (
    <div ref={ref} role="radiogroup" aria-label={label} onKeyDown={onKey} className="inline-flex rounded-ctl border border-line bg-panel p-0.5">
      {options.map((o) => {
        const on = o.value === value;
        return (
          <button key={o.value} type="button" role="radio" aria-checked={on} tabIndex={on ? 0 : -1} aria-disabled={disabled || undefined} onClick={() => { if (!disabled) onChange(o.value); }}
            className={cx("press h-7 rounded-[5px] px-3.5", on ? "bg-brand font-medium text-brandink" : "text-ink2 hover:text-ink")}>{o.label}</button>
        );
      })}
    </div>
  );
}

/** WAI-ARIA tabs with automatic activation. Panels are rendered by the caller with `tabPanelProps`. */
export function Tabs<T extends string>({ label, value, tabs, onChange, idBase }: { label: string; value: T; tabs: { id: T; label: string; badge?: ReactNode }[]; onChange: (v: T) => void; idBase: string }) {
  const ref = useRef<HTMLDivElement>(null);
  function onKey(e: ReactKeyboardEvent) {
    let i = tabs.findIndex((t) => t.id === value);
    if (e.key === "ArrowRight") i = (i + 1) % tabs.length; else if (e.key === "ArrowLeft") i = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") i = 0; else if (e.key === "End") i = tabs.length - 1; else return;
    e.preventDefault(); onChange(tabs[i].id); ref.current?.querySelectorAll<HTMLButtonElement>("[role=tab]")[i]?.focus();
  }
  return (
    <div ref={ref} role="tablist" aria-label={label} onKeyDown={onKey} className="flex gap-0.5 overflow-x-auto border-b border-line">
      {tabs.map((t) => {
        const on = t.id === value;
        return (
          <button key={t.id} id={`${idBase}-tab-${t.id}`} type="button" role="tab" aria-selected={on} aria-controls={`${idBase}-panel`} tabIndex={on ? 0 : -1} onClick={() => onChange(t.id)}
            className={cx("press -mb-px flex shrink-0 items-center gap-1.5 border-b-2 px-3 py-2 text-[13.5px]", on ? "border-brand font-semibold text-ink" : "border-transparent text-ink2 hover:text-ink")}>
            {t.label}{t.badge}
          </button>
        );
      })}
    </div>
  );
}
export const tabPanelProps = (idBase: string, tab: string) => ({ id: `${idBase}-panel`, role: "tabpanel", "aria-labelledby": `${idBase}-tab-${tab}`, tabIndex: 0 });

const TONE = {
  ok: "bg-oksoft text-ok", wait: "bg-warnsoft text-warn", idle: "bg-panel2 text-ink2", bad: "bg-badsoft text-bad", brand: "bg-brandsoft text-brand",
} as const;
export type Tone = keyof typeof TONE;
export function Pill({ tone, busy, children }: { tone: Tone; busy?: boolean; children: ReactNode }) {
  return (
    <span className={cx("inline-flex items-center gap-1.5 whitespace-nowrap rounded-full px-2 py-0.5 text-[12px] font-medium", TONE[tone])}>
      {busy ? <Loader2 size={11} className="spin" aria-hidden /> : <span className="h-1.5 w-1.5 rounded-full bg-current" aria-hidden />}
      {children}
    </span>
  );
}

const STATUS: Record<string, { text: string; tone: Tone; busy?: boolean }> = {
  running: { text: "Running", tone: "ok" },
  starting: { text: "Starting", tone: "wait", busy: true },
  deploying: { text: "Publishing", tone: "wait", busy: true },
  stopped: { text: "Stopped", tone: "idle" },
  error: { text: "Crashed", tone: "bad" },
};
export function StatusPill({ status }: { status: string }) {
  const s = STATUS[status] ?? STATUS.stopped;
  return <Pill tone={s.tone} busy={s.busy}>{s.text}</Pill>;
}

/** Inline notice. Tone carries meaning, so "info" is neutral and colourless. */
export function Notice({ tone = "info", title, children, action, className }: { tone?: "info" | "warn" | "bad" | "ok"; title?: ReactNode; children?: ReactNode; action?: ReactNode; className?: string }) {
  const style = { info: "border-line bg-panel2", warn: "border-warn/40 bg-warnsoft", bad: "border-bad/40 bg-badsoft", ok: "border-ok/40 bg-oksoft" }[tone];
  const Icon = tone === "ok" ? CheckCircle2 : tone === "info" ? Info : AlertTriangle;
  const ic = { info: "text-ink2", warn: "text-warn", bad: "text-bad", ok: "text-ok" }[tone];
  return (
    <div role={tone === "bad" ? "alert" : "status"} className={cx("flex items-start gap-3 rounded-card border p-3.5", style, className)}>
      <Icon size={17} className={cx("mt-0.5 shrink-0", ic)} aria-hidden />
      <div className="min-w-0 flex-1">{title && <p className="font-semibold">{title}</p>}{children && <div className={cx("text-[13.5px]", !!title && "mt-0.5 text-ink2")}>{children}</div>}</div>
      {action && <div className="shrink-0 self-center">{action}</div>}
    </div>
  );
}

/** States the age of what's shown, and says plainly when the last refresh failed. */
export function Freshness({ at, error, onRetry, label = "Updated", className }: { at?: number | string | null; error?: string; onRetry?: () => void; label?: string; className?: string }) {
  const now = useNow();
  if (error) return (
    <span className={cx("inline-flex flex-wrap items-center gap-1.5 text-[12.5px] text-warn", className)} role="status">
      <AlertTriangle size={13} aria-hidden />{at ? `Stale: last good data ${fmtAgo(at, now)}.` : "Couldn't load."} <span className="text-ink3">{error}</span>
      {onRetry && <button type="button" onClick={onRetry} className="press inline-flex items-center gap-1 rounded px-1 font-medium text-brand hover:underline"><RefreshCw size={12} aria-hidden />Retry</button>}
    </span>
  );
  if (!at) return null;
  return <span className={cx("text-[12.5px] text-ink3", className)}>{label} {fmtAgo(at, now)}</span>;
}

export function Skeleton({ className }: { className?: string }) { return <div className={cx("skeleton", className)} aria-hidden />; }

export function Disclosure({ title, children, defaultOpen, className }: { title: ReactNode; children: ReactNode; defaultOpen?: boolean; className?: string }) {
  const [open, setOpen] = useState(!!defaultOpen); const id = useId();
  return (
    <div className={className}>
      <button type="button" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}
        className="press flex w-full items-center gap-1.5 rounded-ctl py-1 text-start text-[13px] font-medium text-ink2 hover:text-ink">
        <ChevronDown size={14} aria-hidden style={{ transform: open ? "none" : "rotate(-90deg)", transition: "transform var(--base) var(--ease-out)" }} />{title}
      </button>
      <div id={id} className="disclose" data-open={open}><div inert={!open}>{children}</div></div>
    </div>
  );
}

export function Empty({ icon, title, body, action }: { icon: ReactNode; title: string; body: string; action?: ReactNode }) {
  return (
    <div className="grid place-items-center gap-3 px-6 py-12 text-center">
      <div className="grid h-11 w-11 place-items-center rounded-full bg-panel2 text-ink2">{icon}</div>
      <h3 className="text-lg font-semibold">{title}</h3>
      <p className="max-w-sm text-ink2">{body}</p>
      {action}
    </div>
  );
}

/** A request failed: say so, keep the reason, offer the retry. Never rendered as "nothing here". */
export function LoadError({ what, error, onRetry }: { what: string; error: string; onRetry?: () => void }) {
  return (
    <div role="alert" className="grid place-items-center gap-2 px-6 py-10 text-center">
      <AlertTriangle size={20} className="text-bad" aria-hidden />
      <p className="font-semibold">Couldn't load {what}</p>
      <p className="selectable max-w-md text-[13px] text-ink2">{error}</p>
      {onRetry && <Button size="sm" onClick={onRetry}><RefreshCw size={13} aria-hidden />Try again</Button>}
    </div>
  );
}

// Open dialogs, innermost last. Only the innermost one reacts to Escape and Tab.
const openDialogs: object[] = [];
const FOCUSABLE = "button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href],[tabindex='0']";

export function Modal({ title, onClose, children, wide, footer, closeButton = true }: { title: string; onClose: () => void; children: ReactNode; wide?: boolean; footer?: ReactNode; closeButton?: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(onClose); close.current = onClose;
  useEffect(() => {
    const prev = document.activeElement as HTMLElement | null;
    const self = {}; openDialogs.push(self);
    const body = ref.current?.querySelector<HTMLElement>("[data-modal-body]");
    (body?.querySelector<HTMLElement>(FOCUSABLE) ?? ref.current?.querySelector<HTMLElement>(FOCUSABLE))?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (openDialogs[openDialogs.length - 1] !== self) return;
      if (e.key === "Escape") { e.stopPropagation(); close.current(); }
      if (e.key === "Tab" && ref.current) {
        const f = [...ref.current.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => !el.closest("[inert]"));
        if (!f.length) return;
        const first = f[0], last = f[f.length - 1];
        if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
        else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
      }
    };
    document.addEventListener("keydown", onKey);
    return () => { document.removeEventListener("keydown", onKey); openDialogs.splice(openDialogs.indexOf(self), 1); prev?.focus?.(); };
  }, []);
  return createPortal(
    <div className="scrim-in fixed inset-0 z-40 grid place-items-center bg-[#090c13]/55 p-4" onMouseDown={(e) => e.target === e.currentTarget && close.current()}>
      <div ref={ref} role="dialog" aria-modal="true" aria-label={title}
        className={cx("sheet-in flex max-h-[92vh] w-full flex-col rounded-[var(--radius-sheet)] border border-line bg-panel shadow-[var(--shadow-pop)]", wide ? "max-w-[740px]" : "max-w-lg")}>
        <header className="flex items-center justify-between border-b border-line px-5 py-3">
          <h2 className="truncate text-[17px] font-semibold">{title}</h2>
          {closeButton && <IconButton label="Close" onClick={onClose}><X size={17} /></IconButton>}
        </header>
        <div data-modal-body className="overflow-y-auto p-5">{children}</div>
        {footer && <footer className="flex items-center justify-end gap-2 border-t border-line px-5 py-3">{footer}</footer>}
      </div>
    </div>,
    document.body,
  );
}

/** Destructive actions name their target and are never the default focus. `typeName` adds a type-to-confirm field. */
export function Confirm({ title, children, action, onConfirm, onClose, typeName }: { title: string; children: ReactNode; action: string; onConfirm: () => Promise<void>; onClose: () => void; typeName?: string }) {
  const [busy, setBusy] = useState(false); const [err, setErr] = useState<string>(); const [typed, setTyped] = useState("");
  const blocked = !!typeName && typed !== typeName;
  return (
    <Modal title={title} onClose={onClose} footer={<>
      <Button onClick={onClose}>Cancel</Button>
      <Button variant="danger" busy={busy} disabled={blocked} title={blocked ? `Type ${typeName} to enable` : undefined}
        onClick={async () => { setBusy(true); setErr(undefined); try { await onConfirm(); onClose(); } catch (e) { setErr((e as Error).message); setBusy(false); } }}>{action}</Button>
    </>}>
      {children}
      {typeName && <div className="mt-4"><Field label={`Type ${typeName} to confirm`} value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" spellCheck={false} /></div>}
      {err && <p role="alert" className="selectable mt-3 text-bad">{err}</p>}
    </Modal>
  );
}

export function Toasts() {
  const toasts = useStore((s) => s.toasts); const dismissToast = useStore((s) => s.dismissToast);
  return (
    <div className="pointer-events-none fixed bottom-4 end-4 z-50 grid w-[360px] max-w-[calc(100vw-32px)] gap-2" aria-live="polite">
      {toasts.map((t) => {
        const Icon = t.kind === "ok" ? CheckCircle2 : t.kind === "error" ? AlertTriangle : Info;
        const tone = t.kind === "ok" ? "text-ok" : t.kind === "error" ? "text-bad" : "text-ink2";
        return (
          <div key={t.id} role={t.kind === "error" ? "alert" : "status"}
            className="sheet-in pointer-events-auto flex items-start gap-3 rounded-card border border-line bg-panel p-3 shadow-[var(--shadow-pop)]">
            <Icon size={17} className={cx("mt-0.5 shrink-0", tone)} aria-hidden />
            <p className="flex-1 break-words">{t.text}</p>
            <IconButton label="Dismiss" className="-me-1 -mt-1 h-7 w-7" onClick={() => dismissToast(t.id)}><X size={14} /></IconButton>
          </div>
        );
      })}
    </div>
  );
}

export function Meter({ value, label, detail }: { value: number; label: string; detail: string }) {
  const v = Number.isFinite(value) ? Math.max(0, Math.min(100, value)) : 0;
  return (
    <div className="grid grid-cols-[72px_minmax(0,1fr)_auto] items-center gap-3">
      <span className="text-[13px] text-ink2">{label}</span>
      <div className="h-1.5 overflow-hidden rounded-full bg-sunk" role="meter" aria-label={label} aria-valuenow={Math.round(v)} aria-valuemin={0} aria-valuemax={100}>
        <div className={cx("h-full rounded-full transition-[width] duration-700", v > 90 ? "bg-bad" : v > 80 ? "bg-warn" : "bg-ink2")} style={{ width: `${v}%` }} />
      </div>
      <span className="tnum text-end text-[13px] text-ink2">{detail}</span>
    </div>
  );
}

export function PageHeader({ title, sub, children }: { title: string; sub?: ReactNode; children?: ReactNode }) {
  return (
    <header className="flex flex-wrap items-end justify-between gap-x-4 gap-y-2">
      <div className="min-w-0"><h1 className="text-[28px] font-bold">{title}</h1>{sub && <div className="mt-1 text-ink2">{sub}</div>}</div>
      {children && <div className="flex shrink-0 flex-wrap items-center gap-2">{children}</div>}
    </header>
  );
}

/** Section heading inside a page: a quiet title with an optional trailing control. */
export function SectionTitle({ title, children, id }: { title: string; children?: ReactNode; id?: string }) {
  return (
    <div className="mb-2.5 flex flex-wrap items-baseline justify-between gap-2">
      <h2 id={id} className="text-[17px] font-semibold">{title}</h2>{children && <div className="flex items-center gap-2">{children}</div>}
    </div>
  );
}

/** Keeps one broken screen from blanking the whole app, and offers a way back. */
export class ErrorBoundary extends Component<{ children: ReactNode; resetKey?: unknown; where?: string }, { error?: Error }> {
  state: { error?: Error } = {};
  static getDerivedStateFromError(error: Error) { return { error }; }
  componentDidCatch(error: Error, info: ErrorInfo) { console.error("Hostify view crashed", error, info.componentStack); }
  componentDidUpdate(prev: { resetKey?: unknown }) { if (prev.resetKey !== this.props.resetKey && this.state.error) this.setState({ error: undefined }); }
  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div role="alert" className="mx-auto mt-8 grid max-w-[560px] gap-3 rounded-card border border-line bg-panel p-6">
        <h2 className="text-[20px] font-semibold">{this.props.where ?? "This screen"} stopped working</h2>
        <p className="text-ink2">The rest of Hostify and your websites are unaffected. The hosting engine keeps running.</p>
        <pre className="selectable max-h-32 overflow-auto rounded-ctl bg-sunk p-3 font-mono text-[12px] text-ink2">{this.state.error.message}</pre>
        <div className="flex flex-wrap gap-2">
          <Button variant="primary" onClick={() => this.setState({ error: undefined })}>Try again</Button>
          <Button onClick={() => { useStore.getState().go("overview"); this.setState({ error: undefined }); }}>Go to Overview</Button>
          <Button variant="ghost" onClick={() => location.reload()}>Reload Hostify</Button>
        </div>
      </div>
    );
  }
}
