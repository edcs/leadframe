// SPDX-License-Identifier: GPL-3.0-or-later
// The footprint chooser and placing what it gives.
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Page } from '@playwright/test';

import { expect, openApp, revText, test, type Served } from './support';

const pair = resolve(dirname(fileURLToPath(import.meta.url)), '../../corpus/edits/search-r-0805');

/** A project with libraries of its own, so no KiCad install is needed. */
const own = () => test.use({ fixture: 'chooser' });

const open = (page: Page, served: Served) => openApp(page, served, 'chooser.kicad_pcb');

const chooser = (page: Page) => page.getByRole('dialog', { name: 'Footprint Chooser' });
const search = (page: Page) => chooser(page).getByRole('textbox', { name: 'Search footprints' });
const rows = (page: Page) => chooser(page).getByRole('treeitem');
const selectedRow = (page: Page) => chooser(page).locator('[role="treeitem"][aria-selected="true"]');

const placing = (page: Page) =>
  page.evaluate(() => (window as any).__leadframe.store.mover.moving() as boolean);

/** The footprints placed from a library, which keep the library's reference. */
const placed = (page: Page) =>
  page.evaluate(() =>
    (window as any).__leadframe.viewer.footprints().filter((f: any) => f.reference === 'REF**'),
  ) as Promise<{ x: number; y: number; angle: number; layer: string }[]>;

/** A pixel of the page part of the way across the board, and the board point under it. */
const spotAt = (page: Page, across: number, down: number) =>
  page.evaluate(
    ([across, down]) => {
      const r = document.querySelector('canvas')!.getBoundingClientRect();
      const [px, py] = [Math.round(r.width * across), Math.round(r.height * down)];
      const dpr = window.devicePixelRatio || 1;
      const at = (window as any).__leadframe.viewer.cursor(px * dpr, py * dpr, '');
      return { px: r.left + px, py: r.top + py, x: at.x as number, y: at.y as number };
    },
    [across, down],
  );

/** Chooses R_0603 by its name, leaving it under the pointer. */
async function chooseR0603(page: Page) {
  await page.keyboard.press('a');
  await pickR0603(page);
}

/** Picks R_0603 in the chooser that is open. */
async function pickR0603(page: Page) {
  await expect(search(page)).toBeFocused();
  await page.keyboard.type('R_0603');
  await expect(selectedRow(page)).toHaveAttribute('data-lib-id', 'Resistor_SMD:R_0603_1608Metric');
  await page.keyboard.press('Enter');
  await expect(chooser(page)).toBeHidden();
  await expect.poll(() => placing(page)).toBe(true);
}

