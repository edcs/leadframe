// SPDX-License-Identifier: GPL-3.0-or-later
// Checks live editing in a real browser: the lines that follow a drag keep up, a drag in one
// context reaches a second context, and the keys work. Exits 1 on a failed check. Start from a
// freshly started server on a scratch copy of the board: it expects revision 0 at first, and it
// saves.
//
//   node web/scripts/browser/check-drag.mjs [--board pic_programmer.kicad_pcb] [--ref C1]
//     [--lines-ref U3] [--shot drag.png] [--webgpu]
//
// The lines are timed on a drag of `--lines-ref`, or else of a part with pads on the ground net:
// one near the middle of the board with the median pad count of such parts. The time is the viewer's own
// figure for each frame after a move (`ratsnest_ms`): working out the lines, handing them to
// the renderer, and building and uploading them. Its 95th percentile must be LINES_P95_MS or
// less. `--shot` saves a picture of the drag's last frame. The drag ends with Esc, so the board
// is as it was for the checks after it. On a large board each part is zoomed in on first, until
// a press on its anchor drags it.
import { flags, footprint, launch, openBoard, status } from './lib.mjs';

const f = flags();
const board = f.board ?? 'pic_programmer.kicad_pcb';
const ref = f.ref ?? 'C1';
const LINES_UPDATES = 48;
const LINES_P95_MS = 4;
/** How long the quick presses may take to be applied and shown. */
const SETTLED_MS = 30000;
let failed = false;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failed = true;
};

const browser = await launch({ webgpu: !!f.webgpu });
try {
  const a = await openBoard(browser, board, { webgpu: !!f.webgpu });
  const b = await openBoard(browser, board, { webgpu: !!f.webgpu });
  await checkLines(a);
  await zoomTo(a, ref);
  const before = await footprint(a, ref);
  await a.mouse.move(before.px, before.py);
  await a.mouse.down();
  await a.mouse.move(before.px + 40, before.py + 30, { steps: 8 });
  await a.mouse.up();
  await a.waitForTimeout(800);
  const afterA = await footprint(a, ref);
  const afterB = await footprint(b, ref);
  check('the drag moved the footprint', afterA.x !== before.x || afterA.y !== before.y);
  check('the other browser has the same position', afterA.x === afterB.x && afterA.y === afterB.y);
  const sb = await status(b);
  check('the other browser shows rev 1 and a browser origin', sb.rev === 'rev 1' && sb.origin === 'browser', JSON.stringify(sb));

  const unturned = (await footprint(a, ref)).angle;
  await a.keyboard.press('r');
  await a.waitForTimeout(500);
  check('R turned it on both', (await footprint(a, ref)).angle === (await footprint(b, ref)).angle);
  await a.keyboard.press('r');
  await a.keyboard.press('r');
  // This checks that both presses are applied, not how fast: other checks time the board.
  const idle = await settled(a, SETTLED_MS);
  const turned = await footprint(a, ref);
  const sa = await status(a);
  check(
    'quick presses both applied',
    idle && sa.rev === 'rev 4' && turned.angle === normaliseAngle(unturned + 270),
    JSON.stringify({ idle, ...sa, from: unturned, angle: turned.angle }),
  );
  await a.keyboard.press('Control+z');
  await a.waitForTimeout(500);
  check('Ctrl+Z undid on both', (await footprint(a, ref)).angle === (await footprint(b, ref)).angle);
  await a.keyboard.press('Control+s');
  await a.waitForTimeout(500);
  check('Ctrl+S saved', /Saved/.test((await a.textContent('.notice')) ?? ''));
} finally {
  await browser.close();
}
process.exit(failed ? 1 : 0);

/**
 * Waits until the page's store has no command in flight and shows the newest revision a result
 * announced, for at most `ms`. True when it does.
 */
