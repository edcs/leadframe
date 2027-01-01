// SPDX-License-Identifier: GPL-3.0-or-later
// The measure tool, the status bar's frames and the local origin, on the pic_programmer demo
// board in WebGL2.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, REF, spot, test, twoPads } from './support';

const readout = (page: Page, name: string) =>
  page.getByRole('region', { name: 'Measurement' }).locator(`dd[data-measure="${name}"]`);

const origin = (page: Page) => page.getByRole('combobox', { name: 'Origin' });

/** The status bar's cursor, as numbers. */
async function cursor(page: Page) {
  const x = (await page.locator('footer .cursor-x').textContent())!.replace('x ', '');
  const y = (await page.locator('footer .cursor-y').textContent())!.replace('y ', '');
  return { x: Number(x), y: Number(y) };
}

test('status_bar_frame_switch', async ({ page, served }) => {
  await openApp(page, served);
  const u = await spot(page, REF);
  await page.mouse.move(u.px, u.py);
  await expect(page.locator('footer .cursor-x')).toBeVisible();
  const onPage = await cursor(page);
  expect(onPage.x).toBeCloseTo(u.x, 1);
  expect(onPage.y).toBeCloseTo(u.y, 1);

  // The drill/place origin is (62.23, 153.67) on this board; Y up flips Y about it.
  await expect(origin(page).locator('option')).toHaveText(['Page', 'Drill/place origin', 'Grid origin']);
  await origin(page).selectOption({ label: 'Drill/place origin' });
  await page.getByRole('checkbox', { name: 'Y up' }).check();
  await expect(page.locator('footer .cursor-x')).toHaveText(`x ${(onPage.x - 62.23).toFixed(3)}`);
  await expect(page.locator('footer .cursor-y')).toHaveText(`y ${(-(onPage.y - 153.67)).toFixed(3)}`);

  // Properties follow the same frame.
  await page.evaluate((ref) => {
    const { store, viewer } = (window as any).__leadframe;
    store.select([viewer.footprints().find((f: any) => f.reference === ref).id]);
  }, REF);
  const posX = page.getByRole('region', { name: 'Properties' }).locator('dd[data-property="Position X"] input');
  await expect(posX).toBeVisible();
  expect(parseFloat(await posX.inputValue())).toBeCloseTo(u.x - 62.23, 4);

  // Space sets the local origin under the pointer; the picker offers it, and the cursor
  // reads from it.
  // A click on the board takes the keys back from the Y up box.
  await page.mouse.click(u.px + 40, u.py + 30);
  await page.keyboard.press('Escape');
  await page.keyboard.press('Space');
  // The press snaps to an anchor near the pointer, so the origin is read back.
  const there = await page.evaluate(() => {
    let o: { x: number; y: number } | null = null;
    (window as any).__leadframe.store.localOrigin.subscribe((v: any) => (o = v))();
    return o!;
  });
  await expect(origin(page).locator('option')).toHaveText([
    'Page',
    'Drill/place origin',
    'Grid origin',
    'Local origin',
  ]);
  await origin(page).selectOption({ label: 'Local origin' });
  // With the pointer on the origin itself, the cursor reads zero (to the pixel).
  const at = await page.evaluate((o) => {
    const s = (window as any).__leadframe.viewer.to_screen(o.x, o.y);
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    return { px: r.left + s[0], py: r.top + s[1] };
  }, there);
  await page.mouse.move(at.px, at.py);
  const zero = await cursor(page);
  expect(Math.abs(zero.x)).toBeLessThan(0.1);
  expect(Math.abs(zero.y)).toBeLessThan(0.1);
  await page.mouse.move(u.px, u.py);
  const back = await cursor(page);
  expect(back.x).toBeCloseTo(onPage.x - there.x, 2);

  // Space while typing in the search box types a space, and leaves the origin alone.
  const search = page.getByRole('searchbox', { name: 'Search the board' });
  await search.click();
  await search.press('Space');
  await expect(search).toHaveValue(' ');
  await page.mouse.move(u.px + 10, u.py + 10);
  await page.mouse.move(u.px, u.py);
  expect((await cursor(page)).x).toBeCloseTo(back.x, 3);
});

