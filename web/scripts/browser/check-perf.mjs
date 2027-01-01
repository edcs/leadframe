// SPDX-License-Identifier: GPL-3.0-or-later
// Loads a large board and records load time, JS heap, pan and zoom frame times, the time a
// pick takes (what a click selects, and the items under the pointer) and the cost of each
// update of a footprint drag. The drags end with Esc and commit nothing, but run it on a
// scratch copy of the board all the same. A width typed into the Properties panel is then sent
// for one track, again and again, and 1000 copied items are pasted, which do change the board.
// Exits 1 when the median pick takes 2 ms or more, when the frame after a drag update is too slow
// (see the drag section), when a property change takes too long (see the property section), or
// when a paste does (see the paste section).
//
//   node web/scripts/browser/check-perf.mjs --board vcu118.kicad_pcb [--webgpu] [--drag-only]
//     [--property-only] [--paste-only] [--width 1600] [--height 1000] [--scale 1]
import { flags, launch, openBoard } from './lib.mjs';
import { described, pasteSet } from './paste-set.mjs';

const f = flags();
const browser = await launch({ webgpu: !!f.webgpu });
try {
  const t0 = Date.now();
  // `--width` and `--height` size the page, 1600 by 1000 by default, and `--scale` sets the
  // device pixel ratio, 1 by default. A scale below 1 keeps the layout but draws the canvas with
  // fewer pixels, which leaves the software rasteriser little to fill and takes most of its cost
  // out of the figures.
  const size = {
    width: Number(f.width ?? 1600),
    height: Number(f.height ?? 1000),
    deviceScaleFactor: Number(f.scale ?? 1),
  };
  const page = await openBoard(browser, f.board, { webgpu: !!f.webgpu, ...size });
  const load = Date.now() - t0;
  await page.waitForTimeout(2000);
  const info = await page.evaluate(async () => ({
    footprints: window.__leadframe.viewer.footprints().length,
    heapUsed: performance.memory?.usedJSHeapSize ?? null,
    webgpuAdapter: navigator.gpu ? !!(await navigator.gpu.requestAdapter()) : false,
  }));
  console.log(JSON.stringify({ loadMs: load, ...info }));
  let pickFailed = false;
  // `--drag-only` skips to the drags, `--property-only` to the property change and
  // `--paste-only` to the paste: the pan, zoom and pick figures take minutes on a software
  // rasteriser.
  const only = f['drag-only'] || f['property-only'] || f['paste-only'];
  if (!only) {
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
    await page.keyboard.press('Home');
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
    pickFailed = picks.pickMs.selectionCandidates.median >= 2 || picks.pickMs.hits.median >= 2;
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
  }

  // Footprint drags at the fitted view. A frame with nothing changed comes first, as the
  // baseline: the store is invalidated and the frame drawn, DRAG_UPDATES times. Then two drags,
  // each of DRAG_UPDATES pointer moves that each call `preview_items` and draw a frame: one of
  // a footprint with the board's median pad count near the middle, and one of the footprint
  // with the most pads (VCU118's FPGA). A drag only previews: the board stays put until the
  // drop, so the frame after an update shifts the dragged copies on the GPU. Each drag ends
  // with Esc, which abandons it, so the board isn't changed.
  //
  // The median drag's frame after an update must take a median of DRAG_FRAME_MS or less. When
  // the baseline itself is over that (a software rasteriser on a big board), it must instead
  // be within DRAG_OVER_BASELINE_MS of the baseline's median. The largest footprint's figures
  // are reported, not checked.
  if (!only || f['drag-only']) await drags(page);
  if (!only || f['property-only']) await property(page);
  if (!only || f['paste-only']) await paste(page);
  if (pickFailed) process.exitCode = 1;
} finally {
  await browser.close();
}

