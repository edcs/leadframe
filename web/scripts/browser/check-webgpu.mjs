// SPDX-License-Identifier: GPL-3.0-or-later
// Checks the WebGPU renderer against WebGL2 in a real browser, and fails if WebGPU falls short.
//
//   node web/scripts/browser/check-webgpu.mjs --board demo.kicad_pcb [--large big.kicad_pcb] [--headed] [--enforce]
//
// For each renderer it opens `--board` and checks that the canvas uses that renderer's context
// (and, for WebGPU, a hardware adapter rather than a fallback); that the picture matches the
// other renderer's; and that dragging a footprint and undoing works. With `--large` it also
// times pan and zoom on that board, then a wheel-zoom sweep (the run fails on a frame gap over
// 33 ms only with --enforce). It moves a footprint and undoes the move, so the board is
// left unsaved. CI can't run it: Chrome on Linux has no WebGPU, and headless Chromium's software
// adapter draws a blank canvas. On a Mac, point LEADFRAME_CHROMIUM at Chrome and pass --headed.
import { flags, footprint, launch, openBoard } from './lib.mjs';

const f = flags();
if (!f.board) {
  console.error('usage: check-webgpu.mjs --board <name.kicad_pcb> [--large <name>] [--ref C1] [--headed] [--enforce]');
  process.exit(2);
}
// The wheel-zoom sweep on the large board; the points are fractions of the canvas.
const SWEEP = { notches: 60, deltaY: 100, intervalMs: 40, points: [[0.45, 0.5], [0.6, 0.35]] };
const REFERENCE = typeof f.ref === 'string' ? f.ref : null;
// The share of pixels allowed to differ noticeably between the renderers' pictures.
const MAX_DIFFERENCE = 0.001;

// Runs in the page before the app: records the canvas contexts it asks for, and the WebGPU
// adapter and device it gets.
function watchGpu() {
  const p = { contexts: [], adapter: null, device: false, lost: null };
  window.__gpuProbe = p;
  const getContext = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (type, ...rest) {
    p.contexts.push(type);
    return getContext.call(this, type, ...rest);
  };
  if (!navigator.gpu) return;
  const requestAdapter = GPU.prototype.requestAdapter;
  GPU.prototype.requestAdapter = async function (...args) {
    const adapter = await requestAdapter.apply(this, args);
    if (!adapter) return adapter;
    const info = adapter.info ?? {};
    p.adapter = {
      vendor: info.vendor,
      architecture: info.architecture,
      fallback: info.isFallbackAdapter ?? adapter.isFallbackAdapter ?? false,
    };
    const requestDevice = adapter.requestDevice;
    adapter.requestDevice = async function (...a) {
      const device = await requestDevice.apply(this, a);
      p.device = true;
      device.lost.then((l) => (p.lost = l.message || l.reason || 'lost'));
      return device;
    };
    return adapter;
  };
}

