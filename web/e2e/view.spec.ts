// SPDX-License-Identifier: GPL-3.0-or-later
// The view options and the layer presets, on the pic_programmer demo board in WebGL2.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, REF, spot, test, twoPads } from './support';

// The demo board names its copper layers for the user.
const FRONT = 'top_layer';
const BACK = 'bottom_layer';

const panel = (page: Page) => page.getByRole('region', { name: 'View options' });
const preset = (page: Page, name: string) => panel(page).getByRole('button', { name });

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
  const contrast = panel(page).getByRole('combobox', { name: 'High contrast' });
  const normal = await shot(page);
  // H cycles normal, dimmed, hidden and back to normal.
  await page.keyboard.press('Control+h');
  await expect(contrast).toHaveValue('dimmed');
  const dimmed = await shot(page);
  expect(dimmed.equals(normal)).toBe(false);
  await page.keyboard.press('Control+h');
  await expect(contrast).toHaveValue('hidden');
  const hidden = await shot(page);
  expect(hidden.equals(normal)).toBe(false);
  expect(hidden.equals(dimmed)).toBe(false);
  await page.keyboard.press('Control+h');
  await expect(contrast).toHaveValue('normal');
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
  await preset(page, 'Front layers').click();
  await expect.poll(() => layerState(page, BACK)).toBe(false);
  expect(await layerState(page, FRONT)).toBe(true);
  await expect(page.getByRole('checkbox', { name: BACK })).not.toBeChecked();
  await expect(panel(page).getByRole('checkbox', { name: 'Back view' })).not.toBeChecked();
  // The back preset also turns the board over.
  await preset(page, 'Back layers').click();
  await expect(panel(page).getByRole('checkbox', { name: 'Back view' })).toBeChecked();
  expect(await layerState(page, FRONT)).toBe(false);
  expect(await layerState(page, BACK)).toBe(true);
  await preset(page, 'All layers').click();
  await expect.poll(() => layerState(page, FRONT)).toBe(true);
});

test('preset_front_assembly_hides_copper', async ({ page, served }) => {
  await openApp(page, served);
  const all = await shot(page);
  await preset(page, 'Front assembly view').click();
  await expect.poll(() => layerState(page, FRONT)).toBe(false);
  expect(await layerState(page, BACK)).toBe(false);
  await expect(panel(page).getByRole('checkbox', { name: 'Back view' })).not.toBeChecked();
  // KiCad makes the front silkscreen the active layer.
  await expect(panel(page).getByRole('combobox', { name: 'Active layer' })).toHaveValue('F.Silkscreen');
  expect((await shot(page)).equals(all)).toBe(false);
  await preset(page, 'Back assembly view').click();
  await expect(panel(page).getByRole('checkbox', { name: 'Back view' })).toBeChecked();
  await preset(page, 'No layers').click();
  expect(await layerState(page, 'F.Silkscreen')).toBe(false);
  await preset(page, 'All layers').click();
  await expect.poll(() => layerState(page, FRONT)).toBe(true);
});

test('netnames_toggle', async ({ page, served }) => {
  await openApp(page, served);
  const numbers = panel(page).getByRole('checkbox', { name: 'Pad numbers' });
  const names = panel(page).getByRole('combobox', { name: 'Net names' });
  await expect(numbers).toBeChecked();
  await expect(names).toHaveValue('both');
  // Pad numbers and net names are separate switches.
  await numbers.uncheck();
  await expect.poll(() => layerState(page, 'Pad numbers')).toBe(false);
  expect(await layerState(page, 'Pad net names')).toBe(true);
  await names.selectOption('tracks');
  await expect.poll(() => layerState(page, 'Pad net names')).toBe(false);
  expect(await layerState(page, 'Track net names')).toBe(true);
  expect(await layerState(page, 'Via net names')).toBe(true);
  await names.selectOption('off');
  await expect.poll(() => layerState(page, 'Track net names')).toBe(false);
  expect(await layerState(page, 'Via net names')).toBe(false);
  // The net-name rows are not in the layer list as well.
  await expect(page.getByRole('region', { name: 'Layers' }).getByText('Pad net names')).toHaveCount(0);
  await page.reload();
  await page.waitForFunction(() => (window as any).__leadframe?.viewer.footprints().length > 0);
  await expect(panel(page).getByRole('checkbox', { name: 'Pad numbers' })).not.toBeChecked();
  await expect(panel(page).getByRole('combobox', { name: 'Net names' })).toHaveValue('off');
  expect(await layerState(page, 'Pad numbers')).toBe(false);
});

