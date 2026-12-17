// SPDX-License-Identifier: GPL-3.0-or-later
// The live-editing flow in real browsers: an agent edits live, the browser sees it, undo
// works across clients. Each test has its own server and board copy, so a board opens at
// revision 0. Waits are on status-bar text, never fixed sleeps.
import { expect, openApp, originText, revText, REF, spot, test } from './support';

test('agent_batch_updates_browser_and_undo_reverts', async ({ browser, served, agent }) => {
  const one = await (await browser.newContext()).newPage();
  const two = await (await browser.newContext()).newPage();
  await Promise.all([openApp(one, served), openApp(two, served)]);
  const before = await spot(two, REF);
  const start = await agent.footprint(REF);

  // One batch: a move and a rotation, one revision.
  const x = start.position_mm.x + 10;
  const y = start.position_mm.y + 5;
  const batch = await agent.call('batch', {
    commands: [
      { command: 'move_footprint', id: REF, x, y },
      { command: 'rotate_footprint', id: REF, angle: start.rotation_deg + 90 },
    ],
  });
  expect(batch.revision).toBe(1);

  for (const page of [one, two]) {
    await expect(revText(page)).toHaveText('rev 1', { timeout: 1000 });
    await expect(originText(page)).toHaveText('agent e2e-agent', { timeout: 1000 });
    const now = await spot(page, REF);
    expect(now.x).toBeCloseTo(x, 3);
    expect(now.y).toBeCloseTo(y, 3);
  }

  // Ctrl+Z in the second browser is one more revision, seen by both.
  await two.locator('canvas').hover();
  await two.keyboard.press('Control+z');
  for (const page of [one, two]) {
    await expect(revText(page)).toHaveText('rev 2', { timeout: 1000 });
    const back = await spot(page, REF);
    expect(back.x).toBeCloseTo(before.x, 3);
    expect(back.y).toBeCloseTo(before.y, 3);
    expect(back.angle).toBeCloseTo(before.angle, 3);
  }
  const reverted = await agent.footprint(REF);
  expect(reverted.position_mm.x).toBeCloseTo(start.position_mm.x, 3);
  expect(reverted.position_mm.y).toBeCloseTo(start.position_mm.y, 3);
  expect(reverted.rotation_deg).toBeCloseTo(start.rotation_deg, 3);
});

test('browser_drag_seen_by_agent', async ({ browser, served, agent }) => {
  const one = await (await browser.newContext()).newPage();
  const two = await (await browser.newContext()).newPage();
  await Promise.all([openApp(one, served), openApp(two, served)]);
  const before = await spot(one, REF);
  const start = await agent.footprint(REF);

  await one.mouse.move(before.px, before.py);
  await one.mouse.down();
  await one.mouse.move(before.px + 40, before.py + 30, { steps: 8 });
  // Mid-drag the footprint is only drawn moved: the board and its revision stay put.
  const held = await spot(one, REF);
  expect(held.x).toBeCloseTo(before.x, 6);
  expect(held.y).toBeCloseTo(before.y, 6);
  expect(await one.evaluate(() => (window as any).__leadframe.viewer.revision())).toBe(0);
  await one.mouse.up();

  await expect(revText(one)).toHaveText('rev 1', { timeout: 1000 });
  await expect(revText(two)).toHaveText('rev 1', { timeout: 1000 });
  await expect(originText(two)).toHaveText('browser', { timeout: 1000 });
  const dragged = await spot(one, REF);
  expect(dragged.x).not.toBeCloseTo(before.x, 1);

  // The agent sees the new position, one revision up.
  const seen = await agent.footprint(REF);
  expect(seen.position_mm.x).toBeCloseTo(dragged.x, 3);
  expect(seen.position_mm.y).toBeCloseTo(dragged.y, 3);
  expect(seen.position_mm.x).not.toBeCloseTo(start.position_mm.x, 1);
  const board = await agent.call('list_footprints', { board: 'pic_programmer.kicad_pcb' });
  expect(board.revision).toBe(1);
});

test('esc_abandons_a_drag', async ({ browser, served, agent }) => {
  const one = await (await browser.newContext()).newPage();
  await openApp(one, served);
  const before = await spot(one, REF);

  await one.mouse.move(before.px, before.py);
  await one.mouse.down();
  await one.mouse.move(before.px + 40, before.py + 30, { steps: 8 });
  await one.keyboard.press('Escape');
  await one.mouse.up();

  // Nothing was sent: the board is where it was, at revision 0, here and on the server.
  await expect(revText(one)).toHaveText('rev 0');
  const after = await spot(one, REF);
  expect(after.x).toBeCloseTo(before.x, 6);
  expect(after.y).toBeCloseTo(before.y, 6);
  const board = await agent.call('list_footprints', { board: 'pic_programmer.kicad_pcb' });
  expect(board.revision).toBe(0);
});

