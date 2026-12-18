// SPDX-License-Identifier: GPL-3.0-or-later
// The ratsnest in the browser, on a small board with two missing connections: net A from R1 to
// R2, and net B from R2 to R3, whose pads are on B.Cu.
import type { Page } from '@playwright/test';

import { expect, openApp, revText, test } from './support';

const BOARD = 'ratsnest.kicad_pcb';

test.use({ fixture: 'ratsnest' });

const panel = (page: Page) => page.getByRole('region', { name: 'View options' });
const mode = (page: Page) => panel(page).getByRole('combobox', { name: 'Ratsnest' });
const localTool = (page: Page) => panel(page).getByRole('button', { name: 'Local ratsnest' });

/** Two animation frames, so what was just changed is drawn. */
const drawn = (page: Page) =>
  page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

/** The page pixel of a board point, in mm. */
function at(page: Page, x: number, y: number) {
  return page.evaluate(
    ([x, y]) => {
      const s = (window as any).__leadframe.viewer.to_screen(x, y);
      const r = document.querySelector('canvas')!.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      return { x: r.left + s[0] / dpr, y: r.top + s[1] / dpr };
    },
    [x, y],
  );
}

/** The middle of each line: net A's from R1.2 to R2.1, and net B's from R2.2 to R3.1. */
const MID_A = { x: 110, y: 100 };
const MID_B = { x: 130, y: 106 };

/** A small square of the picture round a board point, as bytes. */
async function around(page: Page, p: { x: number; y: number }) {
  const c = await at(page, p.x, p.y);
  return page.screenshot({ clip: { x: c.x - 8, y: c.y - 8, width: 16, height: 16 } });
}

/** The squares round both lines' middles, and the whole picture. */
async function pictures(page: Page) {
  // The pointer off the board, so nothing it points at is drawn.
  await page.mouse.move(0, 0);
  await drawn(page);
  return {
    a: await around(page, MID_A),
    b: await around(page, MID_B),
    all: await page.locator('canvas').screenshot(),
  };
}

async function open(page: Page, served: { url: string; project: string }) {
  await openApp(page, served, BOARD);
  await expect(mode(page)).toHaveValue('all');
}

test('the ratsnest shows, and each mode changes the picture', async ({ page, served }) => {
  await open(page, served);
  const all = await pictures(page);

  await mode(page).selectOption({ label: 'Off' });
  const off = await pictures(page);
  expect(off.a.equals(all.a)).toBe(false);
  expect(off.b.equals(all.b)).toBe(false);

  // With B.Cu hidden, all layers still shows net B's line to R3's hidden pad; visible layers
  // doesn't.
  await mode(page).selectOption({ label: 'All layers' });
  await page.evaluate(() => (window as any).__leadframe.store.setLayerVisible('B.Cu', false));
  const hiddenAll = await pictures(page);
  expect(hiddenAll.a.equals(all.a)).toBe(true);
  expect(hiddenAll.b.equals(all.b)).toBe(true);
  await mode(page).selectOption({ label: 'Visible layers' });
  const visible = await pictures(page);
  expect(visible.a.equals(all.a)).toBe(true);
  expect(visible.b.equals(off.b)).toBe(true);
  await page.evaluate(() => (window as any).__leadframe.store.setLayerVisible('B.Cu', true));

  // Curved lines bow away from the straight line's middle.
  await mode(page).selectOption({ label: 'All layers' });
  expect((await pictures(page)).all.equals(all.all)).toBe(true);
  await panel(page).getByRole('checkbox', { name: 'Curved lines' }).check();
  const curved = await pictures(page);
  expect(curved.a.equals(all.a)).toBe(false);
  await panel(page).getByRole('checkbox', { name: 'Curved lines' }).uncheck();

  // Kept per browser.
  await mode(page).selectOption({ label: 'Off' });
  await page.reload();
  await page.waitForFunction(() => (window as any).__leadframe?.viewer.footprints().length > 0);
  await expect(mode(page)).toHaveValue('none');
  expect((await pictures(page)).a.equals(off.a)).toBe(true);
});

test('dragging a part moves its line, and Esc puts it back', async ({ page, served }) => {
  await open(page, served);
  const before = await pictures(page);
  // Where the line from R1's pad, 10 mm lower, to R2 crosses, the board is bare.
  const MOVED = { x: 110, y: 105 };
  const bare = await around(page, MOVED);
  // A press between R1's pads, on the footprint alone, drags it.
  const from = await at(page, 100, 100);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  const to = await at(page, 100, 110);
  await page.mouse.move(from.x, (from.y + to.y) / 2, { steps: 4 });
  await page.mouse.move(to.x, to.y, { steps: 4 });
  await drawn(page);
  // The line leaves the middle of where it was for where the pad is now.
  expect((await around(page, MID_A)).equals(before.a)).toBe(false);
  expect((await around(page, MOVED)).equals(bare)).toBe(false);
  expect((await page.locator('canvas').screenshot()).equals(before.all)).toBe(false);
  await page.keyboard.press('Escape');
  await page.mouse.up();
  const after = await pictures(page);
  expect(after.all.equals(before.all)).toBe(true);
  await expect(revText(page)).toHaveText('rev 0');
});

test("the local tool hides one part's lines", async ({ page, served }) => {
  await open(page, served);
  const before = await pictures(page);
  await localTool(page).click();
  await expect(localTool(page)).toHaveAttribute('aria-pressed', 'true');
  // A click on R1's pad 2 switches its line, net A's, off; R2's other line stays.
  const pad = await at(page, 101.5, 100);
  await page.mouse.click(pad.x, pad.y);
  const local = await pictures(page);
  expect(local.a.equals(before.a)).toBe(false);
  expect(local.b.equals(before.b)).toBe(true);
  // Nothing was selected.
  await expect(page.getByRole('region', { name: 'Properties' })).not.toContainText('R1');
  // A click on R3's body switches its footprint's pads: net B's line goes too.
  const r3 = await at(page, 140, 112);
  await page.mouse.click(r3.x, r3.y);
  const both = await pictures(page);
  expect(both.b.equals(before.b)).toBe(false);
  // Leaving the tool puts every pad back.
  await localTool(page).click();
  await expect(localTool(page)).toHaveAttribute('aria-pressed', 'false');
  expect((await pictures(page)).all.equals(before.all)).toBe(true);

  // With the ratsnest off, the tool shows a part's lines instead.
  await mode(page).selectOption({ label: 'Off' });
  const off = await pictures(page);
  await localTool(page).click();
  await page.mouse.click(pad.x, pad.y);
  const shown = await pictures(page);
  expect(shown.a.equals(off.a)).toBe(false);
  expect(shown.b.equals(off.b)).toBe(true);
  // Esc leaves the tool, and the lines go again.
  await page.keyboard.press('Escape');
  await expect(localTool(page)).toHaveAttribute('aria-pressed', 'false');
  expect((await pictures(page)).all.equals(off.all)).toBe(true);
});