// Sends zoom, then pan, once per animation frame, and records the gaps between frames.
function timePanAndZoom() {
  return new Promise((resolve) => {
    const canvas = document.querySelector('canvas');
    const r = canvas.getBoundingClientRect();
    const cx = r.left + r.width / 2;
    const cy = r.top + r.height / 2;
    const FRAMES = 180;
    const gaps = {};
    const run = (name, step, done) => {
      const out = [];
      let last = 0;
      let i = 0;
      const tick = (t) => {
        if (last) out.push(t - last);
        last = t;
        if (i === FRAMES) {
          gaps[name] = out;
          done();
          return;
        }
        step(i++);
        requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    };
    // The middle button pans.
    const pointer = (type, x, y, buttons) =>
      canvas.dispatchEvent(
        new PointerEvent(type, {
          pointerId: 1,
          pointerType: 'mouse',
          isPrimary: true,
          bubbles: true,
          cancelable: true,
          clientX: x,
          clientY: y,
          button: type === 'pointermove' ? -1 : 1,
          buttons,
        }),
      );
    const zoom = (i) =>
      canvas.dispatchEvent(
        new WheelEvent('wheel', {
          clientX: cx,
          clientY: cy,
          deltaY: Math.floor(i / 30) % 2 ? 60 : -60,
          bubbles: true,
          cancelable: true,
        }),
      );
    run('zoom', zoom, () => {
      pointer('pointerdown', cx, cy, 4);
      const pan = (i) => {
        const a = (i / 60) * Math.PI * 2;
        pointer('pointermove', cx + 200 * Math.cos(a), cy + 120 * Math.sin(a), 4);
      };
      run('pan', pan, () => {
        pointer('pointerup', cx, cy, 0);
        resolve(gaps);
      });
    });
  });
}

function summary(gaps) {
  const s = [...gaps].sort((a, b) => a - b);
  const q = (p) => s[Math.min(s.length - 1, Math.floor(p * s.length))];
  const ms = (x) => Math.round(x * 10) / 10;
  return { medianMs: ms(q(0.5)), p95Ms: ms(q(0.95)), maxMs: ms(s.at(-1)), over20Ms: s.filter((g) => g > 20).length };
}

// The share of pixels that differ noticeably between two PNGs, decoded in the browser.
async function difference(page, a, b) {
  return page.evaluate(
    async ([a, b]) => {
      const pixels = async (base64) => {
        const blob = await (await fetch(`data:image/png;base64,${base64}`)).blob();
        const bitmap = await createImageBitmap(blob);
        const c = new OffscreenCanvas(bitmap.width, bitmap.height);
        const g = c.getContext('2d');
        g.drawImage(bitmap, 0, 0);
        return g.getImageData(0, 0, bitmap.width, bitmap.height);
      };
      const x = await pixels(a);
      const y = await pixels(b);
      if (x.width !== y.width || x.height !== y.height) return 1;
      let n = 0;
      for (let i = 0; i < x.data.length; i += 4) {
        const d =
          Math.abs(x.data[i] - y.data[i]) +
          Math.abs(x.data[i + 1] - y.data[i + 1]) +
          Math.abs(x.data[i + 2] - y.data[i + 2]);
        if (d > 48) n++;
      }
      return n / (x.width * x.height);
    },
    [a.toString('base64'), b.toString('base64')],
  );
}

const rev = async (page) => Number((await page.locator('footer .rev').textContent()).replace('rev ', ''));
const waitRev = (page, n) =>
  page.waitForFunction((t) => document.querySelector('footer .rev')?.textContent === t, `rev ${n}`, {
    timeout: 15000,
  });

const failures = [];
// Sweep results that miss the target: they fail the run only under --enforce.
const overruns = [];
const report = {};
const pictures = {};
const browser = await launch({ webgpu: true, headed: !!f.headed });
try {
  report.browser = browser.version();
  for (const renderer of ['webgl2', 'webgpu']) {
    const webgpu = renderer === 'webgpu';
    const log = [];
    const out = (report[renderer] = {});
    const page = await openBoard(browser, f.board, { webgpu, init: watchGpu, log });
    await page.waitForTimeout(1500);
    const probe = await page.evaluate(() => window.__gpuProbe);
    out.contexts = probe.contexts;
    if (webgpu) out.adapter = probe.adapter;
    if (!probe.contexts.includes(renderer)) failures.push(`${renderer}: the canvas asked for ${probe.contexts.join(', ') || 'nothing'}`);
    if (webgpu && (!probe.adapter || probe.adapter.fallback)) failures.push('webgpu: no hardware adapter');
    if (webgpu && !probe.device) failures.push('webgpu: no device');
    pictures[renderer] = await page.locator('canvas').screenshot();

    // Drag a footprint, then undo.
    const reference =
      REFERENCE ?? (await page.evaluate(() => window.__leadframe.viewer.footprints()[0].reference));
    const before = await footprint(page, reference);
    const start = await rev(page);
    await page.mouse.move(before.px, before.py);
    await page.mouse.down();
    await page.mouse.move(before.px + 40, before.py + 30, { steps: 8 });
    await page.mouse.up();
    await waitRev(page, start + 1);
    const moved = await footprint(page, reference);
    await page.keyboard.press('Control+z');
    await waitRev(page, start + 2);
    const undone = await footprint(page, reference);
    out.drag = {
      reference,
      movedMm: Math.round(Math.hypot(moved.x - before.x, moved.y - before.y) * 1000) / 1000,
      undoErrorMm: Math.hypot(undone.x - before.x, undone.y - before.y),
    };
    if (out.drag.movedMm === 0) failures.push(`${renderer}: the drag didn't move ${reference}`);
    if (out.drag.undoErrorMm > 1e-6) failures.push(`${renderer}: undo didn't put ${reference} back`);
    const lost = await page.evaluate(() => window.__gpuProbe.lost);
    if (lost) failures.push(`${renderer}: device lost: ${lost}`);
    await page.context().close();

    // Pan and zoom timing on the large board, at a Retina display's scale.
    if (typeof f.large === 'string') {
      const big = await openBoard(browser, f.large, { webgpu, init: watchGpu, log, deviceScaleFactor: 2 });
      await big.waitForTimeout(2000);
      const gaps = await big.evaluate(timePanAndZoom);
      out.large = { zoom: summary(gaps.zoom), pan: summary(gaps.pan) };
      // The wheel sweep, with the viewer's own timings.
      out.large.sweep = await big.evaluate((opts) => window.__leadframe.zoomSweep(opts), SWEEP);
      const hasStep = await big.evaluate(() => typeof window.__leadframe.viewer.step === 'function');
      if (hasStep && !out.large.sweep.stepMeasured) {
        out.large.sweep.warning = 'viewer.step exists but the sweep never saw it called: stepMaxMs and settleMs are not measurements';
        console.error(`WARNING: ${renderer}: ${out.large.sweep.warning}`);
        overruns.push(`${renderer}: step was not measured`);
      }
      if (out.large.sweep.over33 > 0) overruns.push(`${renderer}: ${out.large.sweep.over33} frame gaps over 33 ms in the zoom sweep`);
      await big.context().close();
    }
    out.errors = log;
    if (log.length) failures.push(`${renderer}: ${log.length} console or page errors`);
  }
  const page = await browser.newPage();
  report.pictureDifference = await difference(page, pictures.webgl2, pictures.webgpu);
  if (report.pictureDifference > MAX_DIFFERENCE) {
    failures.push(`the pictures differ in ${(report.pictureDifference * 100).toFixed(2)}% of pixels`);
  }
} finally {
  await browser.close();
}
console.log(JSON.stringify(report, null, 2));
if (overruns.length) {
  if (f.enforce) failures.push(...overruns);
  else console.error(`NOTE (not enforced)\n- ${overruns.join('\n- ')}`);
}
if (failures.length) {
  console.error(`FAIL\n- ${failures.join('\n- ')}`);
  process.exit(1);
}
console.log('PASS');