test.describe('with the project’s own libraries', () => {
  own();

  test('a_places_r_0603_where_clicked_turned_by_r', async ({ page, served }) => {
    await open(page, served);
    await chooseR0603(page);
    const to = await spotAt(page, 0.3, 0.3);
    await page.mouse.move(to.px, to.py);
    await page.keyboard.press('r');
    await expect(revText(page)).toHaveText('rev 0');
    await page.mouse.click(to.px, to.py);
    await expect(revText(page)).toHaveText('rev 1');
    const [first] = await placed(page);
    expect(Math.abs(first.x - to.x)).toBeLessThan(0.01);
    expect(Math.abs(first.y - to.y)).toBeLessThan(0.01);
    expect(first.angle).toBeCloseTo(90, 3);
    expect(first.layer).toBe('F.Cu');

    // Nothing is held now: the next click opens the chooser, and F turns over what it gives.
    expect(await placing(page)).toBe(false);
    const next = await spotAt(page, 0.6, 0.3);
    await page.mouse.click(next.px, next.py);
    await pickR0603(page);
    await page.mouse.move(next.px, next.py);
    await page.keyboard.press('f');
    await page.mouse.click(next.px, next.py);
    await expect(revText(page)).toHaveText('rev 2');
    const second = (await placed(page)).find((f) => Math.abs(f.x - next.x) < 0.01)!;
    expect(second.layer).toBe('B.Cu');
  });

  test('esc_ends_placing', async ({ page, served }) => {
    await open(page, served);
    await chooseR0603(page);
    const to = await spotAt(page, 0.3, 0.3);
    await page.mouse.move(to.px, to.py);
    // The first Esc drops the footprint and leaves the tool on.
    await page.keyboard.press('Escape');
    expect(await placing(page)).toBe(false);
    await page.mouse.click(to.px, to.py);
    await expect(search(page)).toBeFocused();
    await expect(revText(page)).toHaveText('rev 0');

    // Cancelling the chooser stays in the tool.
    await page.keyboard.press('Escape');
    await expect(chooser(page)).toBeHidden();
    await page.mouse.click(to.px, to.py);
    await expect(chooser(page)).toBeVisible();
    await chooser(page).getByRole('button', { name: 'Cancel' }).click();
    await expect(chooser(page)).toBeHidden();

    // With nothing held, Esc ends it.
    await page.keyboard.press('Escape');
    await page.mouse.click(to.px, to.py);
    await expect(chooser(page)).toBeHidden();
    await expect(revText(page)).toHaveText('rev 0');
    expect(await placed(page)).toEqual([]);
  });

  test('the_tree_lists_libraries_and_keys_go_to_the_search_box', async ({ page, served }) => {
    await open(page, served);
    await page.getByRole('menuitem', { name: 'Place' }).click();
    await page.getByRole('menuitem', { name: /Add Footprint/ }).click();
    // By name, closed, and the one that doesn't load says why.
    await expect(rows(page)).toHaveCount(2);
    await expect(rows(page).first()).toContainText('Gone');
    await expect(rows(page).first()).toContainText('not found');
    await expect(chooser(page).getByText('No footprint selected')).toBeVisible();

    await rows(page).nth(1).dblclick();
    await expect(rows(page)).toHaveCount(3);
    await rows(page).nth(2).click();
    const details = chooser(page).getByRole('region', { name: 'Footprint details' });
    await expect(details).toContainText('Resistor 0603 for the browser tests');
    await expect(details.getByRole('link')).toHaveAttribute('href', 'https://example.com/r0603.pdf');
    await expect(details).toContainText('Pads');
    await expect(chooser(page).getByLabel('Footprint preview')).toBeVisible();
    await expect(chooser(page).getByText('No footprint selected')).toBeHidden();

    // The board's keys are letters here, and the first Esc only clears them.
    await search(page).focus();
    await page.keyboard.type('arf');
    await expect(search(page)).toHaveValue('arf');
    await expect(rows(page)).toHaveCount(0);
    await expect(revText(page)).toHaveText('rev 0');
    await page.keyboard.press('Escape');
    await expect(search(page)).toHaveValue('');
    await expect(chooser(page)).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(chooser(page)).toBeHidden();
    expect(await placing(page)).toBe(false);
  });
});

test('the_top_ten_for_r_0805_match_the_search_pair', async ({ page, served, agent }) => {
  await openApp(page, served);
  const { libraries } = await agent.call('libraries', { action: 'list_libraries' });
  const stock = (libraries as { name: string; loads: boolean; scope: string }[]).some(
    (l) => l.name === 'Resistor_SMD' && l.loads && l.scope === 'global',
  );
  test.skip(!stock, 'KiCad’s footprint libraries aren’t on this machine');
  await page.keyboard.press('a');
  await search(page).fill('R_0805');
  await expect(selectedRow(page)).toBeVisible();
  const expected = readFileSync(join(pair, 'results.txt'), 'utf8').split('\n').filter(Boolean);
  const found = chooser(page).locator('[role="treeitem"][data-lib-id]');
  await expect
    .poll(async () =>
      (await found.evaluateAll((all) => all.map((e) => e.getAttribute('data-lib-id')))).slice(0, 10),
    )
    .toEqual(expected);
});
