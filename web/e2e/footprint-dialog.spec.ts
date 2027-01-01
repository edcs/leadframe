// SPDX-License-Identifier: GPL-3.0-or-later
// The footprint properties dialog, on the pic_programmer demo board.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test, type Agent } from './support';

/** A page point where a click selects the footprint itself, clear of its pads and texts. */
function bodyOf(page: Page, reference: string): Promise<{ id: string; x: number; y: number }> {
  return page.evaluate((reference) => {
    const { viewer } = (window as any).__leadframe;
    const canvas = document.querySelector('canvas')!;
    const r = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const id = viewer.footprints().find((f: any) => f.reference === reference).id;
    const [cx, cy] = viewer.to_screen(
      viewer.footprints().find((f: any) => f.id === id).x,
      viewer.footprints().find((f: any) => f.id === id).y,
    );
    for (let ring = 0; ring < 80; ring++) {
      for (let dx = -ring; dx <= ring; dx++) {
        for (let dy = -ring; dy <= ring; dy++) {
          if (Math.max(Math.abs(dx), Math.abs(dy)) !== ring) continue;
          const [px, py] = [cx + dx * 4, cy + dy * 4];
          const { items } = viewer.selection_candidates(px, py);
          if (items.length === 1 && items[0].id === id) {
            return { id, x: r.left + px / dpr, y: r.top + py / dpr };
          }
        }
      }
    }
    throw new Error(`no place on ${reference} selects it alone`);
  }, reference);
}

const fields = async (agent: Agent, id: string) => {
  const item = await agent.call('get_item', { board: BOARD, id });
  return Object.fromEntries(
    (item.footprint.fields as { name: string; text: string }[]).map((f) => [f.name, f.text]),
  );
};

async function open(page: Page, reference = 'U1') {
  const at = await bodyOf(page, reference);
  await page.mouse.dblclick(at.x, at.y);
  const dialog = page.getByRole('dialog', { name: 'Footprint Properties' });
  await expect(dialog).toBeVisible();
  return { dialog, id: at.id };
}

/** Changes the value and adds a field, then presses OK. */
async function changeAndAdd(page: Page) {
  const { dialog, id } = await open(page);
  await dialog.getByLabel('Value Value', { exact: true }).fill('PIC-new');
  await dialog.getByRole('button', { name: 'Add Field' }).click();
  await page.keyboard.type('Supplier');
  await dialog.getByLabel('Supplier Value').fill('Acme');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  return id;
}

test('double_click_opens_the_dialog_and_ok_changes_the_value_and_adds_a_field', async ({
  page,
  served,
  agent,
}) => {
  await openApp(page, served);
  const id = await changeAndAdd(page);
  expect(await fields(agent, id)).toMatchObject({ Value: 'PIC-new', Supplier: 'Acme' });

  // E opens it again, on what the board has now, and OK with nothing typed sends nothing.
  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: 'Footprint Properties' });
  await expect(dialog.getByLabel('Supplier Value')).toHaveValue('Acme');
  await dialog.getByRole('tab', { name: '3D Models' }).click();
  await expect(dialog.getByLabel('Model 1 file name')).not.toHaveValue('');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1');
});

test('one_undo_takes_the_whole_dialog_back', async ({ page, served, agent }) => {
  await openApp(page, served);
  const { id } = await bodyOf(page, 'U1');
  const before = await fields(agent, id);
  await changeAndAdd(page);
  await page.keyboard.press('Control+z');
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect(await fields(agent, id)).toEqual(before);
});

test('an_agent_deleting_the_footprint_while_the_dialog_is_open_makes_ok_fail_with_the_message', async ({
  page,
  served,
  agent,
}) => {
  await openApp(page, served);
  const { dialog, id } = await open(page);
  await dialog.getByLabel('Value Value', { exact: true }).fill('PIC-new');
  await agent.call('delete_items', { board: BOARD, ids: [id] });
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  // What was typed stays, and OK is refused.
  await expect(dialog.getByLabel('Value Value', { exact: true })).toHaveValue('PIC-new');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog.getByRole('alert')).toContainText('Cancel and open it again.');
  await expect(dialog).toBeVisible();
  await expect(revText(page)).toHaveText('rev 1');
});

test('after_an_edit_elsewhere_the_next_ok_applies_what_was_typed', async ({
  page,
  served,
  agent,
}) => {
  await openApp(page, served);
  const { dialog, id } = await open(page);
  await dialog.getByLabel('Value Value', { exact: true }).fill('PIC-new');
  await agent.call('set_properties', { board: BOARD, ids: ['C1'], properties: { Locked: true } });
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });

  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog.getByRole('alert')).toContainText('press OK again');
  await expect(dialog.getByLabel('Value Value', { exact: true })).toHaveValue('PIC-new');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect(await fields(agent, id)).toMatchObject({ Value: 'PIC-new' });
});

test('after_an_edit_to_the_footprint_ok_stays_refused', async ({ page, served, agent }) => {
  await openApp(page, served);
  const { dialog, id } = await open(page);
  await dialog.getByLabel('Value Value', { exact: true }).fill('PIC-new');
  await agent.call('set_properties', { board: BOARD, ids: [id], properties: { Locked: true } });
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });

  for (let press = 0; press < 2; press++) {
    await dialog.getByRole('button', { name: 'OK' }).click();
    await expect(dialog.getByRole('alert')).toContainText('Cancel and open it again.');
  }
  await expect(revText(page)).toHaveText('rev 1');
  expect(await fields(agent, id)).not.toMatchObject({ Value: 'PIC-new' });
});