test('r_during_a_drag_turns_then_the_drop_moves', async ({ browser, served, agent }) => {
  const one = await (await browser.newContext()).newPage();
  await openApp(one, served);
  const before = await spot(one, REF);
  const start = await agent.footprint(REF);

  // Select the footprint, then drag it and press R on the way.
  await one.mouse.click(before.px, before.py);
  await one.mouse.move(before.px, before.py);
  await one.mouse.down();
  await one.mouse.move(before.px + 40, before.py + 30, { steps: 8 });
  await one.keyboard.press('r');
  await expect(revText(one)).toHaveText('rev 1', { timeout: 1000 });
  await one.mouse.move(before.px + 50, before.py + 35, { steps: 2 });
  await one.mouse.up();

  // The drop expected the turn's revision, so it went through.
  await expect(revText(one)).toHaveText('rev 2', { timeout: 1000 });
  const seen = await agent.footprint(REF);
  expect(seen.rotation_deg).not.toBeCloseTo(start.rotation_deg, 1);
  expect(seen.position_mm.x).not.toBeCloseTo(start.position_mm.x, 1);
  const dropped = await spot(one, REF);
  expect(dropped.x).toBeCloseTo(seen.position_mm.x, 3);
});

// Dragging a grouped footprint moves its whole group, as KiCad's PCB_GROUP::Move does, as one
// revision that one undo takes back.
test.describe('a grouped footprint', () => {
  test.use({ grouped: ['U1', 'U2'] });

  test('drag_moves_the_whole_group_and_one_undo_puts_it_back', async ({ browser, served, agent }) => {
    const one = await (await browser.newContext()).newPage();
    await openApp(one, served);
    const u1 = await spot(one, 'U1');
    const u2 = await spot(one, 'U2');
    const start1 = await agent.footprint('U1');
    const start2 = await agent.footprint('U2');

    await one.mouse.move(u1.px, u1.py);
    await one.mouse.down();
    await one.mouse.move(u1.px + 40, u1.py + 30, { steps: 8 });
    // Mid-drag nothing has moved on the board: the group is only drawn moved.
    expect(await one.evaluate(() => (window as any).__leadframe.viewer.revision())).toBe(0);
    // R does nothing during a group drag: there is no turn for a group.
    await one.keyboard.press('r');
    await one.mouse.up();

    // One revision moved both footprints by the same offset, and turned neither.
    await expect(revText(one)).toHaveText('rev 1', { timeout: 1000 });
    const moved1 = await agent.footprint('U1');
    const moved2 = await agent.footprint('U2');
    const dx = moved1.position_mm.x - start1.position_mm.x;
    const dy = moved1.position_mm.y - start1.position_mm.y;
    expect(Math.abs(dx)).toBeGreaterThan(1);
    expect(moved2.position_mm.x - start2.position_mm.x).toBeCloseTo(dx, 3);
    expect(moved2.position_mm.y - start2.position_mm.y).toBeCloseTo(dy, 3);
    expect(moved1.rotation_deg).toBeCloseTo(start1.rotation_deg, 3);
    expect(moved2.rotation_deg).toBeCloseTo(start2.rotation_deg, 3);
    const seen2 = await spot(one, 'U2');
    expect(seen2.x).toBeCloseTo(moved2.position_mm.x, 3);
    expect(seen2.y).toBeCloseTo(moved2.position_mm.y, 3);

    // One undo puts both back.
    await one.locator('canvas').hover();
    await one.keyboard.press('Control+z');
    await expect(revText(one)).toHaveText('rev 2', { timeout: 1000 });
    for (const [ref, start] of [
      ['U1', start1],
      ['U2', start2],
    ] as const) {
      const back = await agent.footprint(ref);
      expect(back.position_mm.x).toBeCloseTo(start.position_mm.x, 3);
      expect(back.position_mm.y).toBeCloseTo(start.position_mm.y, 3);
      const shown = await spot(one, ref);
      expect(shown.x).toBeCloseTo(start.position_mm.x, 3);
      expect(shown.y).toBeCloseTo(start.position_mm.y, 3);
    }
  });
});
