// SPDX-License-Identifier: GPL-3.0-or-later
// The ratsnest in the browser, on a small board with three missing connections: net A from R1
// to R2, net B from R2 to R3, whose pads are on B.Cu, and net C from R4 to the end of a track.
import type { Page } from '@playwright/test';

import { expect, openApp, revText, test } from './support';

const BOARD = 'ratsnest.kicad_pcb';

test.use({ fixture: 'ratsnest' });

const panel = (page: Page) => page.getByRole('region', { name: 'View options' });
const mode = (page: Page) => panel(page).getByRole('combobox', { name: 'Ratsnest' });
const localTool = (page: Page) => panel(page).getByRole('button', { name: 'Local ratsnest' });

/** Two animation frames, so what was just changed is drawn. */
const drawn = (page: Page) =>
  page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

/** The page pixel of a board point, in mm. */
function at(page: Page, x: number, y: number) {
  return page.evaluate(
    ([x, y]) => {
      const s = (window as any).__leadframe.viewer.to_screen(x, y);
      const r = document.querySelector('canvas')!.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      return { x: r.left + s[0] / dpr, y: r.top + s[1] / dpr };
    },
    [x, y],
  );
}

/** The middle of each line: net A's from R1.2 to R2.1, and net B's from R2.2 to R3.1. */
const MID_A = { x: 110, y: 100 };
const MID_B = { x: 130, y: 106 };

/** A small square of the picture round a board point, as bytes. */
async function around(page: Page, p: { x: number; y: number }) {
  const c = await at(page, p.x, p.y);
  return page.screenshot({ clip: { x: c.x - 8, y: c.y - 8, width: 16, height: 16 } });
}

/** The squares round both lines' middles, and the whole picture. */
async function pictures(page: Page) {
  // The pointer off the board, so nothing it points at is drawn.
  await page.mouse.move(0, 0);
  await drawn(page);
  return {
    a: await around(page, MID_A),
    b: await around(page, MID_B),
    all: await page.locator('canvas').screenshot(),
  };
}

async function open(page: Page, served: { url: string; project: string }) {
  await openApp(page, served, BOARD);
  await expect(mode(page)).toHaveValue('all');
}

test('the ratsnest shows, and each mode changes the picture', async ({ page, served }) => {
  await open(page, served);
  const all = await pictures(page);

  await mode(page).selectOption({ label: 'Off' });
  const off = await pictures(page);
  expect(off.a.equals(all.a)).toBe(false);
  expect(off.b.equals(all.b)).toBe(false);

  // With B.Cu hidden, all layers still shows net B's line to R3's hidden pad; visible layers
  // doesn't.
  await mode(page).selectOption({ label: 'All layers' });
  await page.evaluate(() => (window as any).__leadframe.store.setLayerVisible('B.Cu', false));
  const hiddenAll = await pictures(page);
  expect(hiddenAll.a.equals(all.a)).toBe(true);
  expect(hiddenAll.b.equals(all.b)).toBe(true);
  await mode(page).selectOption({ label: 'Visible layers' });
  const visible = await pictures(page);
  expect(visible.a.equals(all.a)).toBe(true);
  expect(visible.b.equals(off.b)).toBe(true);
  await page.evaluate(() => (window as any).__leadframe.store.setLayerVisible('B.Cu', true));

  // Curved lines bow away from the straight line's middle.
  await mode(page).selectOption({ label: 'All layers' });
  expect((await pictures(page)).all.equals(all.all)).toBe(true);
  await panel(page).getByRole('checkbox', { name: 'Curved lines' }).check();
  const curved = await pictures(page);
  expect(curved.a.equals(all.a)).toBe(false);
  await panel(page).getByRole('checkbox', { name: 'Curved lines' }).uncheck();

  // Kept per browser.
  await mode(page).selectOption({ label: 'Off' });
  await page.reload();
  await page.waitForFunction(() => (window as any).__leadframe?.viewer.footprints().length > 0);
  await expect(mode(page)).toHaveValue('none');
  expect((await pictures(page)).a.equals(off.a)).toBe(true);
});

