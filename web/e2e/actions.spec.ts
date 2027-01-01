// SPDX-License-Identifier: GPL-3.0-or-later
// The context menu, the menu bar and the edit keys, on the pic_programmer demo board.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, spot, test } from './support';

const PARTS = ['U1', 'C1'];

const select = (page: Page, references: string[]) =>
  page.evaluate((references) => {
    const { viewer, store } = (window as any).__leadframe;
    const all = viewer.footprints();
    store.select(references.map((r) => all.find((f: any) => f.reference === r).id));
  }, references);

test('right_click_opens_kicads_context_menu_and_align_top_lines_up_two_footprints', async ({
  page,
  served,
  agent,
}) => {
  await openApp(page, served);
  await select(page, PARTS);
  const before = [await agent.footprint('U1'), await agent.footprint('C1')];
  expect(before[0].position_mm.y).not.toBeCloseTo(before[1].position_mm.y, 1);
  const at = await spot(page, 'U1');
  await page.mouse.click(at.px, at.py, { button: 'right' });
  const menu = page.getByRole('menu', { name: 'Board' });
  await expect(menu.getByRole('menuitem', { name: 'Rotate Counterclockwise' })).toBeVisible();
  await expect(menu.getByRole('menuitem', { name: 'Distribute Vertically by Centers' })).toHaveCount(0);
  // A left press on the board only closes the menu: the selection stays.
  const box = (await page.locator('canvas').boundingBox())!;
  await page.mouse.click(box.x + 10, box.y + 10);
  await expect(menu).toHaveCount(0);
  await expect(page.getByText('2 items selected')).toBeVisible();
  await page.mouse.click(at.px, at.py, { button: 'right' });
  await menu.getByRole('menuitem', { name: 'Align to Top' }).click();
  await expect(menu).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  // One of the two stays, the topmost, and the other comes up to it.
  const after = [await agent.footprint('U1'), await agent.footprint('C1')];
  const moved = after.filter((f, i) => Math.abs(f.position_mm.y - before[i].position_mm.y) > 0.01);
  expect(moved).toHaveLength(1);
  expect(after.map((f) => f.position_mm.x)).toEqual(before.map((f) => f.position_mm.x));
});

test('the_edit_menu_lists_undo_redo_and_the_actions_with_their_keys', async ({ page, served, agent }) => {
  await openApp(page, served);
  await select(page, ['U1']);
  const start = await agent.footprint('U1');
  const bar = page.getByRole('menubar');
  await bar.getByRole('menuitem', { name: 'Edit' }).click();
  const menu = page.getByRole('menu', { name: 'Edit' });
  await expect(menu.getByRole('menuitem')).toHaveText([
    /Undo\s*Ctrl\+Z/,
    /Redo\s*Ctrl\+Shift\+Z/,
    /Cut\s*Ctrl\+X/,
    /Copy\s*Ctrl\+C/,
    /Paste\s*Ctrl\+V/,
    /Paste Special…\s*Ctrl\+Shift\+V/,
    /Delete\s*Del/,
    /Duplicate\s*Ctrl\+D/,
    /Select All\s*Ctrl\+A/,
    /Unselect All\s*Ctrl\+Shift\+A/,
    /Edit Track & Via Properties…/,
    /Edit Text & Graphics Properties…/,
    /Change Footprints…/,
    /Properties…\s*E/,
  ]);
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);

  // The keys run the same actions.
  await page.keyboard.press('r');
  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  const turned = await agent.footprint('U1');
  expect((((turned.rotation_deg - start.rotation_deg) % 360) + 360) % 360).toBeCloseTo(90, 3);
  await bar.getByRole('menuitem', { name: 'Edit' }).click();
  await menu.getByRole('menuitem', { name: 'Undo' }).click();
  await expect(revText(page)).toHaveText('rev 2', { timeout: 1000 });

  // A locked footprint refuses, by its name.
  await page.keyboard.press('l');
  await expect(revText(page)).toHaveText('rev 3', { timeout: 1000 });
  await page.keyboard.press('Delete');
  await expect(page.getByRole('status').filter({ hasText: 'Footprint U1 is locked' })).toBeVisible();
  await page.keyboard.press('l');
  await expect(revText(page)).toHaveText('rev 4', { timeout: 1000 });

  // Duplicate picks the copy up, and giving the move up takes it back.
  const count = () => page.evaluate(() => (window as any).__leadframe.viewer.footprints().length);
  const had = await count();
  await page.mouse.move((await spot(page, 'U1')).px, (await spot(page, 'U1')).py);
  await page.keyboard.press('Control+d');
  await expect.poll(count).toBe(had + 1);
  await page.keyboard.press('Escape');
  await expect.poll(count).toBe(had);
});

/** A page point where a click picks a footprint's field and nothing else. */
const loneField = (page: Page) =>
  page.evaluate(() => {
    const { viewer } = (window as any).__leadframe;
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    for (let y = 4; y < r.height; y += 4) {
      for (let x = 4; x < r.width; x += 4) {
        const { items } = viewer.selection_candidates(x, y);
        if (items.length !== 1 || items[0].kind !== 'field') continue;
        const { owner } = viewer.describe(items[0].id, '');
        const reference = viewer.footprints().find((f: any) => f.id === owner)?.reference;
        if (reference) return { id: items[0].id, reference, px: r.left + x, py: r.top + y };
      }
    }
    throw new Error('no field to pick');
  });

test('a_field_is_refused_rather_than_moving_its_footprint', async ({ page, served, agent }) => {
  await openApp(page, served);
  const field = await loneField(page);
  const start = await agent.footprint(field.reference);
  const refusal = page.getByRole('status').filter({ hasText: /footprint/i });
  const refused = async (act: () => Promise<unknown>) => {
    await page.evaluate(() => (window as any).__leadframe.store.dismiss());
    await expect(refusal).toHaveCount(0);
    await act();
    await expect(refusal).toBeVisible();
    await expect(revText(page)).toHaveText('rev 0');
  };
  const drop = () => page.mouse.move(field.px + 60, field.py + 40, { steps: 4 });

  await refused(async () => {
    await page.mouse.move(field.px, field.py);
    await page.mouse.down();
    await drop();
    await page.mouse.up();
  });
  await page.evaluate((id) => (window as any).__leadframe.store.select([id]), field.id);
  await refused(() => page.keyboard.press('f'));
  await refused(() => page.keyboard.press('r'));
  await refused(async () => {
    await page.mouse.move(field.px, field.py);
    await page.keyboard.press('m');
    await drop();
    await page.mouse.down();
    await page.mouse.up();
  });
  expect(await agent.footprint(field.reference)).toEqual(start);
});