function settled(page, ms) {
  return page.evaluate(async (ms) => {
    const { store } = window.__leadframe;
    const deadline = performance.now() + ms;
    const shown = () => {
      let revision = 0;
      store.revision.subscribe((r) => (revision = r))();
      return revision;
    };
    while (performance.now() < deadline) {
      const tail = store.tail;
      const left = Math.max(0, deadline - performance.now());
      const done = await Promise.race([
        tail.then(() => true),
        new Promise((resolve) => setTimeout(() => resolve(false), left)),
      ]);
      if (!done) return false;
      if (store.tail === tail && shown() >= store.announced) return true;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return false;
  }, ms);
}

/** An angle in degrees in (-180, 180], as the store sends it. */
function normaliseAngle(degrees) {
  let a = ((degrees % 360) + 360) % 360;
  if (a > 180) a -= 360;
  return a;
}

/**
 * Zooms in on a footprint, about its anchor, until a press there drags it: a click on the anchor
 * selects it alone, or, where other items overlap it, it is under the anchor and selected
 * first. On a large board fitted to the view a part may be a few pixels across.
 */
async function zoomTo(page, reference) {
  const picked = await page.evaluate((reference) => {
    const { viewer, store } = window.__leadframe;
    const f = viewer.footprints().find((f) => f.reference === reference);
    for (let k = 0; k < 24; k++) {
      const s = viewer.to_screen(f.x, f.y);
      const pick = viewer.selection_candidates(s[0], s[1]);
      if (pick.items.length === 1) {
        const id = pick.items[0].id;
        if (id === f.id || viewer.describe(id, '').owner === f.id) return true;
      }
      if (k >= 6 && viewer.hits(s[0], s[1]).some((h) => h.id === f.id)) {
        store.select([f.id]);
        return true;
      }
      viewer.zoom_at(s[0], s[1], 1.5);
    }
    return false;
  }, reference);
  await page.evaluate(() => window.__leadframe.store.invalidate());
  await page.waitForTimeout(300);
  return picked;
}

/** Times the lines during a drag of a part with ground pads, then abandons the drag. */
async function checkLines(page) {
  await page.keyboard.press('Home');
  await page.waitForTimeout(300);
  const target = await page.evaluate((wanted) => {
    const viewer = window.__leadframe.viewer;
    const r = document.querySelector('canvas').getBoundingClientRect();
    const mid = { x: r.width / 2, y: r.height / 2 };
    // The ground net: GND itself, or the name with GND in it that has the most pads.
    const nets = viewer.nets_matching('GND').nets;
    const ground = nets.find((n) => n.name === 'GND') ?? [...nets].sort((x, y) => y.pads - x.pads)[0];
    if (!ground) return { error: 'the board has no ground net' };
    const groundPads = new Map();
    for (const padRef of viewer.nets(ground.name).nets[0].pad_refs) {
      const reference = padRef.slice(0, padRef.lastIndexOf('.'));
      groundPads.set(reference, (groundPads.get(reference) ?? 0) + 1);
    }
    const parts = viewer.footprints().filter((f) => (wanted ? f.reference === wanted : groundPads.has(f.reference)));
    if (parts.length === 0) return { error: wanted ? `no part ${wanted}` : `no part on ${ground.name}` };
    const counts = parts.map((f) => f.pad_count).sort((a, b) => a - b);
    const medianPads = counts[Math.floor(counts.length / 2)];
    const part = parts
      .map((f) => {
        const s = viewer.to_screen(f.x, f.y);
        return { f, d: Math.hypot(s[0] - mid.x, s[1] - mid.y) };
      })
      .sort((x, y) => x.d - y.d)
      .slice(0, 300)
      .sort((x, y) => Math.abs(x.f.pad_count - medianPads) - Math.abs(y.f.pad_count - medianPads) || x.d - y.d)[0].f;
    return {
      reference: part.reference,
      pads: part.pad_count,
      groundPads: groundPads.get(part.reference) ?? 0,
      net: ground.name,
    };
  }, f['lines-ref'] ?? null);
  if (target.error) {
    check('a part with ground pads to drag', false, target.error);
    return;
  }
  if (!(await zoomTo(page, target.reference))) {
    check('a part with ground pads to drag', false, `no point selects ${target.reference}`);
    return;
  }
  const at = await footprint(page, target.reference);
  await page.evaluate(() => {
    const viewer = window.__leadframe.viewer;
    window.__lines = [];
    window.__previewCalls = [];
    window.__updated = false;
    const render = viewer.render.bind(viewer);
    viewer.render = (...args) => {
      const t = performance.now();
      const out = render(...args);
      if (window.__updated) {
        window.__lines.push({ frame: performance.now() - t, lines: viewer.ratsnest_ms() });
      }
      window.__updated = false;
      return out;
    };
    const preview = viewer.preview_items.bind(viewer);
    viewer.preview_items = (...args) => {
      const t = performance.now();
      const out = preview(...args);
      window.__previewCalls.push(performance.now() - t);
      window.__updated = true;
      return out;
    };
  });
  const nextFrame = () => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => done())));
  await page.mouse.move(at.px, at.py);
  await page.mouse.down();
  for (let i = 1; i <= LINES_UPDATES; i++) {
    await page.mouse.move(at.px + i * 2, at.py + i);
    await nextFrame();
  }
  const out = await page.evaluate(() => ({ frames: window.__lines, moves: window.__previewCalls }));
  if (f.shot) await page.screenshot({ path: f.shot });
  await page.keyboard.press('Escape');
  await page.mouse.up();
  await nextFrame();
  // Back to the whole board, and the viewer's own calls.
  await page.evaluate(() => {
    const viewer = window.__leadframe.viewer;
    delete viewer.render;
    delete viewer.preview_items;
  });
  await page.keyboard.press('Home');
  await page.waitForTimeout(300);
  const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
  const stat = (a) => ({ median: q(a, 0.5), p95: q(a, 0.95), samples: a.length });
  const lines = stat(out.frames.map((x) => x.lines));
  console.log(
    JSON.stringify({
      linesDrag: target.reference,
      pads: target.pads,
      groundNet: target.net,
      groundPads: target.groundPads,
      linesMs: lines,
      frameAfterUpdateMs: stat(out.frames.map((x) => x.frame)),
      previewItemsMs: stat(out.moves),
    }),
  );
  check('the drag was timed', lines.samples > 0, `${lines.samples} frames`);
  check(`the lines take ${LINES_P95_MS} ms or less at p95`, lines.p95 <= LINES_P95_MS, `${lines.p95?.toFixed(2)} ms`);
  // Esc commits nothing.
  check('Esc left the board unchanged', (await status(page)).rev === 'rev 0', JSON.stringify(await status(page)));
}
