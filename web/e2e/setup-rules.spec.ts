// SPDX-License-Identifier: GPL-3.0-or-later
// Board Setup's Text & Graphics and Design Rules pages, on the pic_programmer demo board.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test } from './support';

async function openSetup(page: Page, title: string) {
  await page.getByRole('menuitem', { name: 'File' }).click();
  await page.getByRole('menuitem', { name: 'Board Setup…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Board Setup' });
  await dialog.getByRole('button', { name: title, exact: true }).click();
  return dialog;
}

test('a_new_net_class_with_a_pattern_saves_into_the_project_file', async ({ page, served }) => {
  await openApp(page, served);
  const dialog = await openSetup(page, 'Net Classes');
  await dialog.getByRole('button', { name: 'Add net class' }).click();
  await dialog.getByLabel('Name 1', { exact: true }).fill('Supply');
  await dialog.getByLabel('Track Width 1').fill('0.5');
  await dialog.getByRole('button', { name: 'Add assignment' }).click();
  await dialog.getByLabel('Pattern 3').fill('VCC*');
  const matching = dialog.getByRole('list', { name: "Nets matching 'VCC*':" });
  await expect(matching.getByRole('listitem').filter({ hasText: /^VCC$/ })).toBeVisible();
  await dialog.getByLabel('Net Class 3').selectOption('Supply');

  // The grid's keys: Enter moves down, Tab right and Delete clears, and Enter isn't OK.
  await dialog.getByLabel('Track Width 1').press('Enter');
  await expect(dialog.getByLabel('Track Width 2')).toBeFocused();
  // Shift+Enter moves down too, and no row is added past a net class grid's last one.
  await dialog.getByLabel('Track Width 2').press('Shift+Enter');
  await expect(dialog.getByLabel('Track Width 3')).toBeFocused();
  await dialog.getByLabel('Track Width 3').press('Enter');
  await expect(dialog.getByLabel('Track Width 4')).toHaveCount(0);
  await dialog.getByLabel('Track Width 1').press('Tab');
  await expect(dialog.getByLabel('Via Size 1', { exact: true })).toBeFocused();
  await dialog.getByLabel('Via Size 1', { exact: true }).fill('1');
  await dialog.getByLabel('Via Hole 1', { exact: true }).click();
  await dialog.getByLabel('Via Size 1', { exact: true }).click();
  await dialog.getByLabel('Via Size 1', { exact: true }).press('Delete');
  await expect(dialog.getByLabel('Via Size 1', { exact: true })).toHaveValue('');
  await expect(dialog).toBeVisible();

  // A row deleted takes its own values with it.
  await dialog.getByRole('button', { name: 'Add net class' }).click();
  await dialog.getByLabel('Track Width 1').fill('0.7');
  await dialog.getByRole('button', { name: 'Delete net class' }).click();
  await expect(dialog.getByLabel('Name 1', { exact: true })).toHaveValue('Supply');
  await expect(dialog.getByLabel('Track Width 1')).toHaveValue('0.5');

  // The Default class stays, with what is half typed in it.
  const clearance = await dialog.getByLabel('Clearance 3').inputValue();
  await dialog.getByLabel('Clearance 3').fill('1e');
  await dialog.getByRole('button', { name: 'Delete net class' }).click();
  await expect(dialog.getByRole('alert')).toContainText('The default net class is required.');
  await expect(dialog.getByLabel('Clearance 3')).toHaveValue('1e');
  await dialog.getByLabel('Clearance 3').fill(clearance);
  // Delete empties a list's cell.
  await dialog.getByLabel('Net Class 1').press('Delete');
  await expect(dialog.getByLabel('Net Class 1')).toHaveValue('');
  await dialog.getByLabel('Net Class 1').selectOption('POWER');

  await dialog.getByRole('button', { name: 'Add net colour' }).click();
  await dialog
    .getByRole('table', { name: 'Net colours' })
    .getByLabel('Net 1', { exact: true })
    .fill('GND');
  await dialog.getByLabel('Net colour 1', { exact: true }).fill('rgb(255, 0, 0)');
  await dialog.getByRole('button', { name: 'Add net assignment' }).click();
  await dialog.getByLabel('Assigned net 1').fill('VCC');
  await dialog.getByLabel('Assigned classes 1').fill('Supply');

  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1');
  await page.keyboard.press('Control+S');
  const project = () =>
    JSON.parse(readFileSync(join(served.project, 'pic_programmer.kicad_pro'), 'utf8')).net_settings;
  await expect
    .poll(() => project().netclass_patterns)
    .toEqual([
      { netclass: 'POWER', pattern: 'GND' },
      { netclass: 'POWER', pattern: 'VCC' },
      { netclass: 'Supply', pattern: 'VCC*' },
    ]);
  const supply = project().classes.find((c: { name: string }) => c.name === 'Supply');
  expect(supply.track_width).toBe(0.5);
  expect(supply.via_diameter).toBeUndefined();
  expect(project().net_colors).toEqual({ GND: 'rgb(255, 0, 0)' });
  expect(project().netclass_assignments).toEqual({ VCC: ['Supply'] });
});

