// SPDX-License-Identifier: GPL-3.0-or-later
// Checks live editing in a real browser: a drag in one context reaches a second context, and
// the keys work. Exits 1 on a failed check. Start from a freshly started server on a scratch
// copy of the board: it expects revision 0 at first, and it saves.
//
//   node web/scripts/browser/check-drag.mjs [--board pic_programmer.kicad_pcb] [--ref C1] [--webgpu]
import { flags, footprint, launch, openBoard, status } from './lib.mjs';

const f = flags();
const board = f.board ?? 'pic_programmer.kicad_pcb';
const ref = f.ref ?? 'C1';
let failed = false;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failed = true;
};

const browser = await launch({ webgpu: !!f.webgpu });
try {
  const a = await openBoard(browser, board, { webgpu: !!f.webgpu });
  const b = await openBoard(browser, board, { webgpu: !!f.webgpu });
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

  await a.keyboard.press('r');
  await a.waitForTimeout(500);
  check('R turned it on both', (await footprint(a, ref)).angle === (await footprint(b, ref)).angle);
  await a.keyboard.press('r');
  await a.keyboard.press('r');
  await a.waitForTimeout(1500);
  check('quick presses both applied', (await status(a)).rev === 'rev 4', JSON.stringify(await status(a)));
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
