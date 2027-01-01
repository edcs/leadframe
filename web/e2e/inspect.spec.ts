// SPDX-License-Identifier: GPL-3.0-or-later
// Selecting items in the browser: any item, the pick list where KiCad would ask, and the
// Properties panel, on the pic_programmer demo board in WebGL2.
import type { Page } from '@playwright/test';

import { expect, openApp, REF, test } from './support';

interface Spot {
  /** The page point to click. */
  x: number;
  y: number;
  /** What a click there selects, in KiCad's order. */
  ids: string[];
  labels: string[];
}

/**
 * A point where a click selects exactly one item of `kind`, whose label matches `label`:
 * first at the positions `find` gives for that kind, then anywhere on a grid of the canvas.
 */
function spotFor(page: Page, kind: string, label = ''): Promise<Spot> {
  return page.evaluate(([kind, label]) => {
    const { viewer } = (window as any).__leadframe;
    const canvas = document.querySelector('canvas')!;
    const r = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const at = (px: number, py: number) => {
      const c = viewer.selection_candidates(px, py);
      if (c.items.length !== 1 || c.items[0].kind !== kind) return null;
      if (!new RegExp(label).test(c.items[0].label)) return null;
      return {
        x: r.left + px / dpr,
        y: r.top + py / dpr,
        ids: [c.items[0].id],
        labels: [c.items[0].label],
      };
    };
    const inside = (px: number, py: number) =>
      px > 4 && py > 4 && px < canvas.width - 4 && py < canvas.height - 4;
    const found = viewer.find(JSON.stringify({ kinds: [kind], limit: 500 }), '');
    for (const item of found.items) {
      const p = item.position_mm;
      if (!p) continue;
      const [px, py] = viewer.to_screen(p.x, p.y);
      if (!inside(px, py)) continue;
      const spot = at(px, py);
      if (spot) return spot;
    }
    for (let py = 10; py < canvas.height - 10; py += 6) {
      for (let px = 10; px < canvas.width - 10; px += 6) {
        const spot = at(px, py);
        if (spot) return spot;
      }
    }
    throw new Error(`no spot selects one ${kind}`);
  }, [kind, label]);
}

/** The middle of a track a click there selects alone, with its net, width and length. */
function lonelyTrack(page: Page) {
  return page.evaluate(() => {
    const { viewer } = (window as any).__leadframe;
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    for (const item of viewer.find(JSON.stringify({ kinds: ['track'], limit: 1000 }), '').items) {
      const d = viewer.describe(item.id, '');
      const g = d.geometry;
      if (g.type !== 'segment' || !d.net) continue;
      const length = g.length_mm as number;
      if (length < 5) continue;
      const [px, py] = viewer.to_screen((g.start.x + g.end.x) / 2, (g.start.y + g.end.y) / 2);
      const c = viewer.selection_candidates(px, py);
      if (c.items.length === 1 && c.items[0].id === item.id) {
        return {
          x: r.left + px / dpr,
          y: r.top + py / dpr,
          id: item.id as string,
          net: d.net as string,
          width: g.width_mm as number,
          length,
        };
      }
    }
    throw new Error('no track a click selects alone');
  });
}

/** A point where two tracks meet and a click leaves both to choose from. */
function trackJoint(page: Page): Promise<Spot> {
  return page.evaluate(() => {
    const { viewer } = (window as any).__leadframe;
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const seen = new Set<string>();
    for (const item of viewer.find(JSON.stringify({ kinds: ['track'], limit: 1000 }), '').items) {
      const g = viewer.describe(item.id, '').geometry;
      if (g.type !== 'segment') continue;
      for (const p of [g.start, g.end]) {
        const key = `${p.x},${p.y}`;
        if (!seen.has(key)) {
          seen.add(key);
          continue;
        }
        const [px, py] = viewer.to_screen(p.x, p.y);
        const c = viewer.selection_candidates(px, py);
        if (c.items.length === 2 && c.items.every((i: any) => i.kind === 'track')) {
          return {
            x: r.left + px / dpr,
            y: r.top + py / dpr,
            ids: c.items.map((i: any) => i.id),
            labels: c.items.map((i: any) => i.label),
          };
        }
      }
    }
    throw new Error('no joint between two tracks');
  });
}

/** The first selected item's ID, from the store; null with nothing selected. */
function selected(page: Page): Promise<string | null> {
  return page.evaluate(() => {
    let id: string | null = null;
    (window as any).__leadframe.store.selection.subscribe((v: string[]) => (id = v[0] ?? null))();
    return id;
  });
}

const properties = (page: Page) => page.getByRole('region', { name: 'Properties' });
const row = (page: Page, name: string) => properties(page).locator(`dd[data-property="${name}"]`);

