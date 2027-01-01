// SPDX-License-Identifier: GPL-3.0-or-later
// Copy, cut and paste through the system clipboard, on the pic_programmer demo board.
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, spot, test } from './support';

const corpus = resolve(dirname(fileURLToPath(import.meta.url)), '../../corpus/edits');

test.beforeEach(async ({ context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
});

const select = (page: Page, reference: string) =>
  page.evaluate((reference) => {
    const { viewer, store } = (window as any).__leadframe;
    store.select([viewer.footprints().find((f: any) => f.reference === reference).id]);
  }, reference);

/** The footprints with a reference, as the viewer has them. */
const footprints = (page: Page, reference: string) =>
  page.evaluate(
    (reference) =>
      (window as any).__leadframe.viewer.footprints().filter((f: any) => f.reference === reference),
    reference,
  ) as Promise<{ id: string; x: number; y: number; angle: number }[]>;

/** A pixel of the page towards the board's corner, and the board point under it. */
const target = (page: Page) =>
  page.evaluate(() => {
    const canvas = document.querySelector('canvas')!;
    const r = canvas.getBoundingClientRect();
    const [px, py] = [Math.round(r.width * 0.3), Math.round(r.height * 0.3)];
    const dpr = window.devicePixelRatio || 1;
    const at = (window as any).__leadframe.viewer.cursor(px * dpr, py * dpr, '');
    return { px: r.left + px, py: r.top + py, x: at.x as number, y: at.y as number };
  });

const clipboard = (page: Page) => page.evaluate(() => navigator.clipboard.readText());

const pasting = (page: Page) =>
  page.evaluate(() => (window as any).__leadframe.store.mover.moving() as boolean);

/** Copies (or cuts) a footprint with the pointer on its anchor, and waits for its text. */
async function copyAt(page: Page, reference: string, key = 'Control+c') {
  await select(page, reference);
  const at = await spot(page, reference);
  await page.mouse.move(at.px, at.py);
  await page.evaluate(() => navigator.clipboard.writeText(''));
  await page.keyboard.press(key);
  await expect.poll(() => clipboard(page)).toContain('(footprint');
  await expect(page.getByRole('status').filter({ hasText: 'Selection copied' })).toBeVisible();
  return at;
}

test('ctrl_c_then_ctrl_v_pastes_a_copy_where_clicked_with_r_applied', async ({ page, served }) => {
  await openApp(page, served);
  const from = await copyAt(page, 'U1');
  const to = await target(page);
  await page.mouse.move(to.px, to.py);
  await page.keyboard.press('Control+v');
  await expect.poll(() => pasting(page)).toBe(true);
  await page.keyboard.press('r');
  await expect(revText(page)).toHaveText('rev 0');
  await page.mouse.click(to.px, to.py);
  await expect(revText(page)).toHaveText('rev 1');
  const both = await footprints(page, 'U1');
  expect(both).toHaveLength(2);
  const copy = both.find((f) => Math.abs(f.x - from.x) > 1 || Math.abs(f.y - from.y) > 1)!;
  // The copy's origin was U1's anchor, under the pointer, so it lands where clicked.
  expect(Math.abs(copy.x - to.x)).toBeLessThan(0.01);
  expect(Math.abs(copy.y - to.y)).toBeLessThan(0.01);
  expect((((copy.angle - from.angle) % 360) + 360) % 360).toBeCloseTo(90, 3);
  expect(await pasting(page)).toBe(false);
});

test('paste_special_remove_references_makes_them_ref_star', async ({ page, served }) => {
  await openApp(page, served);
  await copyAt(page, 'U1');
  const to = await target(page);
  await page.mouse.move(to.px, to.py);
  await page.keyboard.press('Control+Shift+V');
  const dialog = page.getByRole('dialog', { name: 'Paste Special' });
  await expect(
    dialog.getByRole('radio', { name: /Keep existing reference designators/ }),
  ).toBeChecked();
  await expect(
    dialog.getByRole('radio', { name: /Keep existing reference designators/ }),
  ).toBeFocused();
  await dialog.getByRole('radio', { name: /Clear reference designators/ }).check();
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect.poll(() => pasting(page)).toBe(true);
  await page.mouse.click(to.px, to.py);
  await expect(revText(page)).toHaveText('rev 1');
  expect(await footprints(page, 'REF**')).toHaveLength(1);
  expect(await footprints(page, 'U1')).toHaveLength(1);
});

test('ctrl_x_removes_the_items_and_ctrl_v_brings_them_back', async ({ page, served }) => {
  await openApp(page, served);
  const from = await copyAt(page, 'U1', 'Control+x');
  await expect(revText(page)).toHaveText('rev 1');
  expect(await footprints(page, 'U1')).toHaveLength(0);
  await page.mouse.move(from.px, from.py);
  await page.keyboard.press('Control+v');
  await expect.poll(() => pasting(page)).toBe(true);
  await page.mouse.click(from.px, from.py);
  await expect(revText(page)).toHaveText('rev 2');
  const [back] = await footprints(page, 'U1');
  // Within a pixel of where it was.
  expect(Math.hypot(back.x - from.x, back.y - from.y)).toBeLessThan(0.5);
  expect(back.angle).toBeCloseTo(from.angle, 3);
});

/** A board file's top-level items without their UUIDs, in an order of their own. */
function items(text: string): string[] {
  return text
    .split(/\n(?=\t\()/)
    .map((block) => block.replace(/^\s*\(uuid "[^"]+"\)\n/gm, '').trim())
    .filter((block) => /^\((footprint|segment|arc|via|zone|gr_|net )/.test(block))
    .sort();
}

test('text_copied_from_kicad_pastes', async ({ page, served, agent }) => {
  const text = readFileSync(join(corpus, 'copy-footprint-track/copy.txt'), 'utf8');
  await openApp(page, served);
  await page.evaluate((text) => navigator.clipboard.writeText(text), text);
  const to = await target(page);
  await page.mouse.move(to.px, to.py);
  await page.keyboard.press('Control+v');
  await expect.poll(() => pasting(page)).toBe(true);
  await page.mouse.click(to.px, to.py);
  await expect(revText(page)).toHaveText('rev 1');
  await expect
    .poll(() => page.evaluate(() => (window as any).__leadframe.store.viewer.footprints().length))
    .toBeGreaterThan(0);
  const [pasted] = await footprints(page, 'R302');
  const added = await page.evaluate(() => {
    const { store } = (window as any).__leadframe;
    let ids: string[] = [];
    store.selection.subscribe((s: string[]) => (ids = s))();
    return ids;
  });
  expect(added.length).toBeGreaterThan(1);
  // The pair's KiCad side leaves R302 at (150, 60).
  await agent.call('transform_items', {
    action: 'move_items',
    board: BOARD,
    ids: added,
    dx: 150 - pasted.x,
    dy: 60 - pasted.y,
  });
  await agent.call('save', { board: BOARD });
  const ours = items(readFileSync(join(served.project, BOARD), 'utf8'));
  const kicad = items(readFileSync(join(corpus, 'paste-kicad-copy/after.kicad_pcb'), 'utf8'));
  expect(kicad.length).toBeGreaterThan(100);
  expect(ours).toEqual(kicad);
});