async function drags(page) {
  const DRAG_UPDATES = 48;
  const DRAG_FRAME_MS = 10;
  const DRAG_OVER_BASELINE_MS = 1;
  await page.keyboard.press('Home');
  await page.waitForTimeout(300);
  await page.evaluate(() => {
    const viewer = window.__leadframe.viewer;
    window.__renders = [];
    window.__previewCalls = [];
    window.__previewIds = new Set();
    window.__updated = false;
    const render = viewer.render.bind(viewer);
    viewer.render = (...args) => {
      const t = performance.now();
      const out = render(...args);
      window.__renders.push({ ms: performance.now() - t, afterUpdate: window.__updated });
      window.__updated = false;
      return out;
    };
    const preview = viewer.preview_items.bind(viewer);
    viewer.preview_items = (...args) => {
      const t = performance.now();
      const out = preview(...args);
      window.__previewCalls.push(performance.now() - t);
      window.__previewIds.add(args[0]);
      window.__updated = true;
      return out;
    };
  });
  const nextFrame = () => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => done())));
  const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
  const stat = (a) => ({ median: q(a, 0.5), p95: q(a, 0.95), samples: a.length });

  await page.evaluate(() => (window.__renders.length = 0));
  for (let i = 0; i < DRAG_UPDATES; i++) {
    await page.evaluate(() => window.__leadframe.store.invalidate());
    await nextFrame();
  }
  const baseline = stat(await page.evaluate(() => window.__renders.map((r) => r.ms)));
  console.log(JSON.stringify({ unchangedFrameMs: baseline }));

  // Where to press to drag a footprint: a point a click selects it at, or one of its pads, or
  // failing those a point on it once it is selected.
  const targets = await page.evaluate(() => {
    const viewer = window.__leadframe.viewer;
    const r = document.querySelector('canvas').getBoundingClientRect();
    const mid = { x: r.width / 2, y: r.height / 2 };
    const all = viewer.footprints();
    const counts = all.map((f) => f.pad_count).sort((a, b) => a - b);
    const medianPads = counts[Math.floor(counts.length / 2)];
    const grabs = (f) => {
      const s = viewer.to_screen(f.x, f.y);
      for (const [dx, dy] of [[0, 0], [2, 0], [0, 2], [-2, 0], [0, -2], [4, 4], [-4, -4]]) {
        const x = s[0] + dx;
        const y = s[1] + dy;
        const pick = viewer.selection_candidates(x, y);
        if (pick.items.length !== 1) continue;
        const id = pick.items[0].id;
        if (id === f.id || viewer.describe(id, '').owner === f.id) {
          return { id: f.id, reference: f.reference, pads: f.pad_count, px: r.left + x, py: r.top + y };
        }
      }
      // A footprint covered by its own pads (a BGA): selected first, a press on it drags it.
      if (viewer.hits(s[0], s[1]).some((h) => h.id === f.id)) {
        return { id: f.id, reference: f.reference, pads: f.pad_count, px: r.left + s[0], py: r.top + s[1], select: true };
      }
      return null;
    };
    const near = all
      .map((f) => {
        const s = viewer.to_screen(f.x, f.y);
        return { f, d: Math.hypot(s[0] - mid.x, s[1] - mid.y) };
      })
      .sort((a, b) => a.d - b.d)
      .slice(0, 300)
      .sort((a, b) => Math.abs(a.f.pad_count - medianPads) - Math.abs(b.f.pad_count - medianPads) || a.d - b.d);
    let median = null;
    for (const c of near) {
      const grab = grabs(c.f);
      if (grab && !grab.select && (median = grab)) break;
    }
    const largest = all.reduce((a, b) => (b.pad_count > a.pad_count ? b : a));
    return { medianPads, median, largest: grabs(largest) };
  });
  if (!targets.median) throw new Error('no footprint near the middle that a click selects on its own');

  const dragOf = async (target) => {
    await page.evaluate(() => {
      window.__renders.length = 0;
      window.__previewCalls.length = 0;
      window.__previewIds.clear();
    });
    if (target.select) await page.evaluate((id) => window.__leadframe.store.select([id]), target.id);
    await page.mouse.move(target.px, target.py);
    await page.mouse.down();
    for (let i = 1; i <= DRAG_UPDATES; i++) {
      await page.mouse.move(target.px + i * 2, target.py + i);
      await nextFrame();
    }
    const out = await page.evaluate(() => ({
      frames: window.__renders.filter((r) => r.afterUpdate).map((r) => r.ms),
      moves: [...window.__previewCalls],
      ids: [...window.__previewIds],
    }));
    // Esc abandons the drag, so the board stays as it was for the next one.
    await page.keyboard.press('Escape');
    await page.mouse.up();
    await nextFrame();
    if (out.moves.length === 0) throw new Error(`the drag of ${target.reference} made no preview_items calls`);
    if (out.ids.length !== 1 || out.ids[0] !== JSON.stringify([target.id])) {
      throw new Error(`the drag of ${target.reference} previewed ${out.ids.join(', ')}`);
    }
    return {
      footprint: target.reference,
      pads: target.pads,
      previewItemsMs: stat(out.moves),
      frameAfterUpdateMs: stat(out.frames),
    };
  };

  const median = await dragOf(targets.median);
  console.log(JSON.stringify({ drag: 'median', medianPads: targets.medianPads, ...median }));
  let dragFailed = false;
  if (baseline.median <= DRAG_FRAME_MS) {
    dragFailed = median.frameAfterUpdateMs.median > DRAG_FRAME_MS;
    if (dragFailed) console.log(`FAIL the frame after a drag update takes a median over ${DRAG_FRAME_MS} ms`);
  } else {
    dragFailed = median.frameAfterUpdateMs.median > baseline.median + DRAG_OVER_BASELINE_MS;
    if (dragFailed) {
      console.log(
        `FAIL the frame after a drag update takes a median over ${DRAG_OVER_BASELINE_MS} ms more than an unchanged frame`,
      );
    }
  }
  if (targets.largest) {
    console.log(JSON.stringify({ drag: 'largest', ...(await dragOf(targets.largest)) }));
  } else {
    console.log(JSON.stringify({ drag: 'largest', skipped: 'no point on it to press' }));
  }
  if (dragFailed) process.exitCode = 1;
}