test('dragging a part moves its line, and Esc puts it back', async ({ page, served }) => {
  await open(page, served);
  const before = await pictures(page);
  // Where the line from R1's pad, 10 mm lower, to R2 crosses, the board is bare.
  const MOVED = { x: 110, y: 105 };
  const bare = await around(page, MOVED);
  // A press between R1's pads, on the footprint alone, drags it.
  const from = await at(page, 100, 100);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  const to = await at(page, 100, 110);
  await page.mouse.move(from.x, (from.y + to.y) / 2, { steps: 4 });
  await page.mouse.move(to.x, to.y, { steps: 4 });
  await drawn(page);
  // The line leaves the middle of where it was for where the pad is now.
  expect((await around(page, MID_A)).equals(before.a)).toBe(false);
  expect((await around(page, MOVED)).equals(bare)).toBe(false);
  expect((await page.locator('canvas').screenshot()).equals(before.all)).toBe(false);
  await page.keyboard.press('Escape');
  await page.mouse.up();
  const after = await pictures(page);
  expect(after.all.equals(before.all)).toBe(true);
  await expect(revText(page)).toHaveText('rev 0');
});

test("the local tool hides one part's lines", async ({ page, served }) => {
  await open(page, served);
  const before = await pictures(page);
  await localTool(page).click();
  await expect(localTool(page)).toHaveAttribute('aria-pressed', 'true');
  // A click on R1's pad 2 switches its line, net A's, off; R2's other line stays.
  const pad = await at(page, 101.5, 100);
  await page.mouse.click(pad.x, pad.y);
  const local = await pictures(page);
  expect(local.a.equals(before.a)).toBe(false);
  expect(local.b.equals(before.b)).toBe(true);
  // Nothing was selected.
  await expect(page.getByRole('region', { name: 'Properties' })).not.toContainText('R1');
  // A click on R3's body switches its footprint's pads: net B's line goes too.
  const r3 = await at(page, 140, 112);
  await page.mouse.click(r3.x, r3.y);
  const both = await pictures(page);
  expect(both.b.equals(before.b)).toBe(false);
  // Leaving the tool puts every pad back.
  await localTool(page).click();
  await expect(localTool(page)).toHaveAttribute('aria-pressed', 'false');
  expect((await pictures(page)).all.equals(before.all)).toBe(true);

  // With the ratsnest off, the tool shows a part's lines instead.
  await mode(page).selectOption({ label: 'Off' });
  const off = await pictures(page);
  await localTool(page).click();
  await page.mouse.click(pad.x, pad.y);
  const shown = await pictures(page);
  expect(shown.a.equals(off.a)).toBe(false);
  expect(shown.b.equals(off.b)).toBe(true);
  // Esc leaves the tool, and the lines go again.
  await page.keyboard.press('Escape');
  await expect(localTool(page)).toHaveAttribute('aria-pressed', 'false');
  expect((await pictures(page)).all.equals(off.all)).toBe(true);
});

const count = (page: Page) => page.locator('footer .unconnected');
const netsPanel = (page: Page) => page.locator('#panel-nets');
/** A net's row in the Nets tab. */
const netRow = (page: Page, name: string) =>
  netsPanel(page).locator('.net-row').filter({ has: page.locator('.ref', { hasText: new RegExp(`^${name}$`) }) });

/** Presses Tab, or Shift+Tab, until the control has the focus, a few times at most. */
async function tabTo(page: Page, control: ReturnType<Page['locator']>, key = 'Tab') {
  for (let i = 0; i < 12; i++) {
    if (await control.evaluate((el) => el === document.activeElement)) break;
    await page.keyboard.press(key);
  }
  await expect(control).toBeFocused();
}

/** Puts R4's pad 1 on the end of net C's track, by dragging its body. */
async function joinR4(page: Page) {
  const from = await at(page, 100, 115);
  const to = await at(page, 113.5, 115);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move((from.x + to.x) / 2, from.y, { steps: 4 });
  await page.mouse.move(to.x, to.y, { steps: 4 });
  await page.mouse.up();
}

