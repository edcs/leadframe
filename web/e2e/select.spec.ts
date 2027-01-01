// SPDX-License-Identifier: GPL-3.0-or-later
// Selecting many items: Shift-click and the box a drag from empty board draws, on the
// pic_programmer demo board.
import type { Page } from '@playwright/test';

import { expect, openApp, spot, test } from './support';

const selection = (page: Page): Promise<string[]> =>
  page.evaluate(() => {
    let ids: string[] = [];
    (window as any).__leadframe.store.selection.subscribe((v: string[]) => (ids = v))();
    return ids;
  });

/** A point of a footprint where a click takes that footprint alone, on the page. */
function clickable(page: Page, reference: string): Promise<{ x: number; y: number; id: string }> {
  return page.evaluate((reference) => {
    const { viewer } = (window as any).__leadframe;
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const id = viewer.footprints().find((f: any) => f.reference === reference).id;
    const found = viewer.find(JSON.stringify({ kinds: ['footprint'], text: reference }), '');
    const b = found.items.find((i: any) => i.id === id).bbox_mm;
    for (let i = 1; i < 20; i++) {
      for (let j = 1; j < 20; j++) {
        const [px, py] = viewer.to_screen(
          b.x_min + ((b.x_max - b.x_min) * i) / 20,
          b.y_min + ((b.y_max - b.y_min) * j) / 20,
        );
        const c = viewer.selection_candidates(px, py);
        if (c.items.length === 1 && c.items[0].id === id) {
          return { x: r.left + px / dpr, y: r.top + py / dpr, id };
        }
      }
    }
    throw new Error(`no point selects ${reference} alone`);
  }, reference);
}

/** The corners, on the page, of a box around a footprint, both on empty board. */
function boxAround(page: Page, reference: string) {
  return page.evaluate((reference) => {
    const { viewer } = (window as any).__leadframe;
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const id = viewer.footprints().find((f: any) => f.reference === reference).id;
    const found = viewer.find(JSON.stringify({ kinds: ['footprint'], text: reference }), '');
    const b = found.items.find((i: any) => i.id === id).bbox_mm;
    const empty = (x: number, y: number) => {
      const [px, py] = viewer.to_screen(x, y);
      return viewer.selection_candidates(px, py).items.every((c: any) => c.fill)
        ? { x: r.left + px / dpr, y: r.top + py / dpr }
        : null;
    };
    for (let grow = 0.5; grow < 20; grow += 0.5) {
      const from = empty(b.x_min - grow, b.y_min - grow);
      const to = empty(b.x_max + grow, b.y_max + grow);
      if (from && to) return { from, to, id };
    }
    throw new Error(`no empty corners around ${reference}`);
  }, reference);
}

const properties = (page: Page) => page.getByRole('region', { name: 'Properties' });

test('shift_click_adds_and_the_panel_counts_the_items', async ({ page, served }) => {
  await openApp(page, served);
  const a = await clickable(page, 'U1');
  const b = await clickable(page, 'U2');
  await page.mouse.click(a.x, a.y);
  await page.keyboard.down('Shift');
  await page.mouse.click(b.x, b.y);
  await page.keyboard.up('Shift');
  expect(await selection(page)).toEqual([a.id, b.id]);
  await expect(properties(page)).toContainText('2 items selected');

  // Ctrl+click toggles one off again.
  await page.keyboard.down('Control');
  await page.mouse.click(a.x, a.y);
  await page.keyboard.up('Control');
  expect(await selection(page)).toEqual([b.id]);
  await expect(properties(page)).toContainText('Footprint U2');

  await page.keyboard.press('Escape');
  expect(await selection(page)).toEqual([]);
});

test('dragging_on_empty_board_draws_a_box_and_selects_what_it_takes', async ({ page, served }) => {
  await openApp(page, served);
  const { from, to, id } = await boxAround(page, 'U1');
  const before = await spot(page, 'U1');
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 6 });
  await expect(page.locator('[data-box="window"]')).toBeVisible();
  await page.mouse.up();
  await expect(page.locator('[data-box]')).toHaveCount(0);
  const window = await selection(page);
  expect(window).toContain(id);
  // The drag drew a box: the view stayed where it was.
  expect(await spot(page, 'U1')).toEqual(before);
  if (window.length > 1) await expect(properties(page)).toContainText(`${window.length} items selected`);

  // Right to left is a crossing box, which takes at least as much.
  await page.mouse.move(to.x, to.y);
  await page.mouse.down();
  await page.mouse.move(from.x, from.y, { steps: 6 });
  await expect(page.locator('[data-box="crossing"]')).toBeVisible();
  await page.mouse.up();
  const crossing = await selection(page);
  // A field the window took alone gives way to its footprint once the box crosses that.
  const missing = await page.evaluate(
    ([window, crossing]) => {
      const { viewer } = (globalThis as any).__leadframe;
      return window.filter((i) => !crossing.includes(i) && !crossing.includes(viewer.describe(i, '').owner));
    },
    [window, crossing],
  );
  expect(missing).toEqual([]);
});
