// SPDX-License-Identifier: GPL-3.0-or-later
// Shows where one paste of the fixed set `paste-set.mjs` picks spends its time in the page,
// after the click that drops it: the main thread's long tasks, the time in each viewer call,
// and the WebGL draws and buffer uploads before and after the change set reaches the viewer.
// It changes the board, so run it on a scratch copy, against a freshly started server.
//
//   node web/scripts/browser/paste-trace.mjs --board vcu118.kicad_pcb
import { flags, launch, openBoard } from './lib.mjs';
import { pasteSet } from './paste-set.mjs';

const f = flags();
const browser = await launch();
try {
  const page = await openBoard(browser, f.board ?? 'vcu118.kicad_pcb');
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.keyboard.press('Home');
  await page.waitForTimeout(500);
  const found = await page.evaluate(() => {
    const { viewer } = window.__leadframe;
    const footprints = viewer.footprints().map((fp) => ({
      id: fp.id,
      reference: fp.reference,
      position_mm: { x: fp.x, y: fp.y },
    }));
    return { footprints, copper: viewer.find(JSON.stringify({ kinds: ['track', 'via'], limit: 10000 }), '').items };
  });
  await page.evaluate(async ({ ids, middle }) => {
    const { viewer, store } = window.__leadframe;
    const copied = await store.read({ command: 'copy_items', ids, x: middle.x, y: middle.y });
    await navigator.clipboard.writeText(copied.text);
    store.select([]);
    const t = (window.__trace = { start: null, reached: null, longTasks: [], viewer: {}, gl: {} });
    const since = () => performance.now() - t.start;
    addEventListener('pointerdown', () => (t.start = performance.now()), true);
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (t.start !== null) t.longTasks.push({ at: e.startTime - t.start, ms: e.duration });
      }
    }).observe({ entryTypes: ['longtask'] });
    // Every viewer call: its total time, its count and when it was first made.
    const proto = Object.getPrototypeOf(viewer);
    for (const name of Object.getOwnPropertyNames(proto)) {
      const fn = proto[name];
      if (typeof fn !== 'function' || name === 'constructor') continue;
      viewer[name] = function (...args) {
        const s = performance.now();
        if (name === 'apply_change_set' && t.start !== null) t.reached = since();
        const out = fn.apply(this, args);
        if (t.start !== null) {
          const e = (t.viewer[name] ??= { ms: 0, calls: 0, firstAt: s - t.start });
          e.ms += performance.now() - s;
          e.calls++;
        }
        return out;
      };
    }
    // Draw calls and the bytes handed to buffers, before and after the change set.
    const gl = document.querySelector('canvas').getContext('webgl2');
    for (const name of ['bufferData', 'bufferSubData', 'drawArrays', 'drawElements', 'drawElementsInstanced']) {
      const fn = gl[name].bind(gl);
      gl[name] = (...args) => {
        if (t.start !== null) {
          const key = `${name} ${t.reached === null ? 'before' : 'after'}`;
          const e = (t.gl[key] ??= { calls: 0, bytes: 0 });
          e.calls++;
          const data = args.find((a) => ArrayBuffer.isView(a));
          if (name.startsWith('buffer')) e.bytes += data ? data.byteLength : typeof args[1] === 'number' ? args[1] : 0;
        }
        return fn(...args);
      };
    }
  }, pasteSet(found.footprints, found.copper));
  const at = await page.evaluate(() => {
    const r = document.querySelector('canvas').getBoundingClientRect();
    return { x: r.left + r.width * 0.3, y: r.top + r.height * 0.3 };
  });
  await page.mouse.move(at.x, at.y);
  await page.keyboard.press('Control+v');
  await page.waitForFunction(() => window.__leadframe.store.mover.moving());
  const before = await page.evaluate(() => document.querySelector('footer .rev').textContent);
  await page.mouse.click(at.x, at.y);
  await page.waitForFunction((r) => document.querySelector('footer .rev').textContent !== r, before, {
    timeout: 120000,
  });
  // Long enough for the frames after the change set.
  await page.waitForTimeout(15000);
  const trace = await page.evaluate(() => window.__trace);
  const round = (n) => Math.round(n);
  console.log(JSON.stringify({ changeSetReachedMs: round(trace.reached) }));
  console.log(JSON.stringify({ longTasks: trace.longTasks.filter((l) => l.ms >= 50).map((l) => ({ at: round(l.at), ms: round(l.ms) })) }));
  const calls = Object.entries(trace.viewer)
    .filter(([, e]) => e.ms >= 5)
    .sort((a, b) => b[1].ms - a[1].ms)
    .map(([name, e]) => ({ name, ms: round(e.ms), calls: e.calls, firstAt: round(e.firstAt) }));
  console.log(JSON.stringify({ viewerCalls: calls }));
  console.log(JSON.stringify({ gl: trace.gl }));
} finally {
  await browser.close();
}
