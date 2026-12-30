// SPDX-License-Identifier: GPL-3.0-or-later
// The text, text box and dimension dialogs, on the pic_programmer demo board.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test, type Agent } from './support';

const TEXT = `(gr_text "Leadframe" (at 100 60 0) (layer "F.SilkS")
  (effects (font (size 1.5 1.5) (thickness 0.3))))`;
const TEXT_BOX = `(gr_text_box "one" (start 100 70) (end 130 80) (layer "F.SilkS")
  (effects (font (size 1.5 1.5) (thickness 0.3)) (justify left top))
  (border yes) (stroke (width 0.15) (type solid)))`;
const DIMENSION = `(dimension (type aligned) (layer "Dwgs.User") (pts (xy 100 90) (xy 130 90))
  (height 5)
  (format (prefix "") (suffix "") (units 3) (units_format 1) (precision 4))
  (style (thickness 0.15) (arrow_length 1.27) (text_position_mode 0) (extension_height 0.58642)
    (extension_offset 0.5) (keep_text_aligned yes))
  (gr_text "30" (at 115 93.85 0) (layer "Dwgs.User")
    (effects (font (size 1 1) (thickness 0.15)))))`;

const values = async (agent: Agent, id: string) => {
  const item = await agent.call('get_item', { board: BOARD, id });
  return Object.fromEntries(
    (item.properties as { name: string; value: string }[]).map((p) => [p.name, p.value]),
  );
};

/** Adds an item as an agent would, selects it and presses E. */
async function openOn(page: Page, agent: Agent, sexpr: string, title: string) {
  const added = await agent.call('add_items', { board: BOARD, items: [{ sexpr }] });
  const id = (added.added as string[])[0];
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  await page.evaluate((id) => (window as any).__leadframe.store.select([id]), id);
  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: title });
  await expect(dialog).toBeVisible();
  return { dialog, id };
}

test('e_on_a_text_opens_the_dialog_and_ok_sets_size_and_justification', async ({
  page,
  served,
  agent,
}) => {
  await openApp(page, served);
  const { dialog, id } = await openOn(page, agent, TEXT, 'Text Properties');
  await dialog.getByLabel('Width:').fill('2');
  await dialog.getByLabel('Height:').fill('100mil');
  await dialog
    .getByRole('radiogroup', { name: 'Horizontal justification' })
    .getByLabel('Right')
    .check();
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect(await values(agent, id)).toMatchObject({
    Width: '2',
    Height: '2.54',
    'Horizontal Justification': 'Right',
    Thickness: '0.3',
    Text: 'Leadframe',
  });
});

test('enter_breaks_a_text_boxs_line_and_ctrl_enter_is_ok', async ({ page, served, agent }) => {
  await openApp(page, served);
  const { dialog, id } = await openOn(page, agent, TEXT_BOX, 'Text Box Properties');
  const text = dialog.getByLabel('Text:', { exact: true });
  await expect(text).toHaveValue('one');
  await text.press('End');
  await text.press('Enter');
  await text.pressSequentially('"two"');
  await text.press('Shift+Enter');
  await text.pressSequentially('three');
  await expect(dialog).toBeVisible();
  await dialog.getByLabel('Border style:').selectOption('Dashed');
  await dialog.getByLabel('Border width:').fill('0.3');
  await text.press('Control+Enter');
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect(await values(agent, id)).toMatchObject({
    Text: 'one\n{dblquote}two{dblquote}\nthree',
    'Border Style': 'Dashed',
    'Border Width': '0.3',
  });
});

test('the_server_takes_what_the_dimension_dialog_sends', async ({ page, served, agent }) => {
  await openApp(page, served);
  const { dialog, id } = await openOn(page, agent, DIMENSION, 'Dimension Properties');
  await expect(dialog.getByLabel('Value:')).toBeDisabled();
  await dialog.getByLabel('Value mode:').selectOption('Arbitrary');
  await dialog.getByLabel('Value:').fill('about 30');
  await dialog.getByLabel('Units:').selectOption('Millimeters');
  await dialog.getByLabel('Units format:').selectOption('1234 (mm)');
  await dialog.getByLabel('Precision:').selectOption('0.00');
  await dialog.getByLabel('Arrow direction:').selectOption('Inward');
  await dialog.getByLabel('Extension line overshoot:').fill('1');
  await dialog.getByLabel('Position mode:').selectOption('Inline');
  await dialog.getByLabel('Keep aligned with dimension').uncheck();
  await dialog.getByLabel('Orientation:').fill('90');
  await dialog.getByLabel('Auto thickness').check();
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  expect(await values(agent, id)).toMatchObject({
    'Value Mode': 'Arbitrary',
    Value: 'about 30',
    Units: 'Millimeters',
    'Units Format': '1234.0 (mm)',
    Precision: '0.00',
    'Arrow Direction': 'Inward',
    'Extension Line Overshoot': '1',
    'Text Position': 'Inline',
    'Keep Aligned with Dimension': 'false',
    Orientation: '90',
    'Auto Thickness': 'true',
  });
});

/** The `(at x y)` of U1's Value field, which the file writes in the footprint's frame. */
const valueOffset = async (agent: Agent) => {
  const item = await agent.call('get_item', { board: BOARD, id: 'U1' });
  const at = /\(property "Value" "[^"]*"\s*\(at (\S+) ([^\s)]+)/.exec(item.sexpr as string)!;
  return [Number(at[1]), Number(at[2])];
};

test('a_fields_offset_is_in_the_frame_of_its_turned_and_flipped_footprint', async ({
  page,
  served,
  agent,
}) => {
  await openApp(page, served);
  // Turned, then on the back.
  await agent.call('set_properties', { board: BOARD, ids: ['U1'], properties: { Orientation: 30 } });
  await agent.call('set_properties', { board: BOARD, ids: ['U1'], properties: { Layer: 'B.Cu' } });
  await expect(revText(page)).toHaveText('rev 2', { timeout: 2000 });
  await page.evaluate(() => {
    const { viewer, store } = (window as any).__leadframe;
    const footprint = viewer.footprints().find((f: any) => f.reference === 'U1').id;
    const id = viewer.describe(footprint, '').fields.find((f: any) => f.name === 'Value').id;
    store.select([id]);
  });
  const before = await valueOffset(agent);

  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: 'Footprint Value Properties' });
  const x = dialog.getByLabel('Offset X:');
  const y = dialog.getByLabel('Offset Y:');
  expect([Number(await x.inputValue()), Number(await y.inputValue())]).toEqual(before);
  await x.fill('3');
  await y.fill('-2');
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 3', { timeout: 2000 });
  const after = await valueOffset(agent);
  expect(after[0]).toBeCloseTo(3, 4);
  expect(after[1]).toBeCloseTo(-2, 4);
});
