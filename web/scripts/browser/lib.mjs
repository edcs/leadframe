// SPDX-License-Identifier: GPL-3.0-or-later
// Shared by the browser scripts. They drive a real Chromium against a running
// `leadframe serve` (default http://127.0.0.1:4310) and the built app (`pnpm -C web build`).
//
//   LEADFRAME_URL        where the server is
//   LEADFRAME_CHROMIUM_NO_SANDBOX  pass --no-sandbox (set automatically when CI is)
//   LEADFRAME_CHROMIUM   path to a Chromium or Chrome binary; without it playwright-core's own
//                        browser is used (`npx playwright-core install chromium`)
//   LEADFRAME_HEADED     show the browser window, which on a Mac gives WebGPU the real GPU
//
// One browser at a time, a few pages: well inside the "Playwright --workers=2" budget.
import { chromium } from 'playwright-core';

export const URL_BASE = process.env.LEADFRAME_URL ?? 'http://127.0.0.1:4310';

/** Command-line flags: `--name value` pairs and bare `--flag`s. */
export function flags(argv = process.argv.slice(2)) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    if (!argv[i].startsWith('--')) continue;
    const name = argv[i].slice(2);
    const next = argv[i + 1];
    if (next && !next.startsWith('--')) {
      out[name] = next;
      i++;
    } else {
      out[name] = true;
    }
  }
  return out;
}

export async function launch({ webgpu = false, headed = !!process.env.LEADFRAME_HEADED } = {}) {
  return chromium.launch({
    headless: !headed,
    executablePath: process.env.LEADFRAME_CHROMIUM || undefined,
    args: [
      ...(process.env.CI || process.env.LEADFRAME_CHROMIUM_NO_SANDBOX ? ['--no-sandbox'] : []),
      ...(webgpu ? ['--enable-unsafe-webgpu', '--ignore-gpu-blocklist'] : []),
    ],
  });
}

/** Opens the app on a board and waits for its footprints. */
export async function openBoard(
  browser,
  board,
  { webgpu = false, width = 1600, height = 1000, deviceScaleFactor = 1, init, log } = {},
) {
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor });
  const page = await context.newPage();
  // A script run in the page before the app, for example to watch which GPU APIs it calls.
  if (init) await page.addInitScript(init);
  // `log`, if given, also collects them, for a script that fails on any.
  page.on('pageerror', (e) => {
    console.log('pageerror:', e.message.slice(0, 300));
    log?.push(`pageerror: ${e.message}`);
  });
  page.on('console', (m) => {
    const text = m.text();
    if (m.type() === 'error' || text.includes('panicked')) {
      console.log('console:', text.slice(0, 300));
      log?.push(`console: ${text}`);
    }
  });
  const gpu = webgpu ? '&gpu=webgpu' : '';
  await page.goto(`${URL_BASE}/?debug&board=${encodeURIComponent(board)}${gpu}`);
  await page.waitForFunction(() => window.__leadframe?.viewer.footprints().length > 0, null, {
    timeout: 180000,
  });
  return page;
}

/** A footprint's position and its pixel on the page. */
export function footprint(page, reference) {
  return page.evaluate((reference) => {
    const { viewer } = window.__leadframe;
    const f = viewer.footprints().find((f) => f.reference === reference);
    const s = viewer.to_screen(f.x, f.y);
    const r = document.querySelector('canvas').getBoundingClientRect();
    return { id: f.id, x: f.x, y: f.y, angle: f.angle, px: r.left + s[0], py: r.top + s[1] };
  }, reference);
}

export const status = (page) =>
  page.evaluate(() => ({
    rev: document.querySelector('footer .rev')?.textContent,
    origin: document.querySelector('footer .origin')?.textContent ?? null,
  }));
