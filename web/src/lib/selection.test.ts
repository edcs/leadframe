// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from 'node:fs';
import { get } from 'svelte/store';
import { beforeAll, beforeEach, describe, expect, it } from 'vitest';

import type { FoundItems, Geometry, ItemDetail } from './api';
import {
  choiceNote,
  selectionNote,
  footprintOf,
  hitTitle,
  itemTitle,
  menuKey,
  propertyRows,
  trackLength,
  type PropertyRow,
  applySelection,
  isCrossing,
  selectMode,
} from './selection';
import { handleKey } from './keys';
import { BoardStore, type ViewerLike } from './stores';
import { FakeLink, MemoryStorage } from './testing';
import init, { Viewer } from './wasm/lf_wasm.js';

const DIR = new URL('./wasm/', import.meta.url);
const BOARD = new URL(
  '../../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb',
  import.meta.url,
);

/** The footprint block with this UUID, as the server sends it in a change set. */
function footprintBlock(text: string, uuid: string): string {
  const block = [...text.matchAll(/^\t\(footprint [\s\S]*?^\t\)$/gm)]
    .map((m) => m[0])
    .find((b) => b.includes(`(uuid "${uuid}")`));
  if (!block) throw new Error(`no footprint ${uuid}`);
  return block;
}

/** The block with its anchor moved `dx` mm along X. */
function shifted(block: string, dx: number): string {
  return block.replace(
    /^\t\t\(at ([-\d.]+) ([-\d.]+)( [-\d.]+)?\)$/m,
    (_, x: string, y: string, a?: string) => `\t\t(at ${Number(x) + dx} ${y}${a ?? ''})`,
  );
}

const value = (rows: PropertyRow[], name: string) => rows.find((r) => r.name === name)?.value;

let text: string;

beforeAll(async () => {
  await init({ module_or_path: readFileSync(new URL('lf_wasm_bg.wasm', DIR)) });
  text = readFileSync(BOARD, 'utf8');
});

