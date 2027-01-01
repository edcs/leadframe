// SPDX-License-Identifier: GPL-3.0-or-later
// Board Setup's Embedded Files page, on the pic_programmer demo board.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test } from './support';

async function openPage(page: Page) {
  await page.getByRole('menuitem', { name: 'File' }).click();
  await page.getByRole('menuitem', { name: 'Board Setup…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Board Setup' });
  await dialog.getByRole('button', { name: 'Embedded Files', exact: true }).click();
  return dialog;
}

test('a_file_chosen_in_the_page_is_embedded_on_ok', async ({ page, served }) => {
  await openApp(page, served);
  let dialog = await openPage(page);
  // Larger than a command of the page's other edits ever is.
  const datasheet = Buffer.alloc(2 * 1024 * 1024);
  for (let i = 0, x = 1; i < datasheet.length; i++) {
    x = (Math.imul(x, 1664525) + 1013904223) >>> 0;
    datasheet[i] = x >>> 24;
  }
  await dialog
    .getByLabel('Add embedded file')
    .setInputFiles({ name: 'sheet.pdf', mimeType: 'application/pdf', buffer: datasheet });
  await expect(dialog.getByRole('cell', { name: 'kicad-embed://sheet.pdf' })).toBeVisible();
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1');
  await page.keyboard.press('Control+S');
  const saved = () => readFileSync(join(served.project, BOARD), 'utf8');
  await expect.poll(saved).toContain('(name "sheet.pdf")');
  expect(saved()).toContain('(type datasheet)');

  // The same name again asks what to do with it, and removing it drops it.
  dialog = await openPage(page);
  const file = { name: 'sheet.pdf', mimeType: 'application/pdf', buffer: Buffer.from('new') };
  await dialog.getByLabel('Add embedded file').setInputFiles(file);
  const question = dialog.getByRole('alertdialog', { name: 'Embedded File Conflict' });
  await question.getByRole('button', { name: 'Reuse Existing' }).click();
  await expect(question).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Remove embedded file sheet.pdf' }).click();
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 2');
  await page.keyboard.press('Control+S');
  await expect.poll(saved).not.toContain('sheet.pdf');
});
