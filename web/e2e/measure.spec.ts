// SPDX-License-Identifier: GPL-3.0-or-later
// The measure tool, the status bar's frames and the local origin, on the pic_programmer demo
// board in WebGL2.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, REF, spot, test } from './support';

/** Two pads on different footprints whose centres a click on them snaps to, with the page
 * point to click. */
function twoPads(page: Page) {
  return page.evaluate(() => {
    const { viewer } = (window as any).__leadframe;
    const canvas = document.querySelector('canvas')!;
    const r = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const found: { id: string; owner: string; x: number; y: number }[] = [];
    for (const item of viewer.find(JSON.stringify({ kinds: ['pad'], limit: 2000 }), '').items) {
      const p = item.position_mm;
      const [px, py] = viewer.to_screen(p.x, p.y);
      if (px < 20 || py < 20 || px > canvas.width - 20 || py > canvas.height - 20) continue;
      const s = viewer.snap(px, py, 25 * dpr);
      if (!s || Math.abs(s.x - p.x) > 1e-6 || Math.abs(s.y - p.y) > 1e-6) continue;
      if (found.some((f) => f.owner === item.owner)) continue;
      found.push({ id: item.id, owner: item.owner, x: r.left + px / dpr, y: r.top + py / dpr });
      if (found.length === 2) return found;
    }
    throw new Error('no two pads to measure between');
  });
}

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
    store.select(viewer.footprints().find((f: any) => f.reference === ref).id);
  }, REF);
  const posX = page.getByRole('region', { name: 'Properties' }).locator('dd[data-property="Position X"]');
  await expect(posX).toBeVisible();
  expect(parseFloat((await posX.textContent())!)).toBeCloseTo(u.x - 62.23, 4);

  // Space sets the local origin under the pointer; the picker offers it, and the cursor
  // there reads zero.
  // A click on the board takes the keys back from the Y up box.
  await page.mouse.click(u.px + 40, u.py + 30);
  await page.keyboard.press('Escape');
  const there = await cursor(page);
  await page.keyboard.press('Space');
  await expect(origin(page).locator('option')).toHaveText([
    'Page',
    'Drill/place origin',
    'Grid origin',
    'Local origin',
  ]);
  await origin(page).selectOption({ label: 'Local origin' });
  await expect(page.locator('footer .cursor-x')).toHaveText(/^x -?0\.000$/);
  await expect(page.locator('footer .cursor-y')).toHaveText(/^y -?0\.000$/);
  await page.mouse.move(u.px, u.py);
  const back = await cursor(page);
  expect(back.x).toBeCloseTo(onPage.x - 62.23 - there.x, 2);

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