describe('the selection on a live board', () => {
  let viewer: Viewer;
  let store: BoardStore;
  let u1: string;
  let pad: string;

  beforeEach(() => {
    viewer = Viewer.headless(800, 600);
    store = new BoardStore({ viewer: viewer as unknown as ViewerLike, link: new FakeLink(), storage: new MemoryStorage() });
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 0, text, text_variables: {} });
    u1 = (viewer.footprints() as { id: string; reference: string }[]).find((f) => f.reference === 'U1')!.id;
    const pads = viewer.find(JSON.stringify({ kinds: ['pad'], footprint: 'U1', limit: 1 }), '') as FoundItems;
    pad = pads.items[0].id;
  });

  it('selection_follows_change_set', () => {
    store.select([pad]);
    const before = get(store.detail)!;
    expect(before.kind).toBe('pad');
    const x0 = Number(value(propertyRows(before), 'Position X')?.replace(' mm', ''));

    store.handleFrame({
      type: 'change_set',
      board: 'b',
      revision: 1,
      origin: { kind: 'agent', client: 'claude' },
      items: [{ id: u1, deleted: false, sexpr: shifted(footprintBlock(text, u1), 10) }],
    });

    expect(get(store.selection)).toEqual([pad]);
    const after = get(store.detail)!;
    expect(after.id).toBe(pad);
    expect(value(propertyRows(after), 'Position X')).toBe(`${(x0 + 10).toFixed(4).replace(/\.?0+$/, '')} mm`);
  });

  it('selection_clears_on_removal', () => {
    store.select([pad]);
    expect(get(store.detail)).not.toBeNull();
    // A resync whose board no longer has U1, nor so its pad.
    const without = text.replace(footprintBlock(text, u1), '');
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 3, text: without, text_variables: {} });
    expect(get(store.selection)).toEqual([]);
    expect(get(store.detail)).toBeNull();
  });

  it('describes any item in the frame the store holds, the page frame by default', () => {
    store.select([pad]);
    const page = Number(value(propertyRows(get(store.detail)!), 'Position X')?.replace(' mm', ''));
    store.frame.set({ origin: [100, 0] });
    const moved = Number(value(propertyRows(get(store.detail)!), 'Position X')?.replace(' mm', ''));
    expect(moved).toBeCloseTo(page - 100, 6);
  });

  it('drags and rotates a pad’s footprint', () => {
    expect(footprintOf(viewer as unknown as ViewerLike, pad)).toBe(u1);
    expect(footprintOf(viewer as unknown as ViewerLike, u1)).toBe(u1);
    const track = (viewer.find(JSON.stringify({ kinds: ['track'], limit: 1 }), '') as FoundItems).items[0].id;
    expect(footprintOf(viewer as unknown as ViewerLike, track)).toBeNull();
  });

  /** The tracks of the net that has the most. */
  function busiestTracks(): FoundItems {
    const nets = (viewer.nets(null) as { nets: { name: string; tracks: number }[] }).nets;
    const net = nets.reduce((a, b) => (b.tracks > a.tracks ? b : a)).name;
    return viewer.find(JSON.stringify({ kinds: ['track'], nets: [net] }), '') as FoundItems;
  }

  it('escape clears the connection, which is the selection', () => {
    // A track of U1's pad's net, and a press: the connection grows along the copper.
    const tracks = busiestTracks();
    store.select([tracks.items[0].id]);
    let presses = 0;
    while (get(store.selection).length === 1 && presses < 3) {
      store.expandConnection();
      presses++;
    }
    const connection = get(store.selection);
    expect(connection.length).toBeGreaterThan(1);
    expect(connection[0]).toBe(tracks.items[0].id);
    const summary = get(store.selectionSummary)!;
    expect(summary.count).toBe(connection.length);
    // The length the press gives is the sum of the Segment Lengths the properties show.
    const lengths = connection.map((id) => trackLength(viewer.describe(id, '').geometry) ?? 0);
    expect(summary.length).toBeGreaterThan(0);
    expect(summary.length).toBeCloseTo(lengths.reduce((a, b) => a + b, 0), 9);
    handleKey(
      { key: 'Escape', ctrlKey: false, metaKey: false, shiftKey: false, target: null, preventDefault() {} },
      store,
    );
    expect(get(store.selection)).toEqual([]);
    expect(get(store.selectionSummary)).toBeNull();
  });

  it('the connection follows the board, less the items it loses', () => {
    const tracks = busiestTracks();
    store.select([tracks.items[0].id]);
    for (let i = 0; i < 3; i++) store.expandConnection();
    const all = get(store.selection);
    expect(all.length).toBeGreaterThan(2);
    // A resync whose board lacks one of the connection's tracks drops it alone, the first too.
    const segmentOf = (id: string) =>
      [...text.matchAll(/^\t\(segment[\s\S]*?^\t\)$/gm)].map((m) => m[0]).find((b) => b.includes(`(uuid "${id}")`));
    const gone = all.slice(1).find((id) => segmentOf(id))!;
    let without = text.replace(segmentOf(gone)!, '');
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 3, text: without, text_variables: {} });
    expect(get(store.selection)).toEqual(all.filter((id) => id !== gone));
    without = without.replace(segmentOf(all[0])!, '');
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 4, text: without, text_variables: {} });
    expect(get(store.selection)).toEqual(all.filter((id) => id !== gone && id !== all[0]));
  });

  it('names the selected item', () => {
    store.select([pad]);
    expect(itemTitle(get(store.detail)!, get(store.footprints))).toBe('Pad U1.1');
    store.select([u1]);
    expect(itemTitle(get(store.detail)!, get(store.footprints))).toBe('Footprint U1');
  });
});

