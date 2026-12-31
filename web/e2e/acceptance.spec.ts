// SPDX-License-Identifier: GPL-3.0-or-later
// An agent builds a board over MCP and a person corrects it in the browser, then KiCad checks
// the saved files.
//
// The agent takes the steps of `crates/lf-server/tests/new_board_acceptance.rs`: a new
// two-layer board; a 1.6 mm FR4 stackup with an ENIG finish and a `Power` net class for the
// nets matching `+*`; twelve footprints from KiCad's library, given references and nets; an
// outline; every net joined by tracks of its class's width, two of them through a pair of vias.
//
// The person then, in the browser: drags two footprints down, which the agent joins up again
// by command; types a track's width into the panel; copies a resistor and pastes it, and gives
// the copy its own reference and value in the footprint dialog; places a capacitor from the
// chooser, which the agent connects to the copy by command; adds a net class in Board Setup; and saves.
//
// `kicad-cli pcb drc` on the saved board finds no unconnected items, and `kicad-cli pcb
// upgrade` of a copy writes the bytes Leadframe saved. The test needs KiCad's stock footprint
// library and `kicad-cli`, and is skipped without them.
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import type { Page } from '@playwright/test';

import { expect, hasStockLibraries, revText, test, type Agent } from './support';

const BOARD = 'blinky/blinky.kicad_pcb';
const CLI = process.env.LEADFRAME_KICAD_CLI ?? 'kicad-cli-nightly';

test.use({ blank: true, stockLibraries: true });

/** The twelve footprints: the query an agent types, the footprint it wants, the reference it
 * gives it and where it goes, in millimetres from the board's top left corner. */
const PARTS: [string, string, string, [number, number]][] = [
  ['R_0603', 'Resistor_SMD:R_0603_1608Metric', 'R1', [10, 10]],
  ['C_0603', 'Capacitor_SMD:C_0603_1608Metric', 'C1', [18, 10]],
  ['R_0805', 'Resistor_SMD:R_0805_2012Metric', 'R2', [26, 10]],
  ['C_0805', 'Capacitor_SMD:C_0805_2012Metric', 'C2', [34, 10]],
  ['LED_0603', 'LED_SMD:LED_0603_1608Metric', 'D1', [42, 10]],
  ['R_0603', 'Resistor_SMD:R_0603_1608Metric', 'R3', [50, 10]],
  ['R_1206', 'Resistor_SMD:R_1206_3216Metric', 'R4', [10, 20]],
  ['C_0603', 'Capacitor_SMD:C_0603_1608Metric', 'C3', [18, 20]],
  ['LED_0805', 'LED_SMD:LED_0805_2012Metric', 'D2', [26, 20]],
  ['SOIC-8 3.9x4.9', 'Package_SO:SOIC-8_3.9x4.9mm_P1.27mm', 'U1', [30, 32]],
  // Pad 1 level with U1's pin 8, so pad 2 is level with pin 6.
  [
    'PinHeader_1x04 2.54 vertical',
    'Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical',
    'J1',
    [40, 32 - 1.905],
  ],
  // Pad 3 (top right) level with U1's pin 1.
  ['Crystal SMD 3225-4Pin', 'Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm', 'Y1', [20, 32 - 1.905 + 0.8]],
];

/** The nets: a name and the two pads it joins, as `reference.pad`. */
const NETS: [string, string, string][] = [
  ['+5V', 'R1.2', 'C1.1'],
  ['+3V3', 'C1.2', 'R2.1'],
  ['VREF', 'R2.2', 'C2.1'],
  ['LED_A', 'C2.2', 'D1.1'],
  ['LED_K', 'D1.2', 'R3.1'],
  ['+12V', 'R4.2', 'C3.1'],
  ['GND', 'C3.2', 'D2.1'],
  ['XTAL1', 'Y1.3', 'U1.1'],
  ['+VIN', 'U1.8', 'J1.1'],
  ['DATA', 'U1.6', 'J1.2'],
];

/** The nets whose tracks drop to B.Cu through a via and come back up through a second. */
const VIA_NETS = ['+3V3', 'VREF'];

type Point = [number, number];

interface Pad {
  id: string;
  net: string;
  at: Point;
}

