// SPDX-License-Identifier: GPL-3.0-or-later
// Board Setup, on the pic_programmer demo board and the corpus's four-layer board.
import { cpSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test } from './support';

const corpus = resolve(dirname(fileURLToPath(import.meta.url)), '../../corpus/edits/setup-stackup');

async function openSetup(page: Page, title: string) {
  await page.getByRole('menuitem', { name: 'File' }).click();
  await page.getByRole('menuitem', { name: 'Board Setup…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Board Setup' });
  await dialog.getByRole('button', { name: title, exact: true }).click();
  return dialog;
}

/** The list from `(name` to the parenthesis that closes it. */
function list(text: string, name: string): string {
  const start = text.indexOf(`(${name}\n`);
  let depth = 0;
  for (let at = start; at < text.length; at++) {
    if (text[at] === '(') depth++;
    else if (text[at] === ')' && --depth === 0) return text.slice(start, at + 1);
  }
  throw new Error(`no ${name} list`);
}

test('changing_the_copper_count_to_four_adds_layers_and_one_undo_takes_them_back', async ({
  page,
  served,
  agent,
}) => {
  await openApp(page, served);
  const copper = async () =>
    (await agent.call('board_summary', { board: BOARD })).copper_layers as number;
  expect(await copper()).toBe(2);
  const stackup = async () =>
    (await agent.call('board_setup', { action: 'get_board_setup', board: BOARD, page: 'physical_stackup' }))
      .fields;
  const before = await stackup();
  const dialog = await openSetup(page, 'Physical Stackup');
  await dialog.getByLabel('Copper layers:').selectOption('4');
  // The new layers are there to edit before OK.
  await expect(dialog.getByLabel('Dielectric 3 thickness')).toBeVisible();
  await expect(dialog.getByText('Board thickness from stackup: 1.6 mm')).toBeVisible();
  await dialog.getByLabel('In1.Cu thickness').fill('0.018');
  const spread = Number(await dialog.getByLabel('Dielectric 2 thickness').inputValue());
  await dialog.getByRole('button', { name: 'Board Editor Layers' }).click();
  await expect(dialog.getByLabel('In2.Cu name')).toHaveValue('In2.Cu');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1');
  expect(await copper()).toBe(4);
  const layers = page.getByRole('region', { name: 'Layers' });
  await expect(layers.getByText('In2.Cu', { exact: true })).toBeVisible();
  const row = async (layer: string) =>
    (await stackup()).layers.find((r: { layer: string }) => r.layer === layer);
  expect((await row('In1.Cu')).thickness).toBe(0.018);
  expect((await row('Dielectric 2')).thickness).toBe(spread);
  // The outer dielectric was the two-layer board's core; with four layers it is prepreg.
  expect((await row('Dielectric 1')).type).toBe('PrePreg');

  await page.keyboard.press('Control+Z');
  await expect(revText(page)).toHaveText('rev 2');
  expect(await copper()).toBe(2);
  expect(await stackup()).toEqual(before);
  await expect(layers.getByText('In2.Cu', { exact: true })).toHaveCount(0);
});

test('a_stackup_thickness_change_saves_and_kicad_reads_it', async ({ page, served }) => {
  for (const ext of ['kicad_pcb', 'kicad_pro']) {
    cpSync(join(corpus, `before.${ext}`), join(served.project, `stackup.${ext}`));
  }
  // The board has no footprints for `openApp` to wait for.
  await page.goto(`${served.url}/?debug&board=stackup.kicad_pcb`);
  await expect(revText(page)).toHaveText('rev 0');
  const dialog = await openSetup(page, 'Physical Stackup');
  // The changes `corpus/edits/setup-stackup` made in KiCad's dialog.
  await dialog.getByLabel('Impedance controlled').check();
  await dialog.getByLabel('F.Mask color').selectOption('Black');
  await dialog.getByLabel('F.SilkS color').selectOption('White');
  await dialog.getByLabel('In1.Cu thickness').fill('0.018');
  await dialog.getByLabel('Dielectric 2 material').fill('FR408HR');
  await dialog.getByLabel('Dielectric 2 thickness').fill('1.2mm');
  await dialog.getByLabel('Dielectric 2 epsilon_r').fill('3.66');
  await dialog.getByLabel('Dielectric 2 color', { exact: true }).selectOption('FR4 natural');

  // A value KiCad refuses keeps the dialog open, on the page that holds it.
  await dialog.getByLabel('Dielectric 2 loss_tan').fill('-1');
  // Text a box can't read stays as typed while the rest of its row changes, and stops OK.
  await dialog.getByLabel('Dielectric 2 spec_freq', { exact: true }).fill('1e');
  await dialog.getByLabel('Dielectric 2 locked').check();
  await dialog.getByLabel('Dielectric 2 locked').uncheck();
  await expect(dialog.getByLabel('Dielectric 2 spec_freq', { exact: true })).toHaveValue('1e');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog.getByRole('alert')).toContainText('is not a number');
  await dialog.getByLabel('Dielectric 2 spec_freq', { exact: true }).fill('1');
  await dialog.getByRole('button', { name: 'Board Finish' }).click();
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog.getByRole('alert')).toContainText('Incorrect value for Loss tg');
  await expect(dialog.getByLabel('Dielectric 2 loss_tan')).toBeVisible();
  await expect(revText(page)).toHaveText('rev 0');
  await dialog.getByLabel('Dielectric 2 loss_tan').fill('0.02');

  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1');
  await page.keyboard.press('Control+S');
  await expect(page.getByText('Saved.')).toBeVisible();

  const saved = readFileSync(join(served.project, 'stackup.kicad_pcb'), 'utf8');
  const kicad = readFileSync(join(corpus, 'after.kicad_pcb'), 'utf8');
  expect(list(saved, 'stackup')).toBe(list(kicad, 'stackup'));
  expect(list(saved, 'general')).toBe(list(kicad, 'general'));
});