describe('properties', () => {
  const track: ItemDetail = {
    id: 't',
    kind: 'track',
    properties: [
      { name: 'Layer', value: 'F.Cu' },
      { name: 'Net', value: 'VCC' },
      { name: 'Width', unit: 'mm', value: '0.8' },
      { name: 'End X', unit: 'mm', value: '110.49' },
    ],
    geometry: { type: 'segment', start: { x: 0, y: 0 }, end: { x: 3, y: 4 }, width_mm: 0.8, length_mm: 5 },
  };

  it('says how many items are selected, and their length when they have one', () => {
    expect(selectionNote({ count: 3, length: 12.345 })).toBe('3 items selected, length 12.35 mm');
    expect(selectionNote({ count: 2, length: 0 })).toBe('2 items selected');
  });

  it('shows each property with its unit, and a track’s length after its width', () => {
    expect(propertyRows(track)).toEqual([
      { name: 'Layer', value: 'F.Cu' },
      { name: 'Net', value: 'VCC' },
      { name: 'Width', value: '0.8 mm' },
      { name: 'Segment Length', value: '5 mm' },
      { name: 'End X', value: '110.49 mm' },
    ]);
  });

  it('takes a track’s length from get_item, and gives none for a drawn line', () => {
    const arc: Geometry = {
      type: 'arc',
      start: { x: 1, y: 0 },
      mid: { x: 0, y: -1 },
      end: { x: -1, y: 0 },
      center: { x: 0, y: 0 },
      radius_mm: 1,
      width_mm: 0.2,
      length_mm: Math.PI,
    };
    expect(trackLength(arc)).toBe(Math.PI);
    expect(trackLength({ type: 'segment', start: { x: 0, y: 0 }, end: { x: 0, y: 2 }, width_mm: 1 })).toBeNull();
    expect(trackLength(null)).toBeNull();
  });

  it('shows the length the live viewer’s get_item gives for a track', () => {
    const viewer = Viewer.headless(400, 300);
    viewer.load_snapshot(text, 0, '{}', '{}');
    const id = (viewer.find(JSON.stringify({ kinds: ['track'], limit: 1 }), '') as FoundItems).items[0].id;
    const detail = viewer.describe(id, '') as ItemDetail;
    const g = detail.geometry as Extract<Geometry, { type: 'segment' }>;
    expect(g.length_mm).toBeCloseTo(Math.hypot(g.end.x - g.start.x, g.end.y - g.start.y), 9);
    expect(propertyRows(detail).find((r) => r.name === 'Segment Length')).toBeDefined();
  });

  it('names a pad with no number by its footprint alone', () => {
    const fp = { id: 'f', reference: 'P101', value: '', x: 0, y: 0, angle: 0, layer: 'F.Cu', pad_count: 1 };
    const pad: ItemDetail = { id: 'p', kind: 'pad', owner: 'f', properties: [{ name: 'Pad Number', value: '' }] };
    expect(itemTitle(pad, [fp])).toBe('Pad P101');
    expect(itemTitle({ id: 'z', kind: 'zone', properties: [{ name: 'Net', value: 'GND' }] }, [])).toBe('Zone GND');
  });

  it('shows degrees with a degree sign', () => {
    expect(propertyRows({ id: 'p', kind: 'pad', properties: [{ name: 'Orientation', unit: 'deg', value: '90' }] }))
      .toEqual([{ name: 'Orientation', value: '90°' }]);
  });

  it('shows a dragged footprint where the preview has it, in the page frame', () => {
    const fp: ItemDetail = {
      id: 'f',
      kind: 'footprint',
      properties: [
        { name: 'Position X', unit: 'mm', value: '10' },
        { name: 'Position Y', unit: 'mm', value: '20' },
      ],
    };
    expect(propertyRows(fp, { x: 12.5, y: 21 })).toEqual([
      { name: 'Position X', value: '12.5 mm' },
      { name: 'Position Y', value: '21 mm' },
    ]);
  });
});