test('pad_numbers_draw_apart_from_net_names', async ({ page, served }) => {
  await openApp(page, served);
  // Zoom in on a pad until its text shows.
  const [pad] = await twoPads(page);
  await page.evaluate(
    ([x, y]) => {
      const { viewer, store } = (window as any).__leadframe;
      const r = document.querySelector('canvas')!.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      for (let i = 0; i < 12; i++) viewer.zoom_at((x - r.left) * dpr, (y - r.top) * dpr, 1.4);
      store.invalidate();
    },
    [pad.x, pad.y],
  );
  const both = await shot(page);
  await panel(page).getByRole('checkbox', { name: 'Pad numbers' }).uncheck();
  const noNumbers = await shot(page);
  expect(noNumbers.equals(both)).toBe(false);
  await panel(page).getByRole('combobox', { name: 'Net names' }).selectOption('tracks');
  const none = await shot(page);
  expect(none.equals(noNumbers)).toBe(false);
});

test('preset_moves_the_active_layer', async ({ page, served }) => {
  await openApp(page, served);
  await page.keyboard.press('h');
  await expect(panel(page).getByRole('combobox', { name: 'High contrast' })).toHaveValue('dimmed');
  await preset(page, 'Back layers').click();
  // KiCad makes the preset's first layer active when the active one isn't in it.
  await expect(panel(page).getByRole('combobox', { name: 'Active layer' })).toHaveValue(BACK);
  await preset(page, 'Front layers').click();
  await expect(panel(page).getByRole('combobox', { name: 'Active layer' })).toHaveValue(FRONT);
  await expect(panel(page).getByRole('combobox', { name: 'High contrast' })).toHaveValue('dimmed');
});

test('measure_and_snap_in_the_back_view', async ({ page, served, agent }) => {
  await openApp(page, served);
  const front = await twoPads(page);
  const readout = (name: string) =>
    page.getByRole('region', { name: 'Measurement' }).locator(`dd[data-measure="${name}"]`);
  await panel(page).getByRole('checkbox', { name: 'Back view' }).check();
  // The same pads, found again where the mirrored view puts them, still snap to their centres.
  const [a, b] = await page.evaluate(
    ([ida, idb]) => {
      const { viewer } = (window as any).__leadframe;
      const canvas = document.querySelector('canvas')!;
      const r = canvas.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      return [ida, idb].map((id) => {
        const item = viewer.find(JSON.stringify({ kinds: ['pad'], limit: 5000 }), '').items.find((i: any) => i.id === id);
        const [px, py] = viewer.to_screen(item.position_mm.x, item.position_mm.y);
        const s = viewer.snap(px, py, 25 * dpr);
        return { id, px: px / dpr + r.left, py: py / dpr + r.top, snapped: s && [s.x, s.y], x: item.position_mm.x, y: item.position_mm.y };
      });
    },
    [front[0].id, front[1].id],
  );
  for (const p of [a, b]) {
    expect(p.snapped?.[0]).toBeCloseTo(p.x, 4);
    expect(p.snapped?.[1]).toBeCloseTo(p.y, 4);
  }
  await page.locator('canvas').hover();
  await page.keyboard.press('Control+Shift+M');
  await page.mouse.click(a.px, a.py);
  await page.mouse.move(b.px, b.py, { steps: 4 });
  await page.mouse.click(b.px, b.py);
  const api = await agent.call('measure', { board: BOARD, from: a.id, to: b.id });
  const d = api.anchors as { dx: number; dy: number; distance: number };
  await expect(readout('dx')).toHaveText(`${d.dx.toFixed(4)} mm`);
  await expect(readout('dy')).toHaveText(`${d.dy.toFixed(4)} mm`);
  await expect(readout('Distance')).toHaveText(`${d.distance.toFixed(4)} mm`);
});

test('layer_list_scrolls_on_a_short_window', async ({ page, served }) => {
  await page.setViewportSize({ width: 1280, height: 520 });
  await openApp(page, served);
  const list = page.getByRole('region', { name: 'Layers' }).locator('ul');
  const box = await list.boundingBox();
  expect(box!.height).toBeGreaterThan(40);
  // Every layer can be reached: the list scrolls, or the whole panel does.
  const last = page.getByRole('region', { name: 'Layers' }).getByRole('checkbox').last();
  await last.scrollIntoViewIfNeeded();
  await expect(last).toBeInViewport();
  // The view options are reachable too.
  const back = panel(page).getByRole('checkbox', { name: 'Back view' });
  await back.scrollIntoViewIfNeeded();
  await expect(back).toBeInViewport();
});
