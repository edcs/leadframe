// SPDX-License-Identifier: GPL-3.0-or-later
// Moving any item: the move tool on a via, and a dragged selection, on the pic_programmer demo
// board.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, originText, revText, test, type Agent } from './support';

/** A via a click takes alone: its ID, where it is, and its pixel on the page. */
function via(page: Page) {
  return page.evaluate(() => {
    const { viewer } = (window as any).__leadframe;
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    for (const item of viewer.find(JSON.stringify({ kinds: ['via'] }), '').items) {
      const p = item.position_mm;
      const [px, py] = viewer.to_screen(p.x, p.y);
      const c = viewer.selection_candidates(px, py);
      if (c.items.length === 1 && c.items[0].id === item.id) {
        return { id: item.id as string, mm: p as { x: number; y: number }, x: r.left + px / dpr, y: r.top + py / dpr };
      }
    }
    throw new Error('no click takes a via alone');
  });
}

async function positions(agent: Agent, ids: string[]) {
  const found = await agent.call('find_items', { board: BOARD, kinds: ['via', 'track'], limit: 2000 });
  return ids.map((id) => (found.items as any[]).find((i) => i.id === id).position_mm as { x: number; y: number });
}

test('m_moves_a_via_and_the_agent_sees_it', async ({ page, served, agent }) => {
  await openApp(page, served);
  const v = await via(page);
  await page.mouse.click(v.x, v.y);
  await page.mouse.move(v.x + 1, v.y);
  await page.keyboard.press('m');
  await page.mouse.move(v.x + 60, v.y + 40, { steps: 4 });
  // Only the preview moves until the click.
  await expect(revText(page)).toHaveText('rev 0');
  await page.mouse.down();
  await page.mouse.up();

  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  await expect(originText(page)).toHaveText('browser');
  const [now] = await positions(agent, [v.id]);
  // The via's anchor went to where the click was.
  const at = await page.evaluate(
    ([x, y]) => {
      const { viewer } = (window as any).__leadframe;
      const r = document.querySelector('canvas')!.getBoundingClientRect();
      const [px, py] = viewer.to_screen(x, y);
      const dpr = window.devicePixelRatio || 1;
      return { x: r.left + px / dpr, y: r.top + py / dpr };
    },
    [now.x, now.y],
  );
  expect(Math.abs(at.x - (v.x + 60))).toBeLessThan(1);
  expect(Math.abs(at.y - (v.y + 40))).toBeLessThan(1);
});

test('a_dragged_selection_is_one_undo_step', async ({ page, served, agent }) => {
  await openApp(page, served);
  const v = await via(page);
  // The via and a track of its net, so the drag moves two kinds of item at once.
  const track = await page.evaluate((id) => {
    const { viewer, store } = (window as any).__leadframe;
    const net = viewer.describe(id, '').net;
    const track = viewer.find(JSON.stringify({ kinds: ['track'], nets: [net] }), '').items[0].id as string;
    store.select([id, track]);
    return track;
  }, v.id);
  const ids = [v.id, track];
  const before = await positions(agent, ids);

  await page.mouse.move(v.x, v.y);
  await page.mouse.down();
  await page.mouse.move(v.x + 50, v.y + 30, { steps: 8 });
  await page.mouse.up();
  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  const after = await positions(agent, ids);
  const dx = after[0].x - before[0].x;
  const dy = after[0].y - before[0].y;
  expect(Math.hypot(dx, dy)).toBeGreaterThan(0.1);
  expect(after[1].x - before[1].x).toBeCloseTo(dx, 3);
  expect(after[1].y - before[1].y).toBeCloseTo(dy, 3);

  await page.keyboard.press('Control+z');
  await expect(revText(page)).toHaveText('rev 2', { timeout: 1000 });
  expect(await positions(agent, ids)).toEqual(before);
});

test('r_while_moving_turns_and_the_drop_is_one_undo_step', async ({ page, served, agent }) => {
  await openApp(page, served);
  const at = () => agent.footprint('U1');
  const start = await at();
  const s = await page.evaluate(() => {
    const { viewer, store } = (window as any).__leadframe;
    const f = viewer.footprints().find((f: any) => f.reference === 'U1');
    store.select([f.id]);
    const [px, py] = viewer.to_screen(f.x, f.y);
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    return { x: r.left + px / dpr, y: r.top + py / dpr };
  });
  await page.mouse.move(s.x, s.y);
  await page.keyboard.press('m');
  await page.keyboard.press('r');
  await page.mouse.move(s.x + 80, s.y + 20, { steps: 4 });
  await page.mouse.down();
  await page.mouse.up();
  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  const moved = await at();
  expect(((moved.rotation_deg - start.rotation_deg) % 360 + 360) % 360).toBeCloseTo(90, 3);
  expect(moved.position_mm.x).not.toBeCloseTo(start.position_mm.x, 1);

  await page.keyboard.press('Control+z');
  await expect(revText(page)).toHaveText('rev 2', { timeout: 1000 });
  expect(await at()).toEqual(start);
});

test('m_over_an_unselected_item_moves_it', async ({ page, served, agent }) => {
  await openApp(page, served);
  const v = await via(page);
  const [before] = await positions(agent, [v.id]);
  await page.mouse.move(v.x, v.y);
  await page.keyboard.press('m');
  await page.mouse.move(v.x + 60, v.y + 40, { steps: 4 });
  await page.mouse.down();
  await page.mouse.up();

  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  const [now] = await positions(agent, [v.id]);
  expect(Math.hypot(now.x - before.x, now.y - before.y)).toBeGreaterThan(0.1);
  // As KiCad's hover selection, nothing stays selected.
  expect(await page.evaluate(() => {
    let selected: string[] = [];
    (window as any).__leadframe.store.selection.subscribe((s: string[]) => (selected = s))();
    return selected;
  })).toEqual([]);
});

test('f_while_moving_a_selection_flips_it_about_its_middle', async ({ page, served, agent }) => {
  await openApp(page, served);
  const before = [await agent.footprint('U1'), await agent.footprint('C1')];
  const s = await page.evaluate(() => {
    const { viewer, store } = (window as any).__leadframe;
    const parts = ['U1', 'C1'].map((r) => viewer.footprints().find((f: any) => f.reference === r));
    store.select(parts.map((f: any) => f.id));
    const [px, py] = viewer.to_screen(parts[0].x, parts[0].y);
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    return { x: r.left + px / dpr, y: r.top + py / dpr };
  });
  await page.mouse.move(s.x, s.y);
  await page.keyboard.press('m');
  await page.keyboard.press('f');
  await page.mouse.down();
  await page.mouse.up();

  await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
  const after = [await agent.footprint('U1'), await agent.footprint('C1')];
  // Left to right about one line: the two x's swap sides of it and keep their sum.
  expect(after[0].position_mm.x + before[0].position_mm.x).toBeCloseTo(
    after[1].position_mm.x + before[1].position_mm.x,
    3,
  );
  expect(after[0].position_mm.y).toBeCloseTo(before[0].position_mm.y, 3);
});