describe('the pick list', () => {
  it('names a hit by its kind and label', () => {
    expect(hitTitle({ id: '1', kind: 'pad', label: 'U1.1' })).toBe('Pad U1.1');
    expect(hitTitle({ id: '2', kind: 'zone', label: 'zone' })).toBe('Zone');
    expect(hitTitle({ id: '3', kind: 'track', label: 'VCC' })).toBe('Track VCC');
  });

  it('notes where each entry is, so two tracks of one net tell apart', () => {
    const track: ItemDetail = {
      id: 't',
      kind: 'track',
      properties: [{ name: 'Layer', value: 'F.Cu' }],
      geometry: { type: 'segment', start: { x: 0, y: 0 }, end: { x: 3, y: 4 }, width_mm: 0.8, length_mm: 5 },
    };
    expect(choiceNote(track)).toBe('F.Cu, length 5 mm');
    const via: ItemDetail = {
      id: 'v',
      kind: 'via',
      properties: [
        { name: 'Layer Top', value: 'F.Cu' },
        { name: 'Layer Bottom', value: 'B.Cu' },
      ],
    };
    expect(choiceNote(via)).toBe('F.Cu to B.Cu');
    const fp: ItemDetail = {
      id: 'f',
      kind: 'footprint',
      properties: [
        { name: 'Layer', value: 'F.Cu' },
        { name: 'Value', value: '100nF' },
      ],
    };
    expect(choiceNote(fp)).toBe('100nF, F.Cu');
    expect(choiceNote({ id: 'g', kind: 'group', properties: [] })).toBe('');
  });

  it('moves with the arrows, wraps, chooses with Enter or a digit, and closes with Esc', () => {
    expect(menuKey('ArrowDown', 0, 3)).toEqual({ kind: 'move', index: 1 });
    expect(menuKey('ArrowDown', 2, 3)).toEqual({ kind: 'move', index: 0 });
    expect(menuKey('ArrowUp', 0, 3)).toEqual({ kind: 'move', index: 2 });
    expect(menuKey('Home', 2, 3)).toEqual({ kind: 'move', index: 0 });
    expect(menuKey('End', 0, 3)).toEqual({ kind: 'move', index: 2 });
    expect(menuKey('Enter', 1, 3)).toEqual({ kind: 'choose', index: 1 });
    expect(menuKey(' ', 1, 3)).toEqual({ kind: 'choose', index: 1 });
    expect(menuKey('2', 0, 3)).toEqual({ kind: 'choose', index: 1 });
    expect(menuKey('9', 0, 3)).toBeNull();
    expect(menuKey('Escape', 1, 3)).toEqual({ kind: 'close' });
    expect(menuKey('x', 1, 3)).toBeNull();
  });
});

describe('the selection\'s modifiers and boxes', () => {
  const e = (shiftKey = false, ctrlKey = false, metaKey = false) => ({ shiftKey, ctrlKey, metaKey });

  it('modifiers_follow_kicad', () => {
    expect(selectMode(e(), false)).toBe('replace');
    expect(selectMode(e(true), false)).toBe('add');
    expect(selectMode(e(true, true), false)).toBe('remove');
    expect(selectMode(e(false, true), false)).toBe('toggle');
    // On a Mac, Cmd stands for Ctrl.
    expect(selectMode(e(false, false, true), true)).toBe('toggle');
    expect(selectMode(e(true, false, true), true)).toBe('remove');
    expect(selectMode(e(false, true), true)).toBe('replace');
    expect(selectMode(e(false, false, true), false)).toBe('replace');
  });

  it('applies a mode to the selection, keeping the order items were selected in', () => {
    expect(applySelection(['a', 'b'], ['c', 'c'], 'replace')).toEqual(['c']);
    expect(applySelection(['b', 'a'], ['a', 'c'], 'add')).toEqual(['b', 'a', 'c']);
    expect(applySelection(['a', 'b', 'c'], ['b', 'd'], 'remove')).toEqual(['a', 'c']);
    expect(applySelection(['a', 'b'], ['a', 'c'], 'toggle')).toEqual(['b', 'c']);
  });

  it('a_left_to_right_box_takes_enclosed_items_and_right_to_left_takes_crossed_ones', () => {
    expect(isCrossing({ x: 10, y: 10 }, { x: 20, y: 0 })).toBe(false);
    expect(isCrossing({ x: 20, y: 0 }, { x: 10, y: 10 })).toBe(true);
    expect(isCrossing({ x: 10, y: 0 }, { x: 10, y: 10 })).toBe(false);
  });
});