test('the status count opens the nets that have missing connections', async ({ page, served, agent }) => {
  await open(page, served);
  await expect(count(page)).toHaveText('3 unconnected');
  // R4's pad meets the track: net C has nothing missing now.
  await agent.call('move_footprint', { board: BOARD, id: 'R4', x: 113.5, y: 115 });
  await expect(count(page)).toHaveText('2 unconnected');
  await count(page).getByRole('button', { name: '2 unconnected' }).click();
  await expect(page.getByRole('tab', { name: /Nets/ })).toHaveAttribute('aria-selected', 'true');
  const list = netsPanel(page).getByRole('list', { name: 'Nets with missing connections' });
  await expect(list.locator('.ref')).toHaveText(['A', 'B']);
  await expect(netRow(page, 'A')).toContainText('1 unconnected');
  await netsPanel(page).getByRole('button', { name: 'Show all nets' }).click();
  await expect(netsPanel(page).getByRole('list', { name: 'Nets' }).locator('.ref')).toContainText(['A', 'B', 'C']);
  await expect(netRow(page, 'C')).not.toContainText('unconnected');
  // Hiding a net's lines keeps its count.
  const before = await pictures(page);
  await netRow(page, 'A').getByRole('button', { name: 'Hide ratsnest lines' }).click();
  await expect(netRow(page, 'A').getByRole('button', { name: 'Hide ratsnest lines' })).toHaveAttribute('aria-pressed', 'true');
  const hidden = await pictures(page);
  expect(hidden.a.equals(before.a)).toBe(false);
  expect(hidden.b.equals(before.b)).toBe(true);
  await expect(count(page)).toHaveText('2 unconnected');
  await netRow(page, 'A').getByRole('button', { name: 'Hide ratsnest lines' }).click();
  expect((await pictures(page)).all.equals(before.all)).toBe(true);
});

test('choosing a connection moves the view to it', async ({ page, served }) => {
  await open(page, served);
  await page.getByRole('tab', { name: /Nets/ }).click();
  await netRow(page, 'A').getByRole('button', { name: 'Missing connections' }).click();
  const item = netsPanel(page).getByRole('list', { name: 'Missing connections of A' }).getByRole('button');
  await expect(item).toHaveText('R1.2 to R2.1, 17.00 mm');
  const canvas = await page.locator('canvas').boundingBox();
  const span = async () => {
    const a = await at(page, 101.5, 100);
    const b = await at(page, 118.5, 100);
    return { a, b, width: b.x - a.x };
  };
  const before = await span();
  await item.click();
  const after = await span();
  // Both ends are in view, and the line now spans most of the canvas.
  expect(after.width).toBeGreaterThan(before.width * 1.5);
  expect(after.width).toBeGreaterThan(canvas!.width * 0.6);
  for (const p of [after.a, after.b]) {
    expect(p.x).toBeGreaterThan(canvas!.x);
    expect(p.x).toBeLessThan(canvas!.x + canvas!.width);
    expect(p.y).toBeGreaterThan(canvas!.y);
    expect(p.y).toBeLessThan(canvas!.y + canvas!.height);
  }
  // The net is highlighted, and nothing is selected.
  await expect(netRow(page, 'A').locator('button.net')).toHaveAttribute('aria-pressed', 'true');
  const selected = await page.evaluate(() => {
    let id: unknown;
    (window as any).__leadframe.store.selection.subscribe((v: unknown) => (id = v))();
    return id;
  });
  expect(selected).toEqual([]);
  await expect(page.getByRole('region', { name: 'Properties' })).not.toContainText('R1');
});

test('moving a part so its pad meets the track lowers the count', async ({ page, served, browser }) => {
  await open(page, served);
  // A second browser on the same server.
  const other = await (await browser.newContext()).newPage();
  const errors: string[] = [];
  other.on('pageerror', (e) => errors.push(e.message));
  await openApp(other, served, BOARD);
  await expect(count(page)).toHaveText('3 unconnected');
  await expect(count(other)).toHaveText('3 unconnected');
  await joinR4(page);
  await expect(revText(page)).toHaveText('rev 1');
  await expect(count(page)).toHaveText('2 unconnected');
  await expect(revText(other)).toHaveText('rev 1');
  await expect(count(other)).toHaveText('2 unconnected');
  // Undone, the connection is missing again.
  await page.keyboard.press('Control+z');
  await expect(count(page)).toHaveText('3 unconnected');
  await expect(count(other)).toHaveText('3 unconnected');
  await other.context().close();
  expect(errors).toEqual([]);
});

