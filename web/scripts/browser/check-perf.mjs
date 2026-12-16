// SPDX-License-Identifier: GPL-3.0-or-later
// Loads a large board and records load time, JS heap and pan and zoom frame times.
//
//   node web/scripts/browser/check-perf.mjs --board vcu118.kicad_pcb [--webgpu]
import { flags, launch, openBoard } from './lib.mjs';

const f = flags();
const browser = await launch({ webgpu: !!f.webgpu });
try {
  const t0 = Date.now();
  const page = await openBoard(browser, f.board, { webgpu: !!f.webgpu });
  const load = Date.now() - t0;
  await page.waitForTimeout(2000);
  const info = await page.evaluate(async () => ({
    footprints: window.__leadframe.viewer.footprints().length,
    heapUsed: performance.memory?.usedJSHeapSize ?? null,
    webgpuAdapter: navigator.gpu ? !!(await navigator.gpu.requestAdapter()) : false,
  }));
  console.log(JSON.stringify({ loadMs: load, ...info }));
  await page.evaluate(() => {
    window.__gaps = [];
    let last = performance.now();
    (function tick() {
      const now = performance.now();
      window.__gaps.push(now - last);
      last = now;
      requestAnimationFrame(tick);
    })();
    window.__lfFrames.length = 0;
  });
  const c = await page.evaluate(() => {
    const r = document.querySelector('canvas').getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  });
  await page.mouse.move(c.x, c.y);
  for (let i = 0; i < 30; i++) await page.mouse.wheel(0, i < 15 ? -120 : 120);
  await page.mouse.down({ button: 'middle' });
  for (let i = 0; i < 40; i++) await page.mouse.move(c.x + i * 6, c.y + i * 3);
  await page.mouse.up({ button: 'middle' });
  const stats = await page.evaluate(() => {
    const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
    return {
      rafGapMs: { median: q(window.__gaps, 0.5), p95: q(window.__gaps, 0.95) },
      renderCallMs: { median: q(window.__lfFrames, 0.5), p95: q(window.__lfFrames, 0.95) },
    };
  });
  console.log(JSON.stringify(stats));
} finally {
  await browser.close();
}