/** Opens the dialog again on the selected footprint and takes the Supplier field out. */
async function deleteSupplier(page: Page) {
  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: 'Footprint Properties' });
  await dialog.getByLabel('Supplier Value').click();
  await dialog.getByRole('button', { name: 'Delete Field' }).click();
  await expect(dialog.getByLabel('Supplier Value')).toHaveCount(0);
  return dialog;
}

test('delete_field_removes_a_saved_field', async ({ page, served, agent }) => {
  await openApp(page, served);
  const id = await changeAndAdd(page);
  const dialog = await deleteSupplier(page);
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect(await fields(agent, id)).not.toHaveProperty('Supplier');

  await page.keyboard.press('e');
  await expect(dialog.getByLabel('Value Value', { exact: true })).toHaveValue('PIC-new');
  await expect(dialog.getByLabel('Supplier Value')).toHaveCount(0);
});

test('a_deleted_fields_name_can_be_added_again_at_once', async ({ page, served, agent }) => {
  await openApp(page, served);
  const id = await changeAndAdd(page);
  const dialog = await deleteSupplier(page);
  await dialog.getByRole('button', { name: 'Add Field' }).click();
  await page.keyboard.type('Supplier');
  await dialog.getByLabel('Supplier Value').fill('Bolt');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect(await fields(agent, id)).toMatchObject({ Supplier: 'Bolt' });
});

test('a_locked_footprint_is_edited_as_kicads_dialog_edits_it', async ({ page, served, agent }) => {
  await openApp(page, served);
  const { id } = await bodyOf(page, 'U1');
  await agent.call('set_properties', { board: BOARD, ids: [id], properties: { Locked: true } });
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  // As in KiCad, a click leaves a locked footprint out; it is selected some other way.
  await page.evaluate((id) => (window as any).__leadframe.store.select([id]), id);
  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: 'Footprint Properties' });
  await expect(dialog.getByLabel('Locked')).toBeChecked();
  await dialog.getByLabel('Value Value', { exact: true }).fill('PIC-new');
  await dialog.getByLabel('Side:').selectOption('Back');
  await dialog.getByLabel('Orientation:').fill('90');
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect(await fields(agent, id)).toMatchObject({ Value: 'PIC-new' });
  const after = await agent.footprint('U1');
  expect(after).toMatchObject({ side: 'back', locked: true });
});

test('the_server_takes_every_value_the_dialog_sends', async ({ page, served, agent }) => {
  await openApp(page, served);
  const { dialog, id } = await open(page);
  await dialog.getByRole('button', { name: 'Add Field' }).click();
  await page.keyboard.type('MPN');
  await dialog.getByLabel('MPN Value').fill('LM7805');
  await dialog.getByLabel('MPN Show').check();
  await dialog.getByLabel('MPN Width').fill('2');
  await dialog.getByLabel('MPN Height').fill('2');
  await dialog.getByLabel('MPN Thickness').fill('0.2');
  await dialog.getByLabel('MPN Layer').selectOption('F.SilkS');
  await dialog.getByLabel('Y:', { exact: true }).fill('100');
  await dialog.getByLabel('Height:', { exact: true }).fill('3');
  await dialog.getByLabel('Footprint type:').selectOption('SMD');
  for (const name of ['simulation', 'bill of materials', 'position files']) {
    await dialog.getByLabel(`Exclude from ${name}`).check();
  }
  await dialog.getByLabel('Not in schematic').check();
  await dialog.getByLabel('Do not populate').check();
  await dialog.getByRole('tab', { name: 'Clearance Overrides & Pad Connections' }).click();
  await dialog.getByLabel('Pad clearance:').fill('0.3');
  await dialog.getByLabel('Solder paste clearance:').fill('-0.1mm - 5%');
  await dialog.getByLabel('Pad connection to zones:').selectOption('Thermal relief');
  await dialog.getByRole('tab', { name: '3D Models' }).click();
  await dialog.getByLabel('Rotation Z').fill('90');
  await dialog.getByLabel('Offset X').fill('0.1in');
  await dialog.getByLabel('Opacity').fill('50');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });

  const item = await agent.call('get_item', { board: BOARD, id });
  const values = Object.fromEntries(
    (item.properties as { name: string; value: string }[]).map((p) => [p.name, p.value]),
  );
  expect(values).toMatchObject({
    'Position Y': '100',
    Height: '3',
    'Footprint Type': 'SMD',
    'Exclude From Simulation': 'true',
    'Exclude From Bill of Materials': 'true',
    'Exclude From Position Files': 'true',
    'Not in Schematic': 'true',
    'Do not Populate': 'true',
    'Clearance Override': '0.3',
    'Solderpaste Margin Override': '-0.1',
    'Solderpaste Margin Ratio Override': '-0.05',
    'Zone Connection Style': 'Thermal reliefs',
    MPN: 'LM7805',
  });
  expect(item.footprint.models[0]).toMatchObject({
    rotation: [0, 0, -90],
    offset: [2.54, 0, 0],
    opacity: 0.5,
  });
});
