// SPDX-License-Identifier: GPL-3.0-or-later
// The Properties panel edits every property it shows: on the property tests' kitchen-sink
// board, one item of every kind, each row that isn't read-only given a new value through its
// editor, the value read back with `get_item`, then undone. A row that refuses every value
// passes only when it is one of the deliberate refusals below and says why.
import type { Locator, Page } from '@playwright/test';

import { expect, revText, test } from './support';

const SOURCE = 'qa/data/pcbnew/api_kitchen_sink.kicad_pcb';
const BOARD = 'api_kitchen_sink.kicad_pcb';

test.use({ source: SOURCE });

interface Info {
  name: string;
  type: string;
  choices: string[];
  read_only: boolean;
}

const properties = (page: Page) => page.getByRole('region', { name: 'Properties' });
const notice = (page: Page) => page.locator('.notice');

const revision = async (page: Page) => Number((await revText(page).textContent())!.replace('rev ', ''));

/** One item of every kind the board has, by kind. */
const kinds = (page: Page) =>
  page.evaluate(() => {
    const { viewer } = (window as any).__leadframe;
    const first = new Map<string, string>();
    for (const item of viewer.find(JSON.stringify({ limit: 10000 }), '').items) {
      if (!first.has(item.kind)) first.set(item.kind, item.id);
    }
    return [...first];
  });

/** What the panel shows for the selected item: each row's name, as the panel orders them. */
const rows = (page: Page) =>
  properties(page)
    .locator('dd[data-property]')
    .evaluateAll((all) => all.map((dd) => dd.getAttribute('data-property')!));

const infos = (page: Page, id: string) =>
  page.evaluate(
    (id) => (window as any).__leadframe.viewer.describe_properties(id, '').properties as Info[],
    id,
  );

/** The property's value as `get_item` gives it, from the browser's copy of the board, which
 * holds what the change sets brought. */
const value = (page: Page, id: string, name: string) =>
  page.evaluate(
    ([id, name]) =>
      ((window as any).__leadframe.viewer.describe(id, '').properties as { name: string; value: string }[]).find(
        (p) => p.name === name,
      )?.value as string | undefined,
    [id, name],
  );

/** A net of the board other than `not`. */
const otherNet = (page: Page, not: string | undefined) =>
  page.evaluate(
    (not) =>
      ((window as any).__leadframe.viewer.nets(null).nets as { name: string }[])
        .map((n) => n.name)
        .find((n) => n !== '' && n !== not)!,
    not,
  );

/** The values to try, in order, for a property: KiCad's field takes the first, and the
 * others stand in where an item refuses it (a ratio already at its top, a choice the item's
 * other settings rule out). */
async function candidates(page: Page, info: Info, now: string | undefined): Promise<string[]> {
  const n = Number(now === undefined || now === '' ? 0 : now);
  switch (info.type) {
    case 'bool':
      return [now === 'true' ? 'false' : 'true'];
    case 'choice':
    case 'layer':
      return info.choices.filter((c) => c !== now);
    case 'length':
    case 'coord':
      return [String(round(n + 0.1)), String(round(n - 0.1))];
    case 'angle':
      return [String(round(n + 10)), String(round(n - 10))];
    case 'int':
      return [String(n + 1), String(n - 1)];
    case 'float':
    case 'ratio':
      return [String(round(n + 0.1)), String(round(n - 0.1))];
    case 'net':
      return [await otherNet(page, now)];
    default:
      return [`${now ?? ''}x`];
  }
}

/** Rows that refuse every value on purpose, by kind and name, with words the refusal holds.
 * Each is a deliberate difference from KiCad, listed where its property is ported. */
const REFUSED: Record<string, string> = {
  // Rescaling a footprint's children isn't ported.
  'footprint Scale X': 'footprint editor',
  'footprint Scale Y': 'footprint editor',
  // The board file keeps no lock for a point, nor a net for a text box.
  'point Locked': 'no lock in the board file',
  'text_box Net': 'no net in the board model',
  // Laying a generated table out again, and choosing the spans of the board's holes, change
  // more than the item.
  'drill_chart Row Height': 'board-wide tools',
  'drill_chart Font Name': 'board-wide tools',
  'drill_chart Font Size': 'board-wide tools',
  'drill_map Hole Span': 'board-wide tools',
  // The board has two copper layers, so a via's only other layer is the one at its other end,
  // which KiCad refuses too.
  'via Layer Top': 'cannot be the same',
  'via Layer Bottom': 'cannot be the same',
};

/** Rows that KiCad's own setter leaves unchanged for the item tried, by kind and name, with the
 * reason. */
const UNCHANGED: Record<string, string> = {
  // `PADSTACK::SetBackdrillMode` makes a backdrill 1.1 times the hole, and this surface-mount
  // pad has no hole, so the mode stays as it was, as in KiCad.
  'pad Backdrill Mode': 'the pad has no hole',
};

/** How long an editor may take to accept input. */
const ACT = 5000;

const round = (n: number) => Math.round(n * 1e6) / 1e6;