/** A footprint's pads by number, as `get_item` gives them. */
async function padsOf(agent: Agent, id: string): Promise<Map<string, Pad>> {
  const detail = await agent.call('get_item', { board: BOARD, id });
  return new Map(
    (detail.footprint.pads as any[]).map((p) => [
      p.number as string,
      { id: p.id, net: p.net ?? '', at: [Number(p.position_mm.x), Number(p.position_mm.y)] as Point },
    ]),
  );
}

/** A footprint by reference, as the agent lists them. */
async function footprint(agent: Agent, reference: string): Promise<{ id: string; at: Point }> {
  const listed = await agent.call('list_footprints', { board: BOARD });
  const found = (listed.footprints as any[]).filter((f) => f.reference === reference);
  expect(found, reference).toHaveLength(1);
  return { id: found[0].id, at: [found[0].position_mm.x, found[0].position_mm.y] };
}

/** A track of a net between two points; nets of the Power class take its width. */
function track(net: string, layer: string, [sx, sy]: Point, [ex, ey]: Point, width: number) {
  const properties: Record<string, unknown> = {
    'Start X': sx,
    'Start Y': sy,
    'End X': ex,
    'End Y': ey,
    Layer: layer,
    Net: net,
  };
  if (!net.startsWith('+')) properties.Width = width;
  return { kind: 'track', properties };
}

/** The agent's half: the board from nothing, routed. Returns the Default class's width. */
async function agentBuildsTheBoard(agent: Agent): Promise<number> {
  const made = await agent.call('board_setup', { action: 'new_board', path: BOARD, copper_layers: 2 });
  expect(made.project_loaded).toBe(true);
  const page = async (name: string) =>
    (await agent.call('board_setup', { action: 'get_board_setup', board: BOARD, page: name })).fields;
  const setPage = (name: string, fields: unknown) =>
    agent.call('board_setup', { action: 'set_board_setup', board: BOARD, page: name, fields });

  // The stackup: FR4 between the two copper layers, 1.6 mm in all, and an ENIG finish.
  const stackup = await page('physical_stackup');
  const rows = stackup.layers as any[];
  const dielectrics = rows.filter((r) => r.layer.startsWith('Dielectric'));
  expect(dielectrics).toHaveLength(1);
  const others = rows
    .filter((r) => !r.layer.startsWith('Dielectric') && r.thickness !== undefined)
    .reduce((sum, r) => sum + Number(r.thickness), 0);
  const core = Math.round((1.6 - others) * 1e6) / 1e6;
  await setPage('physical_stackup', {
    layers: [{ layer: dielectrics[0].layer, type: 'Core', material: 'FR4', thickness: core, epsilon_r: 4.6 }],
  });
  await setPage('board_finish', { copper_finish: 'ENIG' });

  // The Power class: 0.5 mm tracks for every net whose name starts with `+`.
  const classes = await page('net_classes');
  const fallback = (classes.classes as any[]).find((c) => c.name === 'Default');
  await setPage('net_classes', {
    classes: [{ name: 'Power', track_width: 0.5 }, fallback],
    patterns: [{ pattern: '+*', net_class: 'Power' }],
  });
  const width = Number(fallback.track_width);

  // The outline: a 60 by 40 mm rectangle from (0, 0).
  const corners: Point[] = [
    [0, 0],
    [60, 0],
    [60, 40],
    [0, 40],
  ];
  await agent.call('add_items', {
    board: BOARD,
    items: corners.map(([sx, sy], i) => {
      const [ex, ey] = corners[(i + 1) % 4];
      return {
        kind: 'shape',
        properties: { 'Start X': sx, 'Start Y': sy, 'End X': ex, 'End Y': ey, Layer: 'Edge.Cuts' },
      };
    }),
  });

  // Each footprint searched for, placed and given its reference.
  const pads = new Map<string, Pad>();
  for (const [query, libId, reference, [x, y]] of PARTS) {
    const found = await agent.call('libraries', { action: 'search_footprints', query, limit: 100 });
    expect((found.items as any[]).map((i) => i.lib_id), query).toContain(libId);
    const [library, name] = libId.split(':');
    const placed = await agent.call('libraries', {
      action: 'place_footprint',
      board: BOARD,
      library,
      name,
      x,
      y,
    });
    const id = placed.added[0] as string;
    await agent.call('set_properties', { board: BOARD, ids: [id], properties: { Reference: reference } });
    for (const [number, pad] of await padsOf(agent, id)) pads.set(`${reference}.${number}`, pad);
  }

  // The nets, on the pads, then the tracks: straight from pad to pad, or for the via nets down
  // to B.Cu a third of the way along and back up two thirds of the way.
  for (const [net, a, b] of NETS) {
    await agent.call('set_properties', {
      board: BOARD,
      ids: [pads.get(a)!.id, pads.get(b)!.id],
      properties: { Net: net },
      create_nets: true,
    });
  }
  const items: unknown[] = [];
  for (const [net, a, b] of NETS) {
    const [from, to] = [pads.get(a)!.at, pads.get(b)!.at];
    if (VIA_NETS.includes(net)) {
      const at = (t: number): Point => [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t];
      const [v1, v2] = [at(1 / 3), at(2 / 3)];
      for (const v of [v1, v2]) {
        items.push({ kind: 'via', properties: { 'Position X': v[0], 'Position Y': v[1], Net: net } });
      }
      items.push(track(net, 'F.Cu', from, v1, width));
      items.push(track(net, 'B.Cu', v1, v2, width));
      items.push(track(net, 'F.Cu', v2, to, width));
    } else {
      items.push(track(net, 'F.Cu', from, to, width));
    }
  }
  const added = await agent.call('add_items', { board: BOARD, items });
  expect(added.shorted).toEqual([]);
  expect((await agent.call('board_summary', { board: BOARD })).unconnected).toBe(0);
  await agent.call('save', { board: BOARD });
  return width;
}

