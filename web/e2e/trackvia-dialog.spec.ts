// SPDX-License-Identifier: GPL-3.0-or-later
// The track and via dialog and the zone dialogs, on the pic_programmer demo board.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test } from './support';

/** The ids of the first `count` items of a kind. */
const find = (page: Page, kind: string, count: number) =>
  page.evaluate(
    ([kind, count]) => {
      const { viewer } = (window as any).__leadframe;
      const found = viewer.find(JSON.stringify({ kinds: [kind] }), '{}');
      return found.items.slice(0, count as number).map((i: any) => i.id as string);
    },
    [kind, count] as const,
  );

const select = (page: Page, ids: string[]) =>
  page.evaluate((ids) => (window as any).__leadframe.store.select(ids), ids);

test('e_on_two_tracks_sets_both_widths_in_one_undo_step', async ({ page, agent, served }) => {
  await openApp(page, served);
  const ids = await find(page, 'track', 2);
  const width = async (id: string) =>
    (await agent.call('get_item', { board: BOARD, id })).properties.find(
      (p: any) => p.name === 'Width',
    ).value;
  const before = [await width(ids[0]), await width(ids[1])];

  await select(page, ids);
  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: 'Track & Via Properties' });
  await dialog.getByLabel('Width:').fill('0.9');
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  expect([await width(ids[0]), await width(ids[1])]).toEqual(['0.9', '0.9']);

  await page.keyboard.press('ControlOrMeta+z');
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect([await width(ids[0]), await width(ids[1])]).toEqual(before);
});

test('ok_on_a_zone_marks_its_fill_stale', async ({ page, agent, served }) => {
  await openApp(page, served);
  const [id] = await find(page, 'zone', 1);
  await select(page, [id]);
  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: 'Copper Zone Properties' });
  await dialog.getByLabel('Zone name:').fill('pour');
  await dialog.getByLabel('Minimum width:').fill('0.3');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  const item = await agent.call('get_item', { board: BOARD, id });
  expect(item.zone_settings).toMatchObject({ name: 'pour', min_width_mm: 0.3 });
  expect(item.fill_stale).toBe(true);
  // The page's own copy of the board follows the change.
  await expect
    .poll(() =>
      page.evaluate((id) => (window as any).__leadframe.viewer.describe(id, '').zone_settings, id),
    )
    .toMatchObject({ name: 'pour', min_width_mm: 0.3 });
});