/** Whether `get_item`'s value is the one entered. */
function same(info: Info, got: string | undefined, want: string): boolean {
  if (got === undefined) return false;
  if (info.type === 'angle') {
    const d = (((Number(got) - Number(want)) % 360) + 360) % 360;
    return Math.min(d, 360 - d) < 1e-4;
  }
  if (['length', 'coord', 'int', 'float', 'ratio'].includes(info.type)) {
    return Math.abs(Number(got) - Number(want)) < 1e-4;
  }
  return got === want;
}

/** Enters a value through the row's editor, as a person would. */
async function enter(page: Page, dd: Locator, info: Info, want: string) {
  switch (info.type) {
    case 'bool':
      await dd.getByRole('checkbox').click({ timeout: ACT });
      return;
    case 'choice':
    case 'layer':
      await dd.locator('select').selectOption(want, { timeout: ACT });
      return;
    case 'net': {
      const input = dd.getByRole('combobox');
      await input.fill(want, { timeout: ACT });
      await input.press('Enter', { timeout: ACT });
      return;
    }
    default: {
      const input = dd.locator('input, textarea').first();
      await input.fill(want, { timeout: ACT });
      if ((await input.evaluate((e) => e.tagName)) === 'TEXTAREA') await input.blur();
      else await input.press('Enter', { timeout: ACT });
    }
  }
}

/** Leaves the panel's fields, so the board's keys reach the board. */
const leaveFields = (page: Page) =>
  page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());

test('the_panel_edits_every_property_it_shows', async ({ page, served }) => {
  test.setTimeout(900_000);
  await page.goto(`${served.url}/?debug&board=${BOARD}`);
  await page.waitForFunction(() => (window as any).__leadframe?.viewer.footprints().length > 0);
  await expect(revText(page)).toHaveText('rev 0');

  const failed: string[] = [];
  let edited = 0;
  for (const [kind, id] of await kinds(page)) {
    await page.evaluate((id) => (window as any).__leadframe.store.select([id]), id);
    await expect(properties(page).locator('dd[data-property]').first()).toBeVisible();
    // A locked item refuses every change but its lock: it is unlocked in the panel first, and
    // locked again by an undo at the end.
    const locked = (await value(page, id, 'Locked')) === 'true';
    if (locked) {
      const before = await revision(page);
      await properties(page).getByRole('checkbox', { name: 'Locked' }).click();
      await expect(revText(page)).toHaveText(`rev ${before + 1}`);
    }
    const byName = new Map((await infos(page, id)).map((i) => [i.name, i]));
    for (const name of await rows(page)) {
      const info = byName.get(name);
      // Rows of the panel's own (Segment Length, Fill Out of Date) are read-only.
      if (!info || info.read_only) continue;
      const dd = properties(page).locator(`dd[data-property="${name}"]`).first();
      if ((await dd.locator('input, select, textarea').count()) === 0) continue;
      const now = await value(page, id, name);
      let took: string | null = null;
      const tried: string[] = [];
      for (const want of await candidates(page, info, now)) {
        const before = await revision(page);
        await page.evaluate(() => (window as any).__leadframe.store.dismiss());
        await enter(page, dd, info, want);
        // Applied, or refused with a message.
        const answered = async () => (await revision(page)) > before || (await notice(page).count()) > 0;
        const until = Date.now() + 5000;
        while (!(await answered()) && Date.now() < until) await page.waitForTimeout(25);
        if ((await revision(page)) > before) {
          const got = await value(page, id, name);
          if (same(info, got, want)) took = want;
          else tried.push(`${want} gave ${got}`);
          await leaveFields(page);
          await page.keyboard.press('Control+z');
          await expect(revText(page)).toHaveText(`rev ${before + 2}`);
          const back = await value(page, id, name);
          if (back !== now) tried.push(`undo gave ${back}`);
          if (took !== null) break;
        } else {
          const said = (await notice(page).count()) > 0 ? await notice(page).first().textContent() : 'nothing changed';
          tried.push(`${want}: ${said}`);
          // A typed value stays in its field until Esc puts the board's back.
          const typed = dd.locator('input:not([type="checkbox"]), textarea');
          if ((await typed.count()) > 0) await typed.first().press('Escape', { timeout: ACT });
          await leaveFields(page);
        }
      }
      console.log(`${kind} ${name}: ${took ?? tried.join('; ')}`);
      const row = `${kind} ${name}`;
      const listed = REFUSED[row] !== undefined || UNCHANGED[row] !== undefined;
      if (listed && took !== null) {
        // The list has to stay exact: a row on it that now takes a value is taken off it.
        failed.push(`${row} is listed as refusing, but took ${took}`);
        continue;
      }
      const meant =
        took === null &&
        ((REFUSED[row] !== undefined && tried.every((t) => t.includes(REFUSED[row]))) ||
          (UNCHANGED[row] !== undefined && tried.every((t) => t.includes(` gave ${now}`))));
      if (meant) continue;
      if (took === null || tried.some((t) => t.startsWith('undo'))) {
        failed.push(`${kind} ${name} (${info.type}, was ${now}): ${tried.join('; ')}`);
      } else edited++;
    }
    if (locked) {
      const before = await revision(page);
      await leaveFields(page);
      await page.keyboard.press('Control+z');
      await expect(revText(page)).toHaveText(`rev ${before + 1}`);
      expect(await value(page, id, 'Locked')).toBe('true');
    }
  }
  console.log(`edited ${edited} properties`);
  expect(failed).toEqual([]);
});
