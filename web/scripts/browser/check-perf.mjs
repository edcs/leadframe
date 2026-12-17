// SPDX-License-Identifier: GPL-3.0-or-later
// Loads a large board and records load time, JS heap, pan and zoom frame times, the time a
// pick takes (what a click selects, and the items under the pointer) and the cost of each
// update of a footprint drag. A drag moves a footprint and commits the move, so run it on a
// scratch copy of the board. Exits 1 when the median pick takes 2 ms or more.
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

  // Picks, at the fitted view, where each pixel covers the most items: what a click selects
  // (`selection_candidates`) and the items under the pointer (`hits`), on a grid of points
  // across the canvas. The press of a drag makes both calls.
  await page.keyboard.press('f');
  await page.waitForTimeout(300);
  const picks = await page.evaluate(() => {
    const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
    const viewer = window.__leadframe.viewer;
    const r = document.querySelector('canvas').getBoundingClientRect();
    const times = { selection_candidates: [], hits: [] };
    let found = 0;
    for (let i = 1; i < 30; i++) {
      for (let j = 1; j < 20; j++) {
        const x = (r.width * i) / 30;
        const y = (r.height * j) / 20;
        for (const name of ['selection_candidates', 'hits']) {
          const t = performance.now();
          const out = viewer[name](x, y);
          times[name].push(performance.now() - t);
          if (name === 'hits' && out.length > 0) found++;
        }
      }
    }
    const stat = (a) => ({ median: q(a, 0.5), p95: q(a, 0.95), max: Math.max(...a), calls: a.length });
    return {
      pickMs: { selectionCandidates: stat(times.selection_candidates), hits: stat(times.hits) },
      pointsOnItems: found,
    };
  });
  console.log(JSON.stringify(picks));
  const pickFailed = picks.pickMs.selectionCandidates.median >= 2 || picks.pickMs.hits.median >= 2;
  if (pickFailed) console.log('FAIL the median pick takes 2 ms or more');

  // Zoomed in past the net-name thresholds: 20 wheel steps in (about 36 times the fitted
  // scale, past where pad, via and track names appear), a pan there, and back out. The
  // viewer's `zoom_at` and `pan` calls, where the names are laid out, are timed too.
  await page.evaluate(() => {
    window.__gaps.length = 0;
    window.__lfFrames.length = 0;
    window.__viewCalls = [];
    const viewer = window.__leadframe.viewer;
    for (const name of ['zoom_at', 'pan']) {
      const call = viewer[name].bind(viewer);
      viewer[name] = (...args) => {
        const t = performance.now();
        const out = call(...args);
        window.__viewCalls.push(performance.now() - t);
        return out;
      };
    }
  });
  for (let i = 0; i < 20; i++) await page.mouse.wheel(0, -120);
  await page.mouse.down({ button: 'middle' });
  for (let i = 0; i < 40; i++) await page.mouse.move(c.x + i * 12, c.y + i * 6);
  await page.mouse.up({ button: 'middle' });
  const deep = await page.evaluate(() => ({
    heapUsed: performance.memory?.usedJSHeapSize ?? null,
  }));
  for (let i = 0; i < 20; i++) await page.mouse.wheel(0, 120);
  const zoomed = await page.evaluate(() => {
    const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
    return {
      zoomedIn: true,
      rafGapMs: { median: q(window.__gaps, 0.5), p95: q(window.__gaps, 0.95) },
      renderCallMs: { median: q(window.__lfFrames, 0.5), p95: q(window.__lfFrames, 0.95) },
      viewCallMs: {
        median: q(window.__viewCalls, 0.5),
        p95: q(window.__viewCalls, 0.95),
        max: Math.max(...window.__viewCalls),
        calls: window.__viewCalls.length,
      },
    };
  });
  console.log(JSON.stringify({ ...zoomed, ...deep }));

  // A footprint drag at the fitted view: the press picks the footprint nearest the middle
  // that a click there selects on its own, then 12 pointer moves each call `preview_move`
  // and draw a frame. Each update costs its `preview_move` call plus the `render()` after it.
  await page.keyboard.press('f');
  await page.waitForTimeout(300);
  const start = await page.evaluate(() => {
    const viewer = window.__leadframe.viewer;
    const r = document.querySelector('canvas').getBoundingClientRect();
    const mid = { x: r.width / 2, y: r.height / 2 };
    const near = viewer
      .footprints()
      .map((f) => {
        const s = viewer.to_screen(f.x, f.y);
        return { f, x: s[0], y: s[1], d: Math.hypot(s[0] - mid.x, s[1] - mid.y) };
      })
      .sort((a, b) => a.d - b.d);
    for (const c of near.slice(0, 200)) {
      const pick = viewer.selection_candidates(c.x, c.y);
      if (pick.items.length === 1 && pick.items[0].id === c.f.id) {
        return { reference: c.f.reference, px: r.left + c.x, py: r.top + c.y };
      }
    }
    return null;
  });
  if (!start) throw new Error('no footprint near the middle that a click selects on its own');
  await page.evaluate(() => {
    window.__lfFrames.length = 0;
    window.__previewCalls = [];
    const viewer = window.__leadframe.viewer;
    const call = viewer.preview_move.bind(viewer);
    viewer.preview_move = (...args) => {
      const t = performance.now();
      const out = call(...args);
      window.__previewCalls.push(performance.now() - t);
      return out;
    };
  });
  await page.mouse.move(start.px, start.py);
  await page.mouse.down();
  for (let i = 1; i <= 12; i++) {
    await page.mouse.move(start.px + i * 4, start.py + i * 2);
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => done())));
  }
  const drag = await page.evaluate(() => {
    const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
    const frames = [...window.__lfFrames];
    const moves = window.__previewCalls;
    return {
      drag: true,
      previewMoveMs: { median: q(moves, 0.5), p95: q(moves, 0.95), calls: moves.length },
      renderCallMs: { median: q(frames, 0.5), p95: q(frames, 0.95), calls: frames.length },
    };
  });
  await page.mouse.up();
  console.log(JSON.stringify({ footprint: start.reference, ...drag }));
  if (drag.previewMoveMs.calls === 0) throw new Error('the drag made no preview_move calls');
  if (pickFailed) process.exitCode = 1;
} finally {
  await browser.close();
}
