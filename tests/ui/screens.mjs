// Captures the core screens for design review against the preview data layer (src/lib/mock.ts).
// Screenshots show layout and states only; they prove nothing about the engine or Cloudflare.
// Run: pnpm build && pnpm preview --port 4173, then: node tests/ui/screens.mjs <outDir>
import { chromium } from "playwright";
import { mkdirSync } from "node:fs";

const BASE = process.env.HOSTIFY_UI_URL ?? "http://localhost:4173/";
const OUT = process.argv[2] ?? "screens"; mkdirSync(OUT, { recursive: true });
const browser = await chromium.launch({ channel: "msedge", headless: true });
const errors = [];

async function page({ query = "", width = 1180, height = 760, theme = "light", scale = 1 } = {}) {
  const ctx = await browser.newContext({ viewport: { width, height }, colorScheme: theme, deviceScaleFactor: scale });
  await ctx.addInitScript(() => localStorage.setItem("hostify-onboarded", "1"));
  const p = await ctx.newPage();
  p.on("pageerror", (e) => errors.push(String(e)));
  await p.goto(BASE + query);
  await p.waitForTimeout(700);
  return p;
}
const nav = (p, name) => p.getByRole("navigation", { name: "Main" }).getByRole("button", { name: new RegExp(`^${name}`) }).first().click();
const snap = (p, name) => p.screenshot({ path: `${OUT}/${name}.png` });

for (const theme of ["light", "dark"]) for (const [w, h] of [[1180, 760], [900, 600]]) {
  const tag = `${theme}-${w}`; const p = await page({ theme, width: w, height: h });
  await snap(p, `overview-${tag}`);
  await nav(p, "Websites"); await p.waitForTimeout(300); await snap(p, `websites-${tag}`);
  await p.getByRole("button", { name: "Shop API", exact: true }).click(); await p.waitForTimeout(400); await snap(p, `site-shop-overview-${tag}`);
  if (w === 1180) {
    for (const tab of ["Deployments", "Backups", "Monitoring", "Settings"]) { await p.getByRole("tab", { name: tab }).click(); await p.waitForTimeout(400); await snap(p, `site-shop-${tab.toLowerCase()}-${tag}`); }
    await nav(p, "Websites"); await p.getByRole("button", { name: "Client portal", exact: true }).click(); await p.waitForTimeout(400); await snap(p, `site-portal-${tag}`);
    for (const n of ["Diagnostics", "Settings", "Activity", "Databases", "Domains"]) { await nav(p, n); await p.waitForTimeout(400); await snap(p, `${n.toLowerCase()}-${tag}`); }
    await p.getByRole("button", { name: "New website" }).first().click(); await p.waitForTimeout(400); await snap(p, `new-website-${tag}`);
  }
  await p.context().close();
}
for (const [q, name] of [["?empty", "first-run"], ["?offline", "engine-offline"], ["?partial", "partial-failure"], ["?legacy", "legacy-engine"]]) {
  const p = await page({ query: q }); await p.waitForTimeout(500); await snap(p, name);
  if (q === "?partial") { await nav(p, "Websites"); await p.getByRole("button", { name: "Shop API", exact: true }).click(); await p.getByRole("tab", { name: "Backups" }).click(); await p.waitForTimeout(500); await snap(p, "partial-backups"); }
  await p.context().close();
}
{ const p = await page({ query: "?slow" }); await p.waitForTimeout(300); await snap(p, "loading"); await p.context().close(); }
{ const p = await page({ width: 900, height: 600, scale: 1.5 }); await snap(p, "overview-900-scale150"); await p.context().close(); }
await browser.close();
console.log(errors.length ? `page errors:\n${errors.join("\n")}` : "no page errors");
