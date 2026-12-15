// SPDX-License-Identifier: GPL-3.0-or-later
// Regenerates the README's hero screenshot from a demo board.
//
//   cp vendor/kicad/demos/pic_programmer/pic_programmer.kicad_* target/tmp/demo/
//   leadframe serve target/tmp/demo &
//   node web/scripts/browser/hero.mjs [--board pic_programmer.kicad_pcb] [--select U3] [--out .github/assets/hero.png]
import { flags, launch, openBoard } from './lib.mjs';

const f = flags();
const browser = await launch();
try {
  const page = await openBoard(browser, f.board ?? 'pic_programmer.kicad_pcb');
  await page.evaluate((ref) => {
    const { store, viewer } = window.__leadframe;
    const fp = viewer.footprints().find((x) => x.reference === ref);
    if (fp) store.select(fp.id);
  }, f.select ?? 'U3');
  await page.waitForTimeout(1500);
  await page.screenshot({ path: f.out ?? '.github/assets/hero.png' });
} finally {
  await browser.close();
}