test('select_track_shows_width_and_net', async ({ page, served }) => {
  await openApp(page, served);
  const track = await lonelyTrack(page);
  await page.mouse.click(track.x, track.y);

  expect(await selected(page)).toBe(track.id);
  await expect(properties(page).getByRole('heading', { level: 3 })).toHaveText(`Track ${track.net}`);
  await expect(row(page, 'Net').getByRole('combobox')).toHaveValue(track.net);
  await expect(row(page, 'Width').getByRole('textbox')).toHaveValue(`${track.width} mm`);
  await expect(row(page, 'Segment Length')).toHaveText(`${Number(track.length.toFixed(4))} mm`);
  // No pick list: KiCad selects a lone track outright.
  await expect(page.getByRole('menu')).toHaveCount(0);

  // A click on nothing clears it.
  const box = (await page.locator('canvas').boundingBox())!;
  await page.mouse.click(box.x + 3, box.y + 3);
  expect(await selected(page)).toBeNull();
  await expect(properties(page).getByRole('heading', { level: 3 })).toHaveCount(0);
});

test('pick_list_on_overlap', async ({ page, served }) => {
  await openApp(page, served);
  const joint = await trackJoint(page);
  const menu = page.getByRole('menu');
  const items = menu.getByRole('menuitem');

  // Two tracks meet: KiCad asks which one.
  await page.mouse.click(joint.x, joint.y);
  await expect(menu).toBeVisible();
  const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  await expect(items.nth(0)).toHaveText(new RegExp(`^Track ${escape(joint.labels[0])}`));
  await expect(items.nth(1)).toHaveText(new RegExp(`^Track ${escape(joint.labels[1])}`));
  expect(await selected(page)).toBeNull();

  // The keyboard works in it at once: the arrows move, Enter chooses.
  await expect(items.nth(0)).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(items.nth(1)).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(menu).toHaveCount(0);
  expect(await selected(page)).toBe(joint.ids[1]);
  await expect(properties(page).getByRole('heading', { level: 3 })).toHaveText(/^Track/);

  // Esc closes it and keeps the selection.
  await page.mouse.click(joint.x, joint.y);
  await expect(menu).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  expect(await selected(page)).toBe(joint.ids[1]);

  // A digit chooses its entry, as KiCad's accelerators do; so does a click.
  await page.mouse.click(joint.x, joint.y);
  await page.keyboard.press('1');
  await expect(menu).toHaveCount(0);
  expect(await selected(page)).toBe(joint.ids[0]);
  await page.mouse.click(joint.x, joint.y);
  await items.nth(1).click();
  expect(await selected(page)).toBe(joint.ids[1]);
});

test('properties_for_zone_text_and_via', async ({ page, served }) => {
  await openApp(page, served);
  // A pad with a number, on a net: the pad's number, net, shape, size and drill.
  const cases: [kind: string, label: string, heading: RegExp, rows: string[]][] = [
    // A zone has a layer set; KiCad shows `Layer` only for a copper-thieving zone.
    ['zone', '', /^Zone/, ['Net', 'Priority', 'Clearance']],
    ['text', '', /^Text/, ['Text', 'Layer', 'Thickness', 'Position X']],
    ['via', '', /^Via/, ['Net', 'Diameter', 'Hole', 'Position X']],
    ['pad', '\\.\\w', /^Pad \S+\.\w/, ['Pad Number', 'Net', 'Pad Shape', 'Size X', 'Hole Size X']],
  ];
  for (const [kind, label, heading, names] of cases) {
    const spot = await spotFor(page, kind, label);
    await page.mouse.click(spot.x, spot.y);
    expect(await selected(page), kind).toBe(spot.ids[0]);
    await expect(properties(page).getByRole('heading', { level: 3 })).toHaveText(heading);
    // A value that can be edited is in its field; a read-only one is text.
    for (const name of names) {
      const shown = row(page, name).locator('input, select, .mono:not(.typed)');
      await expect
        .poll(() => shown.first().evaluate((e: any) => e.value ?? e.textContent), {
          message: `${kind} ${name}`,
        })
        .toBeTruthy();
    }
    if (kind === 'zone') await expect(row(page, 'Layer'), 'zone Layer').toHaveCount(0);
  }
  // Only a footprint, or a footprint's child, offers the rotation.
  await expect(properties(page).getByRole('button', { name: /^Rotate \S+ 90/ })).toBeVisible();
});

test('dragging a pad moves its footprint and keeps the pad selected', async ({ page, served, agent }) => {
  await openApp(page, served);
  const spot = await spotFor(page, 'pad', '\\.\\w');
  const owner = spot.labels[0].split('.')[0];
  const before = await agent.footprint(owner);
  await page.mouse.move(spot.x, spot.y);
  await page.mouse.down();
  await page.mouse.move(spot.x + 40, spot.y + 30, { steps: 8 });
  await page.mouse.up();
  await expect(page.locator('footer .rev')).toHaveText('rev 1', { timeout: 2000 });
  const after = await agent.footprint(owner);
  expect(after.position_mm.x).not.toBeCloseTo(before.position_mm.x, 1);
  expect(await selected(page)).toBe(spot.ids[0]);
  await expect(properties(page).getByRole('heading', { level: 3 })).toHaveText(new RegExp(`^Pad ${owner}\\.`));
});