// A property change on one item: one track is selected, and its width typed into the panel and
// sent with Enter, PROPERTY_CHANGES times. Each is timed in the page from the Enter key to the
// change set applied (the board's revision moves, the replica holding the change), and on to the
// panel showing it and the frame after that. The median of the first must be PROPERTY_MS or less.
async function property(page) {
  const PROPERTY_CHANGES = 20;
  const PROPERTY_MS = 50;
  const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
  const stat = (a) => ({ median: q(a, 0.5), p95: q(a, 0.95), samples: a.length });
  await page.evaluate(() => {
    const { viewer, store } = window.__leadframe;
    const [track] = viewer.find(JSON.stringify({ kinds: ['track'], limit: 1 }), '').items;
    store.select([track.id]);
    window.__changes = [];
    let start = null;
    let sample = null;
    addEventListener(
      'keydown',
      (e) => {
        if (e.key === 'Enter') start = performance.now();
      },
      true,
    );
    store.revision.subscribe(() => {
      if (start !== null) sample = { applied: performance.now() - start };
    });
    // The panel is set from the selection, after the change set is applied.
    store.panel.subscribe(() => {
      if (!sample) return;
      const from = start;
      const done = sample;
      start = sample = null;
      done.panel = performance.now() - from;
      requestAnimationFrame(() => window.__changes.push({ ...done, frame: performance.now() - from }));
    });
  });
  const width = page.locator('dd[data-property="Width"] input');
  for (let i = 0; i < PROPERTY_CHANGES; i++) {
    await width.fill(i % 2 ? '0.151' : '0.152'); // never the width it has
    await width.press('Enter');
    await page.waitForFunction((n) => window.__changes.length > n, i, { timeout: 60000 });
  }
  const changes = await page.evaluate(() => window.__changes);
  const out = {
    appliedMs: stat(changes.map((c) => c.applied)),
    panelMs: stat(changes.map((c) => c.panel)),
    nextFrameMs: stat(changes.map((c) => c.frame)),
  };
  console.log(JSON.stringify({ propertyChange: out }));
  if (out.appliedMs.median > PROPERTY_MS) {
    console.log(`FAIL a property change takes a median over ${PROPERTY_MS} ms`);
    process.exitCode = 1;
  }

  // The panel over many items: what selecting them costs.
  const large = await page.evaluate(() => {
    const { viewer, store } = window.__leadframe;
    const ids = viewer.find(JSON.stringify({ kinds: ['track'], limit: 10000 }), '').items.map((i) => i.id);
    return [1, 100, 1000, ids.length].map((n) => {
      const t = performance.now();
      store.select(ids.slice(0, n));
      return { tracks: Math.min(n, ids.length), selectMs: performance.now() - t };
    });
  });
  console.log(JSON.stringify({ selectionWithPanel: large }));
}

