// SPDX-License-Identifier: GPL-3.0-or-later
// The Move Exactly and Position Relative To dialogs, on the pic_programmer demo board.
import type { Page } from '@playwright/test';

import { expect, openApp, revText, spot, test } from './support';

const select = (page: Page, reference: string) =>
  page.evaluate((reference) => {
    const { viewer, store } = (window as any).__leadframe;
    store.select([viewer.footprints().find((f: any) => f.reference === reference).id]);
  }, reference);

test('shift_m_moves_a_footprint_by_the_typed_amount', async ({ page, served, agent }) => {
  await openApp(page, served);
  await select(page, 'U1');
  const before = await agent.footprint('U1');
  await page.keyboard.press('Shift+M');
  const dialog = page.getByRole('dialog', { name: 'Move Item' });
  await expect(dialog.getByLabel('Move X:')).toBeFocused();

  // Keys typed in a field stay there, and Esc sends nothing.
  await page.keyboard.type('r');
  await expect(dialog.getByLabel('Move X:')).toHaveValue('r');
  await page.keyboard.press('Enter');
  await expect(dialog.getByRole('alert')).toContainText('not a number');
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 0');

  await page.keyboard.press('Shift+M');
  // A field shows what an expression comes to once it is left.
  await dialog.getByLabel('Move X:').fill('0.1in');
  await dialog.getByLabel('Move Y:').fill('-2*0.635');
  await expect(dialog.getByLabel('Move X:')).toHaveValue('2.54');
  // Enter in the field still holding its expression is OK, on what it says now.
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  const after = await agent.footprint('U1');
  expect(after.position_mm.x).toBeCloseTo(before.position_mm.x + 2.54, 4);
  expect(after.position_mm.y).toBeCloseTo(before.position_mm.y - 1.27, 4);
});

test('shift_p_puts_an_item_relative_to_a_picked_item', async ({ page, served, agent }) => {
  await openApp(page, served);
  await select(page, 'C1');
  const reference = await agent.footprint('U1');
  await page.keyboard.press('Shift+P');
  const dialog = page.getByRole('dialog', { name: 'Position Relative To Reference Item' });
  await expect(dialog.getByLabel('Distance:')).toBeFocused();
  await dialog.getByLabel('Use polar coordinates').uncheck();
  await dialog.getByLabel('Offset X:').fill('10');
  await dialog.getByLabel('Offset Y:').fill('5');

  await dialog.getByRole('button', { name: 'Select Item...' }).click();
  await expect(dialog).toBeHidden();
  // Esc gives up the pick, not the dialog.
  await page.keyboard.press('Escape');
  await expect(dialog).toBeVisible();
  await dialog.getByRole('button', { name: 'Select Item...' }).click();
  const at = await spot(page, 'U1');
  await page.mouse.click(at.px, at.py);
  // U1's anchor is its first pad's, which is what the click there takes.
  await expect(dialog).toContainText(/Reference item: Pad U1\.1/);
  await expect(dialog.getByLabel('Offset X:')).toHaveValue('10');
  await expect(revText(page)).toHaveText('rev 0');

  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  const moved = await agent.footprint('C1');
  expect(moved.position_mm.x).toBeCloseTo(reference.position_mm.x + 10, 4);
  expect(moved.position_mm.y).toBeCloseTo(reference.position_mm.y + 5, 4);
});
