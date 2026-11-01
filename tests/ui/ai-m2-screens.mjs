import { chromium } from 'playwright';
import { mkdirSync } from 'node:fs';
const out = process.argv[2];
mkdirSync(out, { recursive: true });
const browser = await chromium.launch({ channel: 'msedge', headless: true });
for (const theme of ['light', 'dark']) {
  for (const [width, height] of [[1180, 760], [900, 600]]) {
    const context = await browser.newContext({ viewport: { width, height }, colorScheme: theme });
    await context.addInitScript(() => localStorage.setItem('hostify-onboarded', '1'));
    const page = await context.newPage();
    await page.goto('http://127.0.0.1:4173/?ai=ready');
    await page.getByRole('radio', { name: 'AI Studio' }).click();
    await page.getByRole('navigation', { name: 'Main' }).getByRole('button', { name: 'Assistants', exact: true }).click();
    await page.getByText('Customer support', { exact: true }).waitFor();
    await page.screenshot({ path: `${out}/list-${theme}-${width}.png` });
    await page.getByText('Customer support', { exact: true }).click();
    await page.screenshot({ path: `${out}/setup-${theme}-${width}.png` });
    await page.getByRole('tab', { name: 'Test' }).click();
    await page.getByLabel('Test message').fill('I need a refund');
    await page.getByRole('button', { name: 'Send test' }).click();
    await page.getByText('Handoff', { exact: true }).waitFor();
    await page.screenshot({ path: `${out}/test-${theme}-${width}.png` });
    await page.getByRole('tab', { name: 'Evaluate' }).click();
    await page.getByRole('button', { name: 'Run all' }).click();
    await page.getByText('Pass', { exact: true }).waitFor();
    await page.screenshot({ path: `${out}/evaluate-${theme}-${width}.png` });
    await context.close();
  }
}
await browser.close();