// Pasting 1000 items: the fixed set `paste-set.mjs` picks (100 small footprints and 900 tracks
// and vias near the middle of the board) is copied with `copy_items`, as Ctrl+C copies it, and
// the text put on the system clipboard. Ctrl+V then draws the items at the pointer and a click
// drops them, PASTES times at different points. Each paste is timed in the page from the Ctrl+V
// key to the ghost drawn, and from the click to the change set applied, the frame after, and
// the page settled (the end of the main thread's last long task, once QUIET_MS pass without
// one). The ghost and the settled time add up to the paste as a person waits for it, which must
// take a median of PASTE_MS or less.
// The click's figures are split into when the command left, when the change set reached the
// viewer and how long the viewer took to apply it. `server-perf.mjs` (`browser:server-perf`)
// times the server's side of the same paste.
async function paste(page) {
  const PASTES = 5;
  const PASTE_MS = 1000;
  const QUIET_MS = 3000;
  const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
  const stat = (a) => ({ median: q(a, 0.5), p95: q(a, 0.95), samples: a.length });
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.keyboard.press('Home');
  await page.waitForTimeout(300);
  const found = await page.evaluate(() => {
    const { viewer } = window.__leadframe;
    const find = (kinds) => viewer.find(JSON.stringify({ kinds, limit: 10000 }), '').items;
    const footprints = viewer.footprints().map((fp) => ({
      id: fp.id,
      reference: fp.reference,
      position_mm: { x: fp.x, y: fp.y },
    }));
    return { footprints, copper: find(['track', 'via']) };
  });
  const set = pasteSet(found.footprints, found.copper);
  const copied = await page.evaluate(async ({ ids, middle }) => {
    const { viewer, store } = window.__leadframe;
    const result = await store.read({ command: 'copy_items', ids, x: middle.x, y: middle.y });
    await navigator.clipboard.writeText(result.text);
    store.select([]);
    window.__pastes = [];
    // The main thread's long tasks: the frames after a paste can block it well after the frame
    // `requestAnimationFrame` reports, while the GPU process catches up.
    window.__busyUntil = 0;
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) window.__busyUntil = Math.max(window.__busyUntil, e.startTime + e.duration);
    }).observe({ entryTypes: ['longtask'] });
    let start = null;
    let sample = null;
    addEventListener(
      'keydown',
      (e) => {
        if (e.key === 'v' && (e.ctrlKey || e.metaKey)) sample = { pressed: performance.now() };
      },
      true,
    );
    addEventListener(
      'pointerdown',
      () => {
        if (sample?.ghost !== undefined) start = performance.now();
      },
      true,
    );
    const show = viewer.show_ghost.bind(viewer);
    viewer.show_ghost = (...args) => {
      const out = show(...args);
      if (sample) sample.ghost = performance.now() - sample.pressed;
      return out;
    };
    // When the paste command left for the server after the click.
    const send = WebSocket.prototype.send;
    WebSocket.prototype.send = function (data) {
      if (start !== null && sample && typeof data === 'string' && data.includes('"command":"paste"')) {
        sample.sent = performance.now() - start;
      }
      return send.call(this, data);
    };
    // When the change set reached the viewer after the click, and how long the viewer took to
    // apply it: the rest of `applied` is the server's paste and the wait for the main thread.
    const apply = viewer.apply_change_set.bind(viewer);
    viewer.apply_change_set = (text) => {
      const at = performance.now();
      const out = apply(text);
      if (start !== null && sample) sample.apply = { reached: at - start, ms: performance.now() - at };
      return out;
    };
    store.revision.subscribe(() => {
      if (start === null || !sample) return;
      const done = { ghost: sample.ghost, applied: performance.now() - start, sent: sample.sent, ...sample.apply };
      const from = start;
      start = sample = null;
      requestAnimationFrame(() => window.__pastes.push({ ...done, frame: performance.now() - from, from }));
    });
    return result.text;
  }, set);
  const what = { items: set.ids.length, ...described(copied) };
  const box = await page.evaluate(() => {
    const r = document.querySelector('canvas').getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  });
  for (let i = 0; i < PASTES; i++) {
    const x = box.left + box.width * (0.2 + 0.15 * i);
    const y = box.top + box.height * (0.3 + 0.1 * (i % 2));
    await page.mouse.move(x, y);
    await page.keyboard.press('Control+v');
    await page.waitForFunction(() => window.__leadframe.store.mover.moving(), null, { timeout: 60000 });
    await page.mouse.click(x, y);
    await page.waitForFunction((n) => window.__pastes.length > n, i, { timeout: 60000 });
    // Settled: QUIET_MS with no long task. The time to the end of the last one is the paste's.
    await page.waitForFunction((quiet) => performance.now() - window.__busyUntil > quiet, QUIET_MS, {
      timeout: 120000,
      polling: 100,
    });
    await page.evaluate((n) => {
      const p = window.__pastes[n];
      p.settled = Math.max(p.frame, window.__busyUntil - p.from);
    }, i);
  }
  const pastes = await page.evaluate(() => window.__pastes);
  const out = {
    page: { ...page.viewportSize(), scale: await page.evaluate(() => window.devicePixelRatio) },
    ...what,
    ghostMs: stat(pastes.map((p) => p.ghost)),
    appliedMs: stat(pastes.map((p) => p.applied)),
    commandSentMs: stat(pastes.map((p) => p.sent)),
    changeSetReachedMs: stat(pastes.map((p) => p.reached)),
    applyChangeSetMs: stat(pastes.map((p) => p.ms)),
    nextFrameMs: stat(pastes.map((p) => p.frame)),
    settledMs: stat(pastes.map((p) => p.settled)),
    totalMs: stat(pastes.map((p) => p.ghost + p.settled)),
  };
  console.log(JSON.stringify({ paste: out }));
  if (out.totalMs.median > PASTE_MS) {
    console.log(`FAIL pasting ${what.items} items takes a median over ${PASTE_MS} ms`);
    process.exitCode = 1;
  }
}