/** The page pixel of a board point. */
const pixel = (page: Page, [x, y]: Point) =>
  page.evaluate(
    ([x, y]) => {
      const { viewer } = (window as any).__leadframe;
      const r = document.querySelector('canvas')!.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      const [px, py] = viewer.to_screen(x, y);
      return { x: r.left + px / dpr, y: r.top + py / dpr };
    },
    [x, y],
  );

/** A page point near the item where a click takes it alone: for a footprint, the footprint
 * itself or, with `orPad`, one of its pads. The search starts from a footprint's anchor or
 * another item's box middle and spirals out. */
const grab = (page: Page, id: string, orPad = false) =>
  page.evaluate(
    ([id, orPad]) => {
      const { viewer } = (window as any).__leadframe;
      const r = document.querySelector('canvas')!.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      const f = viewer.footprints().find((f: any) => f.id === id);
      const box = f ? null : viewer.find(JSON.stringify({ limit: 10000 }), '').items.find((i: any) => i.id === id)?.bbox_mm;
      const [x, y] = f ? [f.x, f.y] : [(box.x_min + box.x_max) / 2, (box.y_min + box.y_max) / 2];
      const [cx, cy] = viewer.to_screen(x, y);
      for (let ring = 0; ring < 40; ring++) {
        for (let dx = -ring; dx <= ring; dx++) {
          for (let dy = -ring; dy <= ring; dy++) {
            if (Math.max(Math.abs(dx), Math.abs(dy)) !== ring) continue;
            const [px, py] = [cx + dx * 2, cy + dy * 2];
            const { items } = viewer.selection_candidates(px, py);
            const own = items.length === 1 && items[0].id === id;
            const pad = orPad && items.length === 1 && viewer.describe(items[0].id, '').owner === id;
            if (own || pad) return { x: r.left + px / dpr, y: r.top + py / dpr };
          }
        }
      }
      throw new Error(`no point near ${id} takes it alone`);
    },
    [id, orPad] as const,
  );

/** Selects an item with a click, as a person does. */
async function clickToSelect(page: Page, id: string) {
  const at = await grab(page, id);
  await page.mouse.click(at.x, at.y);
  await expect.poll(() => selection(page)).toEqual([id]);
  return at;
}

const selection = (page: Page) =>
  page.evaluate(() => {
    let value: string[] = [];
    (window as any).__leadframe.store.selection.subscribe((v: string[]) => (value = v))();
    return value;
  });

const step = async (page: Page, from: number) => {
  await expect(revText(page)).toHaveText(`rev ${from + 1}`, { timeout: 10_000 });
  return from + 1;
};