/** The net highlighted, from the store. */
function highlighted(page: Page): Promise<string | null> {
  return page.evaluate(() => {
    let net: string | null = null;
    (window as any).__leadframe.store.highlight.subscribe((v: { net: string } | null) => (net = v?.net ?? null))();
    return net;
  });
}

/** A net with pads, and a footprint reference, from the board itself. */
function someNet(page: Page): Promise<string> {
  return page.evaluate(() => {
    const nets = (window as any).__leadframe.viewer.nets().nets as { name: string; pads: number }[];
    const net = nets.find((n) => n.pads > 1 && /^[A-Za-z]/.test(n.name));
    if (!net) throw new Error('no net with pads');
    return net.name;
  });
}

const search = (page: Page) => page.getByRole('searchbox', { name: 'Search the board' });
const results = (page: Page) => page.getByRole('region', { name: 'Search results' });

test('search_finds_net_and_reference', async ({ page, served }) => {
  await openApp(page, served);
  const net = await someNet(page);

  // A reference: the footprint is listed, and choosing it selects it.
  await search(page).fill(REF);
  await results(page).getByRole('button', { name: new RegExp(`^Footprint ${REF}\\b`) }).click();
  const id = await selected(page);
  expect(id).not.toBeNull();
  await expect(properties(page).getByRole('heading', { level: 3 })).toHaveText(`Footprint ${REF}`);

  // A net name, in any case: the net is listed, and choosing it lights it.
  await search(page).fill(net.toLowerCase());
  await results(page).getByRole('button', { name: new RegExp(`^${net.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`, 'i') }).first().click();
  expect(await highlighted(page)).toBe(net);

  // Esc in the box empties it and brings the tabs back.
  await search(page).press('Escape');
  await expect(search(page)).toHaveValue('');
  await expect(page.getByRole('tab', { name: /^Footprints/ })).toBeVisible();
});

test('choose_net_highlights', async ({ page, served }) => {
  await openApp(page, served);
  const net = await someNet(page);
  await page.getByRole('tab', { name: /^Nets/ }).click();
  const before = await page.locator('canvas').screenshot();
  const button = page.getByRole('list', { name: 'Nets' }).getByRole('button', { name: new RegExp(`^${net.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`) });
  await button.click();
  await expect(button).toHaveAttribute('aria-pressed', 'true');
  expect(await highlighted(page)).toBe(net);
  // The picture changes: the net's copper is brightened and the rest dimmed.
  await expect
    .poll(async () => !(await page.locator('canvas').screenshot()).equals(before))
    .toBe(true);

  // Esc clears it.
  await page.keyboard.press('Escape');
  expect(await highlighted(page)).toBeNull();
  await expect(button).toHaveAttribute('aria-pressed', 'false');
  await expect
    .poll(async () => (await page.locator('canvas').screenshot()).equals(before))
    .toBe(true);
});

test('backtick_highlights_the_net_of_the_selected_track', async ({ page, served }) => {
  await openApp(page, served);
  const track = await lonelyTrack(page);
  await page.mouse.click(track.x, track.y);
  await page.keyboard.press('`');
  expect(await highlighted(page)).toBe(track.net);
  // The first Esc clears the selection, as KiCad's does; the second, the highlight.
  await page.keyboard.press('Escape');
  expect(await selected(page)).toBeNull();
  expect(await highlighted(page)).toBe(track.net);
  await page.keyboard.press('Escape');
  expect(await highlighted(page)).toBeNull();
});

test('footprint_tab_still_lists_and_selects', async ({ page, served }) => {
  await openApp(page, served);
  const tab = page.getByRole('tab', { name: /^Footprints/ });
  await expect(tab).toHaveAttribute('aria-selected', 'true');
  const list = page.getByRole('list', { name: 'Footprints' });
  const count = await page.evaluate(() => (window as any).__leadframe.viewer.footprints().length);
  expect(count).toBeGreaterThan(5);
  await expect(list.getByRole('button').first()).toBeVisible();
  await list.getByRole('button', { name: new RegExp(`^${REF}\\b`) }).click();
  expect(await selected(page)).not.toBeNull();
  await expect(properties(page).getByRole('heading', { level: 3 })).toHaveText(`Footprint ${REF}`);

  // Arrow keys move between the tabs.
  await tab.focus();
  await page.keyboard.press('ArrowRight');
  await expect(page.getByRole('tab', { name: /^Nets/ })).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByRole('tab', { name: /^Nets/ })).toBeFocused();
});
