// SPDX-License-Identifier: GPL-3.0-or-later
// The view options and the layer presets, on the pic_programmer demo board in WebGL2.
import type { Page } from '@playwright/test';

import { expect, openApp, REF, spot, test } from './support';

// The demo board names its copper layers for the user.
const FRONT = 'top_layer';
const BACK = 'bottom_layer';

const panel = (page: Page) => page.getByRole('region', { name: 'View options' });

/** The picture, as bytes. */
async function shot(page: Page) {
  // Let the animation frame draw what was just changed.
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  return page.locator('canvas').screenshot();
}

const layerState = (page: Page, name: string) =>
  page.evaluate(
    (name) => (window as any).__leadframe.viewer.layers().find((l: any) => l.name === name)?.visible,
    name,
  );

test('zone_outline_mode', async ({ page, served }) => {
  await openApp(page, served);
  const filled = await shot(page);
  await panel(page).getByRole('radio', { name: 'Outline' }).check();
  const outline = await shot(page);
  expect(outline.equals(filled)).toBe(false);
  await panel(page).getByRole('radio', { name: 'Filled' }).check();
  expect((await shot(page)).equals(filled)).toBe(true);
  // Kept per browser: a reload comes back as it was left.
  await panel(page).getByRole('radio', { name: 'Hidden' }).check();
  await page.reload();
  await page.waitForFunction(() => (window as any).__leadframe?.viewer.footprints().length > 0);
  await expect(panel(page).getByRole('radio', { name: 'Hidden' })).toBeChecked();
});

test('high_contrast_toggle', async ({ page, served }) => {
  await openApp(page, served);
  await panel(page).getByRole('combobox', { name: 'Active layer' }).selectOption(BACK);
  const normal = await shot(page);
  await page.keyboard.press('Control+h');
  await expect(panel(page).getByRole('checkbox', { name: /High contrast/ })).toBeChecked();
  const dimmed = await shot(page);
  expect(dimmed.equals(normal)).toBe(false);
  await page.keyboard.press('Control+h');
  await expect(panel(page).getByRole('checkbox', { name: /High contrast/ })).not.toBeChecked();
  expect((await shot(page)).equals(normal)).toBe(true);
});

test('back_view_mirrors', async ({ page, served }) => {
  await openApp(page, served);
  const front = await spot(page, REF);
  await panel(page).getByRole('checkbox', { name: 'Back view' }).check();
  const back = await spot(page, REF);
  // The board is mirrored about the view's centre, and not otherwise moved.
  const mid = await page.evaluate(() => {
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    return r.left + r.width / 2;
  });
  expect(back.py).toBeCloseTo(front.py, 0);
  expect(back.px - mid).toBeCloseTo(-(front.px - mid), 0);
  // A click on the footprint in the mirrored view still finds it, and the status bar follows.
  await page.mouse.click(back.px, back.py);
  await expect(page.getByRole('region', { name: 'Properties' })).toContainText(REF);
  await page.mouse.move(back.px, back.py);
  const x = Number((await page.locator('footer .cursor-x').textContent())!.replace('x ', ''));
  expect(x).toBeCloseTo(back.x, 1);
  // A drag to the right on the screen moves the footprint left on the board.
  const before = back.x;
  await page.mouse.move(back.px, back.py);
  await page.mouse.down();
  await page.mouse.move(back.px + 40, back.py, { steps: 4 });
  await page.mouse.up();
  await expect
    .poll(async () => (await spot(page, REF)).x, { timeout: 5000 })
    .toBeLessThan(before - 1);
});

test('preset_front_hides_back_layers', async ({ page, served }) => {
  await openApp(page, served);
  expect(await layerState(page, BACK)).toBe(true);
  await panel(page).getByRole('combobox', { name: 'Layer preset' }).selectOption('Front layers');
  await expect.poll(() => layerState(page, BACK)).toBe(false);
  expect(await layerState(page, FRONT)).toBe(true);
  await expect(page.getByRole('checkbox', { name: BACK })).not.toBeChecked();
  await expect(panel(page).getByRole('checkbox', { name: 'Back view' })).not.toBeChecked();
  // The back preset also turns the board over.
  await panel(page).getByRole('combobox', { name: 'Layer preset' }).selectOption('Back layers');
  await expect(panel(page).getByRole('checkbox', { name: 'Back view' })).toBeChecked();
  expect(await layerState(page, FRONT)).toBe(false);
  expect(await layerState(page, BACK)).toBe(true);
  await panel(page).getByRole('combobox', { name: 'Layer preset' }).selectOption('All layers');
  await expect.poll(() => layerState(page, FRONT)).toBe(true);
});

test('netnames_toggle', async ({ page, served }) => {
  await openApp(page, served);
  const names = panel(page).getByRole('checkbox', { name: 'Pad numbers and net names' });
  await expect(names).toBeChecked();
  expect(await layerState(page, 'Pad net names')).toBe(true);
  await names.uncheck();
  await expect.poll(() => layerState(page, 'Pad net names')).toBe(false);
  await panel(page).getByRole('checkbox', { name: 'Via net names' }).uncheck();
  await panel(page).getByRole('checkbox', { name: 'Track net names' }).uncheck();
  await expect.poll(() => layerState(page, 'Track net names')).toBe(false);
  await page.reload();
  await page.waitForFunction(() => (window as any).__leadframe?.viewer.footprints().length > 0);
  await expect(panel(page).getByRole('checkbox', { name: 'Pad numbers and net names' })).not.toBeChecked();
  expect(await layerState(page, 'Pad net names')).toBe(false);
});
