// SPDX-License-Identifier: GPL-3.0-or-later
// The board-wide tools' dialogs: cleanup, exchange and the global edit of tracks.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test, type Agent } from './support';

const menu = async (page: Page, name: string, item: string) => {
  await page.getByRole('menuitem', { name, exact: true }).click();
  await page.getByRole('menu', { name }).getByRole('menuitem', { name: item }).click();
};

const find = (page: Page, kind: string) =>
  page.evaluate((kind) => {
    const { viewer } = (window as any).__leadframe;
    const found = viewer.find(JSON.stringify({ kinds: [kind], limit: 2000 }), '{}');
    return found.items.map((i: any) => i.id as string);
  }, kind);

const property = async (agent: Agent, id: string, name: string, board = BOARD) =>
  (await agent.call('get_item', { board, id })).properties.find((p: any) => p.name === name)?.value;

test('cleanup_removes_a_duplicate_track_after_showing_it', async ({ page, agent, served }) => {
  await openApp(page, served);
  const tracks = await find(page, 'track');
  const copy = await agent.call('duplicate_items', {
    action: 'duplicate_items',
    board: BOARD,
    ids: [tracks[0]],
  });
  await expect(revText(page)).toHaveText('rev 1');
  const [added] = copy.added as string[];

  await menu(page, 'Tools', 'Cleanup Tracks & Vias…');
  const dialog = page.getByRole('dialog', { name: 'Cleanup Tracks and Vias' });
  const changes = dialog.getByRole('list', { name: 'Changes to be applied:' });
  const build = dialog.getByRole('button', { name: 'Build Changes' });
  // Nothing is listed until Build Changes.
  await expect(changes.getByRole('listitem')).toHaveCount(0);
  await build.click();
  await expect(changes.getByRole('button', { name: /^Remove duplicate track:/ })).toBeVisible();
  // Showing the changes has made none.
  await expect(revText(page)).toHaveText('rev 1');
  await dialog.getByLabel('Delete tracks fully inside pads').check();
  await expect(changes.getByRole('listitem')).toHaveCount(0);
  await dialog.getByLabel('Delete tracks fully inside pads').uncheck();
  await build.click();

  await dialog.getByRole('button', { name: 'Update PCB' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2');
  const left = await find(page, 'track');
  expect([tracks[0], added].filter((id) => left.includes(id))).toHaveLength(1);
});

test.describe('with the project’s own libraries', () => {
  test.use({ fixture: 'chooser' });
  const board = 'chooser.kicad_pcb';

  test('update_footprint_from_the_footprint_dialog_runs_exchange_for_that_footprint', async ({
    page,
    agent,
    served,
  }) => {
    await openApp(page, served, board);
    const change = await agent.call('libraries', {
      action: 'exchange_footprints',
      board,
      mode: 'change',
      match: { reference: 'R1' },
      new_lib_id: 'Resistor_SMD:R_0603_1608Metric',
    });
    const [{ id }] = change.footprints as { id: string }[];
    await agent.call('set_properties', {
      board,
      ids: [id],
      properties: { 'Clearance Override': 0.5 },
    });
    await expect(revText(page)).toHaveText('rev 2');

    await page.evaluate((id) => (window as any).__leadframe.store.select([id]), id);
    await page.keyboard.press('e');
    await page
      .getByRole('dialog', { name: 'Footprint Properties' })
      .getByRole('button', { name: 'Update Footprint from Library…' })
      .click();
    const dialog = page.getByRole('dialog', { name: 'Update Footprints' });
    await expect(dialog.getByLabel('Update selected footprint(s)')).toBeChecked();
    await dialog.getByRole('button', { name: 'Update', exact: true }).click();
    const report = dialog.getByRole('log', { name: 'Output Messages' });
    await expect(report.getByRole('listitem')).toHaveText([
      'Updated footprint R1 (Resistor_SMD:R_0603_1608Metric): OK',
    ]);
    await expect(revText(page)).toHaveText('rev 3');
    expect(await property(agent, id, 'Clearance Override', board)).toBeFalsy();
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toHaveCount(0);
  });
});

test.describe('with the project’s own libraries, a moved pad', () => {
  test.use({ fixture: 'chooser' });
  const board = 'chooser.kicad_pcb';

  test('update_asks_before_it_moves_pads_as_kicad_does', async ({ page, agent, served }) => {
    await openApp(page, served, board);
    const change = await agent.call('libraries', {
      action: 'exchange_footprints',
      board,
      mode: 'change',
      match: { reference: 'R1' },
      new_lib_id: 'Resistor_SMD:R_0603_1608Metric',
    });
    const [{ id }] = change.footprints as { id: string }[];
    // Pad 1 moved away from where the library has it.
    const { footprint } = await agent.call('get_item', { board, id });
    const pad = (footprint.pads as { id: string; number: string }[]).find((p) => p.number === '1')!;
    const x = Number(await property(agent, pad.id, 'Position X', board));
    await agent.call('set_properties', {
      board,
      ids: [pad.id],
      properties: { 'Position X': x + 0.5 },
    });
    await expect(revText(page)).toHaveText('rev 2');

    await page.evaluate((id) => (window as any).__leadframe.store.select([id]), id);
    await menu(page, 'Tools', 'Update Footprints from Library…');
    const dialog = page.getByRole('dialog', { name: 'Update Footprints' });
    const update = dialog.getByRole('button', { name: 'Update', exact: true });
    const question = dialog.getByRole('alertdialog', { name: 'Confirmation' });
    await update.click();
    await expect(question).toContainText(
      'Updating changes the pads of 1 footprint(s) (1 moved, 0 added, 0 removed).',
    );
    await expect(question).toContainText('Tracks and vias may no longer connect to the changed pads.');
    await expect(question.getByRole('button', { name: 'Update' })).toBeFocused();
    // Cancel goes back to the dialog and changes nothing.
    await question.getByRole('button', { name: 'Cancel' }).click();
    await expect(question).toHaveCount(0);
    await expect(revText(page)).toHaveText('rev 2');

    await update.click();
    await question.getByRole('button', { name: 'Update' }).click();
    const report = dialog.getByRole('log', { name: 'Output Messages' });
    await expect(report.getByRole('listitem')).toHaveText([
      'Updated footprint R1 (Resistor_SMD:R_0603_1608Metric): pads changed (1 moved, 0 added, 0 removed)',
    ]);
    await expect(revText(page)).toHaveText('rev 3');
  });
});

test('set_all_track_widths_to_net_class_values', async ({ page, agent, served }) => {
  await openApp(page, served);
  const tracks = await find(page, 'track');
  const widths = () =>
    page.evaluate(
      (ids) =>
        ids.map(
          (id: string) =>
            (window as any).__leadframe.viewer
              .describe(id, '')
              .properties.find((p: any) => p.name === 'Width').value as string,
        ),
      tracks,
    );
  await agent.call('board_tools', {
    action: 'edit_tracks_and_vias',
    board: BOARD,
    set: { track_width: 0.9 },
  });
  await expect(revText(page)).toHaveText('rev 1');
  expect(new Set(await widths())).toEqual(new Set(['0.9']));

  await menu(page, 'Edit', 'Edit Track & Via Properties…');
  const dialog = page.getByRole('dialog', { name: 'Set Track and Via Properties' });
  await dialog.getByLabel('Set to net class / custom rule values').check();
  await dialog.getByRole('button', { name: 'Apply and Close' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2');
  await expect.poll(async () => (await widths()).includes('0.9')).toBe(false);
});