test('a_text_variable_shows_in_text_on_the_board', async ({ page, served, agent }) => {
  await openApp(page, served);
  const sexpr = `(gr_text "\${CODENAME}" (at 100 60 0) (layer "F.SilkS")
    (effects (font (size 1 1) (thickness 0.15))))`;
  const added = await agent.call('add_items', { board: BOARD, items: [{ sexpr }] });
  const id = (added.added as string[])[0];
  await expect(revText(page)).toHaveText('rev 1');
  const shown = () =>
    page.evaluate(
      (id) => JSON.stringify((window as any).__leadframe.viewer.describe(id, '').geometry),
      id,
    );
  const before = await shown();

  const dialog = await openSetup(page, 'Text Variables');
  await dialog.getByRole('button', { name: 'Add text variable' }).click();
  // The name keeps out what KiCad's cell does.
  await dialog.getByLabel('Variable Name 1').pressSequentially('CODE.{NAME}');
  await expect(dialog.getByLabel('Variable Name 1')).toHaveValue('CODENAME');
  await dialog.getByLabel('Text Substitution 1').fill('A');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2');
  await expect.poll(shown).not.toBe(before);
  const served_ = await agent.call('get_item', { board: BOARD, id });
  expect(JSON.parse(await shown())).toEqual(served_.geometry);
});

test('every_rule_page_reads_and_a_change_on_each_is_one_undo_step', async ({
  page,
  served,
  agent,
}) => {
  await openApp(page, served);
  const read = async (name: string) =>
    (await agent.call('board_setup', { action: 'get_board_setup', board: BOARD, page: name })).fields;
  const names = [
    'defaults',
    'formatting',
    'pre_defined_sizes',
    'microvia_stacks',
    'component_classes',
  ];
  const before = await Promise.all(names.map(read));

  const dialog = await openSetup(page, 'Defaults');
  await dialog.getByLabel('Silk Layers Line Thickness').fill('0.2');
  await dialog.getByLabel('Precision:').selectOption('0.00');
  await dialog.getByRole('button', { name: 'Formatting', exact: true }).click();
  await dialog.getByLabel('Dash length:').fill('10');
  await dialog.getByRole('button', { name: 'Pre-defined Sizes' }).click();
  await dialog.getByRole('button', { name: 'Add a via size' }).click();
  const vias = dialog.getByRole('table', { name: 'Vias', exact: true });
  const last = await vias.getByRole('row').count() - 1;
  // Enter on the last row adds one, as KiCad's grid does.
  await vias.getByLabel(`Diameter ${last}`).press('Enter');
  await expect(vias.getByLabel(`Diameter ${last + 1}`)).toBeFocused();
  await dialog.getByRole('button', { name: 'Delete the selected via sizes' }).click();
  await vias.getByLabel(`Diameter ${last}`).fill('0.9');
  await vias.getByLabel(`Hole ${last}`).fill('0.5');
  await dialog.getByRole('button', { name: 'Microvia Stacks' }).click();
  await dialog.getByRole('button', { name: 'Add a microvia stack preset' }).click();
  await dialog.getByLabel('Name 1', { exact: true }).fill('uvia');
  await dialog.getByLabel('Use netclass values 1').check();
  await dialog.getByRole('button', { name: 'Component Classes' }).click();
  await dialog.getByRole('button', { name: 'Add Custom Assignment' }).click();
  await dialog.getByLabel('Component class:').fill('Passives');
  await dialog.getByLabel('Add condition').selectOption('REFERENCE');
  await dialog.getByLabel('Reference:').fill('R1, R2');
  await dialog.getByLabel('Match any').check();
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1');

  const [defaults, formatting, sizes, stacks, classes] = await Promise.all(names.map(read));
  expect(defaults.silk_layers.line_thickness).toBe(0.2);
  expect(defaults.precision).toBe('0.00');
  expect(formatting.dash_length).toBe(10);
  expect(sizes.vias).toContainEqual({ diameter: 0.9, hole: 0.5 });
  expect(stacks.presets).toMatchObject([
    { name: 'uvia', start_layer: 'F.Cu', end_layer: 'B.Cu', use_netclass_values: true },
  ]);
  expect(classes.custom_assignments).toEqual([
    {
      component_class: 'Passives',
      conditions_operator: 'ANY',
      conditions: [{ type: 'REFERENCE', primary: 'R1, R2' }],
    },
  ]);

  await page.keyboard.press('Control+Z');
  await expect(revText(page)).toHaveText('rev 2');
  expect(await Promise.all(names.map(read))).toEqual(before);
});
