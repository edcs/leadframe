// SPDX-License-Identifier: GPL-3.0-or-later
// The status bar's note of zone fills that are out of date, on the pic_programmer demo board.
import { BOARD, expect, openApp, revText, test } from './support';

/** The demo's B.Cu zone, whose box spans (74.3, 41.9) to (232.4, 138.4). */
const ZONE = '00000000-0000-0000-0000-00005b22134f';

test('moving_a_via_into_a_zone_shows_the_note_and_clicking_it_selects_the_zone', async ({
  page,
  agent,
  served,
}) => {
  await openApp(page, served);
  const note = page.locator('footer').getByRole('button', { name: /out of date/ });

  // Clear of every zone.
  const added = await agent.call('add_items', {
    board: BOARD,
    items: [{ sexpr: '(via (at 20 20) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net ""))' }],
  });
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  await expect(note).toHaveCount(0);

  await agent.call('transform_items', {
    action: 'move_items',
    board: BOARD,
    ids: [added.changed[0].id],
    dx: 80,
    dy: 80,
  });
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  await expect(note).toHaveText('1 zone fill is out of date');

  await note.click();
  await expect
    .poll(() =>
      page.evaluate(() => {
        let ids: string[] = [];
        (window as any).__leadframe.store.selection.subscribe((v: string[]) => (ids = v))();
        return ids;
      }),
    )
    .toEqual([ZONE]);
  const panel = page.getByRole('region', { name: 'Properties' });
  await expect(panel.locator('dd[data-property="Fill Out of Date"]')).toHaveText('Yes');

  // A new snapshot, as a page opened now gets, says the same.
  await page.reload();
  await expect(note).toHaveText('1 zone fill is out of date');
});