test('every control works from the keyboard', async ({ page, served, agent }) => {
  await open(page, served);
  // The count is announced politely, when it changes.
  await expect(count(page)).toHaveAttribute('aria-live', 'polite');
  const status = count(page).getByRole('button', { name: '3 unconnected' });
  await status.focus();
  await page.keyboard.press('Enter');
  // The focus goes to the first net's disclosure button.
  const disclose = netRow(page, 'A').getByRole('button', { name: 'Missing connections' });
  await expect(disclose).toBeFocused();
  await expect(disclose).toHaveAttribute('aria-expanded', 'false');
  await page.keyboard.press('Enter');
  await expect(disclose).toHaveAttribute('aria-expanded', 'true');
  // The net itself highlights.
  const net = netRow(page, 'A').getByRole('button', { name: /^A\b/ });
  await tabTo(page, net);
  await page.keyboard.press('Enter');
  await expect(net).toHaveAttribute('aria-pressed', 'true');
  // The eye hides its lines.
  const eye = netRow(page, 'A').getByRole('button', { name: 'Hide ratsnest lines' });
  await tabTo(page, eye);
  await page.keyboard.press(' ');
  await expect(eye).toHaveAttribute('aria-pressed', 'true');
  // Its missing connection moves the view.
  const item = netsPanel(page).getByRole('list', { name: 'Missing connections of A' }).getByRole('button');
  await tabTo(page, item);
  const before = await at(page, 110, 100);
  await page.keyboard.press('Enter');
  await expect.poll(async () => (await at(page, 110, 100)).x).not.toBe(before.x);
  // Back to the filter's button, and all nets.
  const all = netsPanel(page).getByRole('button', { name: 'Show all nets' });
  await tabTo(page, all, 'Shift+Tab');
  await page.keyboard.press('Enter');
  await expect(netsPanel(page).getByRole('list', { name: 'Nets' })).toBeVisible();
  // The change is in the polite region's text.
  await agent.call('move_footprint', { board: BOARD, id: 'R4', x: 113.5, y: 115 });
  await expect(count(page)).toHaveText('2 unconnected');
});

// Select Connection, on a board with net D alone: pad J1, then a track to a T junction at
// (110, 100). From there one track goes down to pad J2 at (110, 110) and on; two short tracks go
// on to a via at (120, 100), past which B.Cu goes to pad J3 at (130, 100) and on.
function selection(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    let ids: string[] = [];
    (window as any).__leadframe.store.selection.subscribe((v: string[]) => (ids = v))();
    return ids;
  });
}

test.describe('select connection', () => {
  test.use({ fixture: 'connection' });

  test('U three times selects the whole connection', async ({ page, served }) => {
    await openApp(page, served, 'connection.kicad_pcb');
    const props = page.getByRole('region', { name: 'Properties' });
    const note = props.locator('[data-selection]');
    // The track past J2, which only the last press reaches.
    const end = { x: 110, y: 113.5 };
    const before = await around(page, end);

    // The first of the short tracks past the junction.
    const first = await at(page, 112.5, 100);
    await page.mouse.click(first.x, first.y);
    await expect(props).toContainText('Track D');
    const clicked = await selection(page);
    await expect(note).toHaveCount(0);

    // To the junction one way and the via the other.
    await page.keyboard.press('u');
    await expect(note).toHaveText('2 items selected, length 10.00 mm');
    // Past them, up to the three pads.
    await page.keyboard.press('u');
    await expect(note).toHaveText('6 items selected, length 40.00 mm');
    expect((await around(page, end)).equals(before)).toBe(true);
    // Past the pads: the whole connection, drawn as selected.
    await page.keyboard.press('u');
    await expect(note).toHaveText('8 items selected, length 55.00 mm');
    expect((await around(page, end)).equals(before)).toBe(false);
    // Nothing is left to add.
    await page.keyboard.press('u');
    await expect(note).toHaveText('8 items selected, length 55.00 mm');
    // The track clicked is still the one selected first.
    expect((await selection(page))[0]).toBe(clicked[0]);

    // Esc clears the selection and the connection with it.
    await page.keyboard.press('Escape');
    await expect(note).toHaveCount(0);
    await expect(props).toContainText('Select an item on the board');
    expect((await around(page, end)).equals(before)).toBe(true);
  });
});