test('an_agent_builds_a_board_and_a_person_corrects_it', async ({ page, served, agent, context }) => {
  test.setTimeout(240_000);
  test.skip(!hasStockLibraries(), 'KiCad’s stock footprint library isn’t on this machine');
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const width = await agentBuildsTheBoard(agent);

  await page.goto(`${served.url}/?debug&board=${encodeURIComponent(BOARD)}`);
  await page.waitForFunction(() => (window as any).__leadframe?.viewer.footprints().length === 12);
  let rev = Number((await revText(page).textContent())!.replace('rev ', ''));

  // Two footprints dragged 3 mm down; the agent joins each pad that had a track back to the
  // track's end.
  for (const reference of ['R4', 'D2']) {
    const { id } = await footprint(agent, reference);
    const before = await padsOf(agent, id);
    const from = await grab(page, id, true);
    const [origin, down] = [await pixel(page, [0, 0]), await pixel(page, [0, 3])];
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(from.x, from.y + (down.y - origin.y), { steps: 8 });
    await page.mouse.up();
    rev = await step(page, rev);
    const after = await padsOf(agent, id);
    const rejoin: unknown[] = [];
    for (const [number, pad] of before) {
      if (pad.net === '') continue;
      const moved = after.get(number)!.at;
      expect(moved[1] - pad.at[1]).toBeGreaterThan(2);
      rejoin.push(track(pad.net, 'F.Cu', moved, pad.at, width));
    }
    await agent.call('add_items', { board: BOARD, items: rejoin });
    rev = await step(page, rev);
  }

  // The DATA track's width, typed into the panel.
  const data = await page.evaluate(
    () =>
      (window as any).__leadframe.viewer.find(JSON.stringify({ kinds: ['track'], nets: ['DATA'] }), '').items[0]
        .id as string,
  );
  await clickToSelect(page, data);
  const widthField = page.getByRole('region', { name: 'Properties' }).locator('dd[data-property="Width"] input');
  await widthField.fill('0.3');
  await widthField.press('Enter');
  rev = await step(page, rev);
  const dataTrack = await agent.call('get_item', { board: BOARD, id: data });
  expect(dataTrack.properties.find((p: any) => p.name === 'Width').value).toBe('0.3');
  await widthField.blur();

  // R3 copied from its anchor and pasted level with D2's old row, at x 50.
  const r3 = await footprint(agent, 'R3');
  await clickToSelect(page, r3.id);
  const anchor = await pixel(page, r3.at);
  await page.mouse.move(anchor.x, anchor.y);
  await page.evaluate(() => navigator.clipboard.writeText(''));
  await page.keyboard.press('Control+c');
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain('(footprint');
  const pasteAt = await pixel(page, [50, 20]);
  await page.mouse.move(pasteAt.x, pasteAt.y);
  await page.keyboard.press('Control+v');
  await expect
    .poll(() => page.evaluate(() => (window as any).__leadframe.store.mover.moving() as boolean))
    .toBe(true);
  await page.mouse.click(pasteAt.x, pasteAt.y);
  rev = await step(page, rev);
  const copies = ((await agent.call('list_footprints', { board: BOARD })).footprints as any[]).filter(
    (f) => f.reference === 'R3' && f.id !== r3.id,
  );
  expect(copies).toHaveLength(1);
  const copy = copies[0].id as string;

  // The copy's reference and value, in the footprint dialog.
  const body = await clickToSelect(page, copy);
  await page.mouse.move(body.x, body.y);
  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: 'Footprint Properties' });
  await expect(dialog).toBeVisible();
  await dialog.getByLabel('Reference Value', { exact: true }).fill('R5');
  await dialog.getByLabel('Value Value', { exact: true }).fill('4k7');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  rev = await step(page, rev);
  const fields = (await agent.call('get_item', { board: BOARD, id: copy })).footprint.fields as any[];
  expect(Object.fromEntries(fields.map((f) => [f.name, f.text]))).toMatchObject({ Reference: 'R5', Value: '4k7' });

  // A footprint copied alone is pasted as a footprint, without the board's nets, as KiCad
  // pastes one.
  const r5Pads = await padsOf(agent, copy);
  expect([...r5Pads.values()].map((p) => p.net)).toEqual(['', '']);

  // A capacitor from the chooser, at (56, 20).
  await page.keyboard.press('a');
  const chooser = page.getByRole('dialog', { name: 'Footprint Chooser' });
  await chooser.getByRole('textbox', { name: 'Search footprints' }).fill('C_0603');
  await chooser.locator('[role="treeitem"][data-lib-id="Capacitor_SMD:C_0603_1608Metric"]').dblclick();
  await expect(chooser).toBeHidden();
  const placeAt = await pixel(page, [56, 20]);
  await page.mouse.move(placeAt.x, placeAt.y);
  await page.mouse.click(placeAt.x, placeAt.y);
  rev = await step(page, rev);
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');
  const c4 = await footprint(agent, 'REF**');
  expect(Math.hypot(c4.at[0] - 56, c4.at[1] - 20)).toBeLessThan(0.5);

  // The agent names it and connects it to the copy, on a net of its own.
  await agent.call('set_properties', { board: BOARD, ids: [c4.id], properties: { Reference: 'C4' } });
  rev = await step(page, rev);
  const c4Pads = await padsOf(agent, c4.id);
  const [free, c4Pad] = [r5Pads.get('2')!, c4Pads.get('1')!];
  await agent.call('set_properties', {
    board: BOARD,
    ids: [free.id, c4Pad.id],
    properties: { Net: 'FILT' },
    create_nets: true,
  });
  rev = await step(page, rev);
  await agent.call('add_items', { board: BOARD, items: [track('FILT', 'F.Cu', free.at, c4Pad.at, width)] });
  rev = await step(page, rev);

  // A net class in Board Setup.
  await page.getByRole('menuitem', { name: 'File' }).click();
  await page.getByRole('menuitem', { name: 'Board Setup…' }).click();
  const setup = page.getByRole('dialog', { name: 'Board Setup' });
  await setup.getByRole('button', { name: 'Net Classes', exact: true }).click();
  await setup.getByRole('button', { name: 'Add net class' }).click();
  await setup.getByLabel('Name 1', { exact: true }).fill('Signal');
  await setup.getByLabel('Track Width 1').fill('0.25');
  await setup.getByRole('button', { name: 'OK' }).click();
  await expect(setup).toHaveCount(0);
  rev = await step(page, rev);

  // Leadframe finds nothing left to connect, and the person saves.
  expect((await agent.call('board_summary', { board: BOARD })).unconnected).toBe(0);
  await page.keyboard.press('Control+S');
  await expect(page.getByText('Saved.')).toBeVisible();

  const saved = join(served.project, BOARD);
  const project = saved.replace(/\.kicad_pcb$/, '.kicad_pro');
  const board = readFileSync(saved, 'utf8');
  expect(board).toContain('(property "Reference" "R5"');
  expect(board).toContain('(property "Value" "4k7"');
  expect(board).toContain('(property "Reference" "C4"');
  const classes = JSON.parse(readFileSync(project, 'utf8')).net_settings.classes as any[];
  expect(classes.find((c) => c.name === 'Signal')?.track_width).toBe(0.25);

  let cli = true;
  try {
    execFileSync(CLI, ['version'], { stdio: 'ignore' });
  } catch {
    cli = false;
  }
  test.skip(!cli, `no ${CLI}`);
  const scratch = join(served.project, '..', `${test.info().testId}-kicad`);
  rmSync(scratch, { recursive: true, force: true });
  mkdirSync(scratch, { recursive: true });
  const env = { ...process.env, KICAD_CONFIG_HOME: join(served.project, 'config'), TMPDIR: scratch };
  try {
    // KiCad's DRC reads the board with its project and finds every net connected.
    const report = join(scratch, 'drc.json');
    execFileSync(CLI, ['pcb', 'drc', '--format', 'json', '--output', report, saved], { env, stdio: 'pipe' });
    expect(existsSync(report)).toBe(true);
    const drc = JSON.parse(readFileSync(report, 'utf8'));
    expect(drc.unconnected_items).toEqual([]);

    // KiCad's resave of a copy, with its project beside it, is the file Leadframe saved.
    const copyPath = join(scratch, 'upgrade', 'blinky.kicad_pcb');
    mkdirSync(join(scratch, 'upgrade'));
    copyFileSync(saved, copyPath);
    copyFileSync(project, copyPath.replace(/\.kicad_pcb$/, '.kicad_pro'));
    execFileSync(CLI, ['pcb', 'upgrade', '--force', copyPath], { env, stdio: 'pipe' });
    const upgraded = readFileSync(copyPath, 'utf8');
    const ours = board.split('\n');
    const theirs = upgraded.split('\n');
    const line = ours.findIndex((l, i) => l !== theirs[i]);
    expect(
      line < 0 && ours.length === theirs.length ? null : { line: line + 1, leadframe: ours[line], kicad: theirs[line] },
    ).toBeNull();
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});
