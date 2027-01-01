// SPDX-License-Identifier: GPL-3.0-or-later
// Renaming and deleting nets from the net list, and the footprint library table editor.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test } from './support';

const netsPanel = (page: Page) => page.getByRole('tabpanel', { name: /Nets/ });
const netButton = (page: Page, name: string) =>
  netsPanel(page)
    .locator('button.net')
    .filter({ has: page.getByText(name, { exact: true }) });

/** The nets as the page's replica lists them. */
const nets = (page: Page) =>
  page.evaluate(() => (window as any).__leadframe.viewer.nets(null).nets) as Promise<
    { name: string; pads: number }[]
  >;

/** A net with pads and a name without a path, and another. */
async function twoNets(page: Page) {
  const all = await nets(page);
  return all.filter((n) => n.pads > 1 && !n.name.includes('/') && !n.name.includes('{')).slice(0, 2);
}

async function netMenu(page: Page, net: string, entry: string) {
  await page.getByRole('tab', { name: /Nets/ }).click();
  await netButton(page, net).click({ button: 'right' });
  await page.getByRole('menuitem', { name: entry }).click();
}

test('renaming_a_net_updates_its_pads_and_undo_restores_it', async ({ page, served, agent }) => {
  await openApp(page, served);
  const [net, other] = await twoNets(page);
  const padsOf = async (name: string) =>
    (await agent.call('list_nets', { board: BOARD, net: name })).nets[0].pads as string[];
  const pads = await padsOf(net.name);

  await netMenu(page, net.name, 'Rename Net…');
  const dialog = page.getByRole('dialog', { name: 'Rename Net' });
  const field = dialog.getByRole('textbox', { name: 'Net name:' });
  await expect(field).toHaveValue(net.name);
  // KiCad refuses a name in use, and keeps the dialog.
  await field.fill(other.name);
  await field.press('Enter');
  await expect(dialog.getByRole('alert')).toHaveText(`Net name '${other.name}' is already in use.`);
  await field.fill('RENAMED_NET');
  await field.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1');
  await expect(netButton(page, 'RENAMED_NET')).toContainText(`${net.pads} pads`);
  await expect(netButton(page, net.name)).toHaveCount(0);
  expect(await padsOf('RENAMED_NET')).toEqual(pads);

  await page.keyboard.press('Control+Z');
  await expect(revText(page)).toHaveText('rev 2');
  await expect(netButton(page, net.name)).toContainText(`${net.pads} pads`);
  await expect(netButton(page, 'RENAMED_NET')).toHaveCount(0);
  expect(await padsOf(net.name)).toEqual(pads);
});

test('deleting_a_net_with_pads_asks_first', async ({ page, served }) => {
  await openApp(page, served);
  const [net] = await twoNets(page);
  await netMenu(page, net.name, 'Delete Net');
  const question = page.getByRole('dialog', { name: 'Confirmation' });
  await expect(question).toContainText(`Net '${net.name}' is in use.`);
  await question.getByRole('button', { name: 'No' }).click();
  await expect(question).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 0');

  await netMenu(page, net.name, 'Delete Net');
  await question.getByRole('button', { name: 'Yes' }).click();
  await expect(revText(page)).toHaveText('rev 1');
  await expect(netButton(page, net.name)).toHaveCount(0);
});

test.describe('with the project’s own libraries', () => {
  // The fixture has KiCad settings of its own: this machine's global table isn't touched.
  test.use({ fixture: 'chooser' });

  test('a_project_row_added_in_the_editor_shows_in_the_chooser', async ({ page, served }) => {
    await openApp(page, served, 'chooser.kicad_pcb');
    await page.getByRole('menuitem', { name: 'Preferences' }).click();
    await page.getByRole('menuitem', { name: 'Manage Footprint Libraries…' }).click();
    const editor = page.getByRole('dialog', { name: 'Footprint Libraries' });
    await editor.getByRole('tab', { name: 'Project Specific Libraries' }).click();
    await expect(editor.getByRole('textbox', { name: 'Nickname' }).first()).toHaveValue(
      'Resistor_SMD',
    );
    // The library that isn't there says why.
    await expect(editor.getByRole('img', { name: /gone\.pretty' not found/ })).toBeVisible();
    await expect(editor.getByRole('cell', { name: '${KIPRJMOD}', exact: true })).toBeVisible();

    await editor.getByRole('button', { name: 'Add empty row to table' }).click();
    await editor.getByRole('textbox', { name: 'Nickname' }).last().fill('Mine');
    await editor
      .getByRole('textbox', { name: 'Library Path' })
      .last()
      .fill('${KIPRJMOD}/Resistor_SMD.pretty');
    await editor.getByRole('button', { name: 'OK' }).click();
    await expect(editor).toHaveCount(0);
    expect(readFileSync(join(served.project, 'fp-lib-table'), 'utf8')).toContain('(name "Mine")');

    await page.keyboard.press('a');
    const chooser = page.getByRole('dialog', { name: 'Footprint Chooser' });
    await expect(chooser.getByRole('treeitem', { name: /^Mine/ })).toBeVisible();
  });

  test('a_row_that_is_only_moved_is_written_where_it_went', async ({ page, served }) => {
    await openApp(page, served, 'chooser.kicad_pcb');
    await page.getByRole('menuitem', { name: 'Preferences' }).click();
    await page.getByRole('menuitem', { name: 'Manage Footprint Libraries…' }).click();
    const editor = page.getByRole('dialog', { name: 'Footprint Libraries' });
    await editor.getByRole('tab', { name: 'Project Specific Libraries' }).click();
    await editor.getByRole('textbox', { name: 'Nickname' }).nth(1).click();
    await editor.getByRole('button', { name: 'Move up' }).click();
    await editor.getByRole('button', { name: 'OK' }).click();
    await expect(editor).toHaveCount(0);
    const table = readFileSync(join(served.project, 'fp-lib-table'), 'utf8');
    expect(table.indexOf('(name "Gone")')).toBeLessThan(table.indexOf('(name "Resistor_SMD")'));
    expect(table).toContain('Resistors for the browser tests');
  });
});