test('measure_pad_to_pad_matches_api', async ({ page, served, agent }) => {
  await openApp(page, served);
  const [a, b] = await twoPads(page);
  await page.locator('canvas').hover();
  await page.keyboard.press('Control+Shift+M');
  await expect(page.getByRole('region', { name: 'Measurement' })).toBeVisible();
  await page.mouse.click(a.x, a.y);
  await page.mouse.move(b.x, b.y, { steps: 4 });
  await page.mouse.click(b.x, b.y);
  // The clicks measured and selected nothing.
  await expect(page.getByRole('region', { name: 'Properties' }).locator('h3')).toHaveCount(0);

  const check = async (frame?: object) => {
    const api = await agent.call('measure', { board: BOARD, from: a.id, to: b.id, ...(frame ? { frame } : {}) });
    const d = api.anchors as { dx: number; dy: number; distance: number; angle_deg: number };
    await expect(readout(page, 'dx')).toHaveText(`${d.dx.toFixed(4)} mm`);
    await expect(readout(page, 'dy')).toHaveText(`${d.dy.toFixed(4)} mm`);
    await expect(readout(page, 'Distance')).toHaveText(`${d.distance.toFixed(4)} mm`);
    await expect(readout(page, 'Angle')).toHaveText(`${d.angle_deg.toFixed(2)}°`);
  };
  await check();
  // In another frame the readout follows, as the server's does.
  await origin(page).selectOption({ label: 'Drill/place origin' });
  await page.getByRole('checkbox', { name: 'Y up' }).check();
  await check({ origin: 'aux', y_up: true });
  // A screen reader hears the result.
  await expect(page.getByRole('status').filter({ hasText: 'Measured in' })).toContainText('Distance');

  // Esc leaves the tool; a click selects again.
  await page.locator('canvas').hover();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('region', { name: 'Measurement' })).toHaveCount(0);
  await page.mouse.click(a.x, a.y);
  await expect(page.getByRole('region', { name: 'Properties' }).locator('h3')).toHaveCount(1);
});

test('shift_measure_angle_is_a_multiple_of_45', async ({ page, served }) => {
  await openApp(page, served);
  const [a, b] = await twoPads(page);
  await page.locator('canvas').hover();
  await page.keyboard.press('Control+Shift+M');
  await expect(page.getByRole('region', { name: 'Measurement' })).toBeVisible();
  // Across the board: from one pad to a far, off-axis point, with Shift held.
  await page.mouse.click(a.x, a.y);
  await page.keyboard.down('Shift');
  await page.mouse.move(b.x + 37, b.y + 11, { steps: 4 });
  await page.mouse.click(b.x + 37, b.y + 11);
  await page.keyboard.up('Shift');
  const angle = parseFloat((await readout(page, 'Angle').textContent())!);
  expect(Math.abs(angle) % 45).toBeCloseTo(0, 1);
  // Distance is not the pointer's: the 45 degree line keeps a coordinate's size, not the length.
  const dx = parseFloat((await readout(page, 'dx').textContent())!);
  const dy = parseFloat((await readout(page, 'dy').textContent())!);
  expect(Math.abs(dx) === 0 || Math.abs(dy) === 0 || Math.abs(Math.abs(dx) - Math.abs(dy)) < 1e-3).toBe(true);
});

test('status_bar_shows_both_coordinates', async ({ page, served }) => {
  await openApp(page, served);
  const u = await spot(page, REF);
  await page.mouse.move(u.px, u.py);
  await expect(page.locator('footer .cursor-x')).toBeVisible();
  await expect(page.locator('footer .local-dx')).toHaveCount(0);
  await page.mouse.click(u.px + 40, u.py + 30);
  await page.keyboard.press('Escape');
  await page.keyboard.press('Space');
  await page.mouse.move(u.px + 100, u.py + 60);
  const x = (await cursor(page)).x;
  const dx = parseFloat((await page.locator('footer .local-dx').textContent())!.replace('dx ', ''));
  const dist = parseFloat((await page.locator('footer .local-dist').textContent())!.replace('dist ', ''));
  expect(dx).toBeGreaterThan(0);
  expect(dist).toBeGreaterThan(dx - 0.001);
  expect(x).toBeGreaterThan(0);
});
