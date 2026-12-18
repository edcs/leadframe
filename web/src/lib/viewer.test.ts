// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from 'node:fs';
import { beforeAll, beforeEach, describe, expect, it } from 'vitest';

// The generated bindings: `pnpm -C web build:wasm` writes them.
import type { FoundItem, FoundItems, ItemDetail, Measured, NetList, PointMm, UnconnectedItem } from './api';
import init, { Viewer } from './wasm/lf_wasm.js';

const DIR = new URL('./wasm/', import.meta.url);
const BOARD = new URL(
  '../../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb',
  import.meta.url,
);

interface Footprint {
  id: string;
  reference: string;
  value: string;
  x: number;
  y: number;
  angle: number;
  layer: string;
  pad_count: number;
}

/** One footprint block of the board file, as the server sends it in a change set. */
function footprintBlocks(text: string): string[] {
  return [...text.matchAll(/^\t\(footprint [\s\S]*?^\t\)$/gm)].map((m) => m[0]);
}

function uuidOf(block: string): string {
  const m = /^\t\t\(uuid "([^"]+)"\)$/m.exec(block);
  if (!m) throw new Error('a footprint with no uuid');
  return m[1];
}

/** The block with its anchor at `x` mm, the way the server writes a moved footprint. */
function movedTo(block: string, x: number): string {
  return block.replace(
    /^\t\t\(at [-\d.]+ ([-\d.]+)( [-\d.]+)?\)$/m,
    (_, y: string, a?: string) => `\t\t(at ${x} ${y}${a ?? ''})`,
  );
}

function changeSet(revision: number, items: object[]): string {
  return JSON.stringify({ revision, origin: { kind: 'browser' }, items });
}

function find(viewer: Viewer, id: string): Footprint {
  const fp = (viewer.footprints() as Footprint[]).find((f) => f.id === id);
  if (!fp) throw new Error(`no footprint ${id}`);
  return fp;
}

/** Whether the footprint is among the items under a canvas pixel, with no tolerance. */
function under(px: number, py: number, id: string): boolean {
  return (viewer.hits(px, py, 0) as { id: string }[]).some((h) => h.id === id);
}

/** Whether any footprint is under a canvas pixel, with no tolerance. */
function anyFootprint(px: number, py: number): boolean {
  return (viewer.hits(px, py, 0) as { kind: string }[]).some((h) => h.kind === 'footprint');
}

let text: string;
let blocks: string[];
let viewer: Viewer;

beforeAll(async () => {
  await init({ module_or_path: readFileSync(new URL('lf_wasm_bg.wasm', DIR)) });
  text = readFileSync(BOARD, 'utf8');
  blocks = footprintBlocks(text);
});

beforeEach(() => {
  viewer = Viewer.headless(800, 600);
  viewer.load_snapshot(text, 0, '{}', '{}');
});

describe('the replica', () => {
  it('has every footprint of the snapshot', () => {
    expect(blocks.length).toBe(63);
    expect(viewer.footprints().length).toBe(blocks.length);
  });

  it('moves a footprint when a change set says so', () => {
    const block = blocks[0];
    const id = uuidOf(block);
    const applied = viewer.apply_change_set(
      changeSet(1, [{ id, deleted: false, sexpr: movedTo(block, 120.5) }]),
    );
    expect(applied).toBe(true);
    const moved = find(viewer, id);
    expect(moved.x).toBeCloseTo(120.5, 6);
    expect(moved.y).toBeCloseTo(78.867, 6);
    expect(moved.angle).toBeCloseTo(180, 6);
    expect(viewer.revision()).toBe(1);
  });

  it('ignores a change set that is not newer than the board', () => {
    const block = blocks[0];
    const id = uuidOf(block);
    const first = changeSet(2, [{ id, deleted: false, sexpr: movedTo(block, 120.5) }]);
    const stale = changeSet(2, [{ id, deleted: false, sexpr: movedTo(block, 99) }]);
    const older = changeSet(1, [{ id, deleted: false, sexpr: movedTo(block, 98) }]);
    expect(viewer.apply_change_set(first)).toBe(true);
    expect(viewer.apply_change_set(stale)).toBe(false);
    expect(viewer.apply_change_set(older)).toBe(false);
    expect(find(viewer, id).x).toBeCloseTo(120.5, 6);
    expect(viewer.revision()).toBe(2);
  });

  it('removes a deleted footprint', () => {
    const id = uuidOf(blocks[3]);
    expect(viewer.apply_change_set(changeSet(1, [{ id, deleted: true, sexpr: null }]))).toBe(true);
    const left = viewer.footprints() as Footprint[];
    expect(left.length).toBe(blocks.length - 1);
    expect(left.some((f) => f.id === id)).toBe(false);
  });

  it('keeps the pads of a replaced footprint', () => {
    const block = blocks.find((b) => (b.match(/^\t\t\(pad /gm) ?? []).length >= 2);
    if (!block) throw new Error('no footprint with pads');
    const id = uuidOf(block);
    const pads = (block.match(/^\t\t\(pad /gm) ?? []).length;
    expect(find(viewer, id).pad_count).toBe(pads);
    viewer.apply_change_set(changeSet(1, [{ id, deleted: false, sexpr: movedTo(block, 50) }]));
    const after = find(viewer, id);
    expect(after.pad_count).toBe(pads);
    expect(after.x).toBeCloseTo(50, 6);
  });

  it('rejects malformed input without panicking', () => {
    expect(() => viewer.apply_change_set('not json')).toThrow();
    expect(() =>
      viewer.apply_change_set(changeSet(1, [{ id: 'x', deleted: false, sexpr: '(((' }])),
    ).toThrow();
    expect(() => viewer.load_snapshot('(kicad_pcb', 0, '{}', '{}')).toThrow();
    expect(() => viewer.preview_move('nope', 1, 1)).toThrow();
  });
});

describe('a change set that cannot be applied', () => {
  it('leaves the board alone and makes the viewer stale until a snapshot', () => {
    const before = JSON.stringify(viewer.footprints());
    // Item 0 is replaced by footprint 1's text, which claims footprint 1's key.
    const clash = changeSet(1, [
      { id: uuidOf(blocks[0]), deleted: false, sexpr: blocks[1] },
    ]);
    expect(viewer.is_stale()).toBe(false);
    expect(() => viewer.apply_change_set(clash)).toThrow(/new snapshot/);
    expect(viewer.is_stale()).toBe(true);
    expect(JSON.stringify(viewer.footprints())).toBe(before);
    const good = changeSet(2, [
      { id: uuidOf(blocks[0]), deleted: false, sexpr: movedTo(blocks[0], 60) },
    ]);
    expect(() => viewer.apply_change_set(good)).toThrow(/stale/);
    viewer.load_snapshot(text, 2, '{}', '{}');
    expect(viewer.is_stale()).toBe(false);
    expect(viewer.apply_change_set(changeSet(3, JSON.parse(good).items))).toBe(true);
  });
});

describe('previews', () => {
  it('move the drawing but not the board', () => {
    viewer.fit();
    const fp = (viewer.footprints() as Footprint[])[0];
    const [px, py] = viewer.to_screen(fp.x, fp.y);
    expect(under(px, py, fp.id)).toBe(true);
    viewer.preview_move(fp.id, fp.x + 20, fp.y);
    expect(viewer.revision()).toBe(0);
    expect(find(viewer, fp.id).x).toBeCloseTo(fp.x, 6);
    // Picking reads the board, which a preview leaves where it is.
    expect(under(px, py, fp.id)).toBe(true);
    viewer.end_preview();
    expect(under(px, py, fp.id)).toBe(true);
  });

  it('of several items leave the board alone, and refuse what it lacks', () => {
    const [a, b] = viewer.footprints() as Footprint[];
    viewer.preview_items(JSON.stringify([a.id, b.id]), 5, -5);
    expect(find(viewer, a.id).x).toBeCloseTo(a.x, 6);
    expect(find(viewer, b.id).y).toBeCloseTo(b.y, 6);
    expect(viewer.revision()).toBe(0);
    expect(() => viewer.preview_items('["nope"]', 1, 1)).toThrow();
    expect(() => viewer.preview_items('{', 1, 1)).toThrow();
    viewer.end_preview();
  });

  it('end when a change set for the item arrives', () => {
    const block = blocks[0];
    const id = uuidOf(block);
    viewer.preview_move(id, 10, 10);
    viewer.apply_change_set(changeSet(1, [{ id, deleted: false, sexpr: movedTo(block, 250) }]));
    viewer.end_preview();
    const fp = find(viewer, id);
    expect(fp.x).toBeCloseTo(250, 6);
    viewer.fit();
    const [px, py] = viewer.to_screen(250, fp.y);
    expect(under(px, py, id)).toBe(true);
  });
});

describe('the view', () => {
  it('step_reports_idle_on_an_empty_board', () => {
    const empty = Viewer.headless(800, 600);
    expect(empty.step(4)).toBe(0);
  });

  it('step_takes_a_non_finite_budget_as_none', () => {
    expect(() => viewer.step(Number.NaN)).not.toThrow();
    expect(() => viewer.step(Number.POSITIVE_INFINITY)).not.toThrow();
    expect(() => viewer.step(-1)).not.toThrow();
  });

  it('picks the footprint under a pixel after fit', () => {
    viewer.fit();
    const fps = viewer.footprints() as Footprint[];
    let hits = 0;
    for (const fp of fps) {
      const [px, py] = viewer.to_screen(fp.x, fp.y);
      if (under(px, py, fp.id)) hits++;
    }
    expect(hits).toBeGreaterThan(fps.length / 2);
    expect(anyFootprint(0, 0)).toBe(false);
  });

  it('pans and zooms about a point', () => {
    viewer.fit();
    const fp = (viewer.footprints() as Footprint[])[0];
    const [px, py] = viewer.to_screen(fp.x, fp.y);
    viewer.zoom_at(px, py, 2);
    const [zx, zy] = viewer.to_screen(fp.x, fp.y);
    expect(zx).toBeCloseTo(px, 3);
    expect(zy).toBeCloseTo(py, 3);
    viewer.pan(10, -5);
    const [mx, my] = viewer.to_screen(fp.x, fp.y);
    expect(mx).toBeCloseTo(zx + 10, 3);
    expect(my).toBeCloseTo(zy - 5, 3);
  });

  it('lists layers and hides one', () => {
    const layers = viewer.layers() as { name: string; color: string; visible: boolean }[];
    // The list goes by the board's own names: this board calls F.Cu `top_layer`.
    expect(layers.find((l) => l.name === 'F.Cu')).toBeUndefined();
    const fcu = layers.find((l) => l.name === 'top_layer');
    expect(fcu?.visible).toBe(true);
    expect(fcu?.color).toMatch(/^#[0-9a-f]{6}$/);
    // Either name hides it.
    viewer.set_layer_visible('F.Cu', false);
    const after = viewer.layers() as typeof layers;
    expect(after.find((l) => l.name === 'top_layer')?.visible).toBe(false);
    viewer.set_layer_visible('top_layer', true);
    const again = viewer.layers() as typeof layers;
    expect(again.find((l) => l.name === 'top_layer')?.visible).toBe(true);
    expect(() => viewer.set_layer_visible('No.Such', false)).toThrow();
  });
});

/** `describe` is `get_item` less the board file text, with the item's net. */
type Described = Omit<ItemDetail, 'sexpr'> & { net: string | null };

/** An item `find` found; the ones these tests look for all have a position. */
type Found = Omit<FoundItem, 'position_mm'> & { position_mm: PointMm };
type FoundList = Omit<FoundItems, 'items'> & { items: Found[] };

interface Hit {
  id: string;
  kind: string;
  label: string;
}

function findItems(query: object, frame = ''): FoundList {
  return viewer.find(JSON.stringify(query), frame) as FoundList;
}

/** The pads of a footprint, by `find`. */
function padsOf(reference: string): Found[] {
  return findItems({ footprint: reference, kinds: ['pad'] }).items;
}

describe('inspection', () => {
  it('hits_order: lists what is under a pixel, items on the active layer first', () => {
    viewer.fit();
    const pad = padsOf('U3')[0];
    const { x, y } = pad.position_mm;
    // Zoom in, so a pixel is a fraction of the pad.
    const [px, py] = viewer.to_screen(x, y);
    viewer.zoom_at(px, py, 8);
    const [sx, sy] = viewer.to_screen(x, y);
    const hits = viewer.hits(sx, sy) as Hit[];
    expect(hits.length).toBeGreaterThan(0);
    for (const h of hits) {
      expect(typeof h.id).toBe('string');
      expect(typeof h.kind).toBe('string');
      expect(typeof h.label).toBe('string');
    }
    const ids = hits.map((h) => h.id);
    expect(ids).toContain(pad.id);
    expect(ids).toContain(pad.owner);
    // A pad is labelled as `REF.PAD`, a footprint by its reference.
    expect(hits.find((h) => h.id === pad.id)?.label).toMatch(/^U3\./);
    expect(hits.find((h) => h.id === pad.owner)?.label).toBe('U3');
    // The same pixel gives the same list; empty space gives none.
    expect(viewer.hits(sx, sy)).toEqual(hits);
    viewer.pan(100000, 0);
    expect(viewer.hits(sx, sy)).toEqual([]);
    viewer.pan(-100000, 0);
  });

  it('hits_order: the active layer comes first', () => {
    viewer.fit();
    const u3 = findItems({ text: 'U3', kinds: ['footprint'] }).items[0];
    const children = findItems({ footprint: 'U3' }).items;
    const layersOf = new Map(children.map((c) => [c.id, c.layers]));
    layersOf.set(u3.id, u3.layers);
    const [cx, cy] = viewer.to_screen(u3.position_mm.x, u3.position_mm.y);
    viewer.zoom_at(cx, cy, 6);
    let mixed = 0;
    for (const active of ['F.Cu', 'F.SilkS', 'F.Fab']) {
      viewer.set_view_options(JSON.stringify({ active_layer: active }));
      for (const child of children) {
        const [px, py] = viewer.to_screen(child.position_mm.x, child.position_mm.y);
        const ids = (viewer.hits(px, py) as Hit[]).map((h) => h.id);
        const onActive = ids.map((id) => (layersOf.get(id) ?? []).includes(active));
        // Every hit on the active layer is listed before any hit that is not.
        expect(onActive.join()).toBe([...onActive].sort((a, b) => Number(b) - Number(a)).join());
        if (onActive.includes(true) && onActive.includes(false)) mixed++;
      }
    }
    expect(mixed).toBeGreaterThan(0);
    // A hidden layer's items aren't hit.
    viewer.set_view_options('{"active_layer": null}');
    const silk = children.find((c) => c.kind === 'shape' && c.layers.join() === 'F.SilkS')!;
    const [sx, sy] = viewer.to_screen(silk.position_mm.x, silk.position_mm.y);
    expect((viewer.hits(sx, sy) as Hit[]).map((h) => h.id)).toContain(silk.id);
    viewer.set_layer_visible('F.SilkS', false);
    expect((viewer.hits(sx, sy) as Hit[]).map((h) => h.id)).not.toContain(silk.id);
  });

  it('describe_pad_in_aux_frame: gives what get_item does, in the frame asked for', () => {
    const pad = padsOf('U3')[0];
    const page = viewer.describe(pad.id, '') as Described;
    expect(page.kind).toBe('pad');
    expect(page.owner).toBe(pad.owner);
    expect(page.net).toBe(pad.net ?? null);
    expect(Array.isArray(page.properties)).toBe(true);
    expect(page.approximate).toBe(false);
    expect(page.frame ?? undefined).toBeUndefined();
    const at = (d: Described) => {
      const g = d.geometry;
      if (g?.type !== 'pad') throw new Error('a pad has pad geometry');
      return g.position;
    };
    expect(at(page).x).toBeCloseTo(pad.position_mm.x, 9);
    expect(at(page).y).toBeCloseTo(pad.position_mm.y, 9);
    // The board's `aux_axis_origin` is (62.23, 153.67); the aux frame measures from it.
    const aux = viewer.describe(pad.id, JSON.stringify({ origin: 'aux', y_up: false })) as Described;
    expect(aux.kind).toBe('pad');
    expect(aux.frame).toEqual({ origin: 'aux', y_up: false });
    expect(at(aux).x).toBeCloseTo(at(page).x - 62.23, 6);
    expect(at(aux).y).toBeCloseTo(at(page).y - 153.67, 6);
    // Y up flips the sign of Y about the origin.
    const up = viewer.describe(pad.id, JSON.stringify({ origin: 'aux', y_up: true })) as Described;
    expect(at(up).x).toBeCloseTo(at(aux).x, 6);
    expect(at(up).y).toBeCloseTo(-at(aux).y, 6);
    // By reference too, as the server takes it.
    expect((viewer.describe('U3', '') as Described).kind).toBe('footprint');
    expect(() => viewer.describe('NOPE', '')).toThrow();
    expect(() =>
      viewer.describe(pad.id, JSON.stringify({ origin: [Number.MAX_VALUE, 0] })),
    ).toThrow();
  });

  it('hits within five pixels of an item, as KiCad collects them', () => {
    viewer.fit();
    const pad = padsOf('U3')[0];
    const box = pad.bbox_mm!;
    const y = (box.y_min + box.y_max) / 2;
    const [cx, cy] = viewer.to_screen(box.x_max, y);
    viewer.zoom_at(cx, cy, 8);
    const [ex, ey] = viewer.to_screen(box.x_max, y);
    const ids = (dx: number) => (viewer.hits(ex + dx, ey) as Hit[]).map((h) => h.id);
    expect(ids(-1)).toContain(pad.id);
    // 3 px past the edge is still within KiCad's 5 px guide, 8 px is not.
    expect(ids(3)).toContain(pad.id);
    expect(ids(4.5)).toContain(pad.id);
    expect(ids(8)).not.toContain(pad.id);
    // A tolerance given in CSS pixels replaces the guide's: none hits only the pad itself.
    const exact = (dx: number, tolerance: number) =>
      (viewer.hits(ex + dx, ey, tolerance) as Hit[]).map((h) => h.id);
    expect(exact(-1, 0)).toContain(pad.id);
    expect(exact(3, 0)).not.toContain(pad.id);
    expect(exact(8, 10)).toContain(pad.id);
    expect(() => viewer.hits(ex, ey, -1)).toThrow();
  });

  it('hits within five CSS pixels at a device pixel ratio of 2', () => {
    viewer.fit();
    const pad = padsOf('U3')[0];
    const box = pad.bbox_mm!;
    const y = (box.y_min + box.y_max) / 2;
    const [cx, cy] = viewer.to_screen(box.x_max, y);
    viewer.zoom_at(cx, cy, 8);
    const [ex, ey] = viewer.to_screen(box.x_max, y);
    const ids = (dx: number) => (viewer.hits(ex + dx, ey) as Hit[]).map((h) => h.id);
    const chosen = (dx: number) => {
      const c = viewer.selection_candidates(ex + dx, ey) as { items: Hit[]; more: Hit[] };
      return [...c.items, ...c.more].map((h) => h.id);
    };
    viewer.set_pixel_ratio(2);
    try {
      // Canvas pixels are device pixels: 8 of them is 4 CSS pixels, within the 5.
      expect(ids(8)).toContain(pad.id);
      expect(chosen(8)).toContain(pad.id);
      expect(ids(14)).not.toContain(pad.id);
    } finally {
      viewer.set_pixel_ratio(1);
    }
    expect(ids(8)).not.toContain(pad.id);
  });

  it('snap finds the corners of the board outline and pad centres', () => {
    viewer.fit();
    const [cx, cy] = viewer.to_screen(100, 100);
    viewer.zoom_at(cx, cy, 4);
    const snapNear = (x: number, y: number, dx = 2, dy = 1) => {
      const [px, py] = viewer.to_screen(x, y);
      return viewer.snap(px + dx, py + dy, 6) as { x: number; y: number; id: string } | undefined;
    };
    // The corners of the board outline: each edge segment starts at one.
    const edges = findItems({ kinds: ['shape'], layers: ['Edge.Cuts'] }).items;
    expect(edges.length).toBeGreaterThan(2);
    for (const edge of edges) {
      const { x, y } = edge.position_mm;
      const hit = snapNear(x, y);
      expect(hit, `the corner (${x}, ${y})`).toBeTruthy();
      expect(hit!.x).toBeCloseTo(x, 6);
      expect(hit!.y).toBeCloseTo(y, 6);
    }
    // A pad snaps by its centre and by its edge midpoints.
    const pad = padsOf('U3')[0];
    const centre = snapNear(pad.position_mm.x, pad.position_mm.y, 0, 0)!;
    expect(centre.x).toBeCloseTo(pad.position_mm.x, 6);
    expect(centre.y).toBeCloseTo(pad.position_mm.y, 6);
    // Nothing near, nothing returned.
    expect(viewer.snap(-1000, -1000, 6)).toBeUndefined();
  });

  it('view_options reports a preset moving the active layer and the back view', () => {
    const state = () => viewer.view_options() as { active_layer: string | null; from_back: boolean };
    expect(state()).toMatchObject({ active_layer: null, from_back: false });
    viewer.apply_preset('back');
    // The demo names its copper layers for the user.
    expect(state()).toEqual(expect.objectContaining({ active_layer: 'bottom_layer', from_back: true }));
    viewer.apply_preset('front');
    expect(state()).toEqual(expect.objectContaining({ active_layer: 'top_layer', from_back: false }));
  });

  it('set_view_options changes only what it is given', () => {
    viewer.fit();
    const fp = findItems({ footprint: 'U3' }).items[0];
    const [px, py] = viewer.to_screen(fp.position_mm.x, fp.position_mm.y);
    viewer.set_view_options('{"from_back": true}');
    const [bx] = viewer.to_screen(fp.position_mm.x, fp.position_mm.y);
    expect(bx).toBeCloseTo(800 - px, 3);
    // Another field leaves from_back as it was.
    viewer.set_view_options('{"high_contrast": true}');
    expect(viewer.to_screen(fp.position_mm.x, fp.position_mm.y)[0]).toBeCloseTo(bx, 6);
    viewer.set_view_options('{"active_layer": "B.Cu"}');
    viewer.set_view_options('{}');
    expect(viewer.to_screen(fp.position_mm.x, fp.position_mm.y)[0]).toBeCloseTo(bx, 6);
    viewer.set_view_options('{"from_back": false}');
    expect(viewer.to_screen(fp.position_mm.x, fp.position_mm.y)[0]).toBeCloseTo(px, 6);
  });

  it('find_by_text: finds footprints and fields by the text they hold', () => {
    const found = findItems({ text: 'u3' });
    expect(found.revision).toBe(0);
    expect(found.frame).toEqual({ origin: 'page', y_up: false });
    expect(found.truncated).toBe(false);
    const kinds = new Set(found.items.map((i) => i.kind));
    expect(kinds.has('footprint')).toBe(true);
    const u3 = (viewer.footprints() as Footprint[]).find((f) => f.reference === 'U3')!;
    expect(found.items.some((i) => i.id === u3.id)).toBe(true);
    expect(() => viewer.find(JSON.stringify({ kinds: ['nope'] }), '')).toThrow();
    expect(() => viewer.find('not json', '')).toThrow();
  });

  it('lists nets with their classes, or one net with its pads', () => {
    const all = viewer.nets(undefined) as NetList;
    expect(all.nets.length).toBeGreaterThan(1);
    const one = viewer.nets(all.nets[0].name) as NetList;
    expect(one.nets).toHaveLength(1);
    expect(one.nets[0].pad_refs?.length).toBe(all.nets[0].pads);
    expect(() => viewer.nets('No such net')).toThrow();
    const name = all.nets.find((n) => n.name.length > 2)!.name;
    const part = name.slice(1, -1).toUpperCase();
    const found = viewer.nets_matching(part) as NetList;
    expect(found.nets.map((n) => n.name)).toContain(name);
    expect(found.nets.every((n) => n.name.toLowerCase().includes(part.toLowerCase()))).toBe(true);
    expect((viewer.nets_matching('no such net anywhere') as NetList).nets).toEqual([]);
  });

  it('lists the missing connections its own engine finds, as the nets count them', () => {
    const all = viewer.unconnected(null) as UnconnectedItem[];
    const nets = (viewer.nets(undefined) as NetList).nets;
    expect(all.length).toBe(nets.reduce((sum, n) => sum + n.unconnected, 0));
    for (const item of all) {
      const { from, to } = item;
      expect(Math.hypot(to.position_mm.x - from.position_mm.x, to.position_mm.y - from.position_mm.y)).toBeCloseTo(
        item.length_mm,
        6,
      );
    }
    for (const net of nets.filter((n) => n.unconnected > 0)) {
      const some = viewer.unconnected(net.name) as UnconnectedItem[];
      expect(some).toHaveLength(net.unconnected);
      expect(some.every((i) => i.net === net.name)).toBe(true);
    }
    expect(() => viewer.unconnected('No such net')).toThrow();
  });

  it('measure_matches_server: gives the numbers the server gives for U3 and U1', () => {
    const m = viewer.measure('"U3"', '"U1"', '') as Measured;
    // The server's `measure` of U3 and U1 on pic_programmer, from lf-api's `Workspace`:
    // {"anchors":{"angle_deg":-24.77514056883192,"distance":90.91816375180484,
    // "dx":82.55,"dy":38.099999999999994},"bbox_centers":{"angle_deg":-31.50347992287751,
    // "distance":99.37152471490828,"dx":84.72499950000001,"dy":51.926625},
    // "gap_mm":82.59405907262784,"revision":0}
    expect(m.revision).toBe(0);
    expect(m.frame).toEqual({ origin: 'page', y_up: false });
    expect(m.anchors.dx).toBeCloseTo(82.55, 9);
    expect(m.anchors.dy).toBeCloseTo(38.1, 9);
    expect(m.anchors.distance).toBeCloseTo(90.91816375180484, 9);
    expect(m.anchors.angle_deg).toBeCloseTo(-24.77514056883192, 9);
    expect(m.bbox_centers.dx).toBeCloseTo(84.72499950000001, 9);
    expect(m.bbox_centers.dy).toBeCloseTo(51.926625, 9);
    expect(m.bbox_centers.distance).toBeCloseTo(99.37152471490828, 9);
    expect(m.bbox_centers.angle_deg).toBeCloseTo(-31.50347992287751, 9);
    expect(m.gap_mm).toBeCloseTo(82.59405907262784, 9);
    // A point, and an item by its UUID.
    const u1 = (viewer.footprints() as Footprint[]).find((f) => f.reference === 'U1')!;
    const p = viewer.measure('[0, 0]', JSON.stringify(u1.id), '') as Measured;
    expect(p.anchors.dx).toBeCloseTo(u1.x, 9);
    expect(p.gap_mm ?? undefined).toBeUndefined();
    expect(() => viewer.measure('"NOPE"', '"U1"', '')).toThrow();
  });

  it('cursor and snap: convert a pixel through the camera, mirrored from the back', () => {
    viewer.fit();
    const u3 = (viewer.footprints() as Footprint[]).find((f) => f.reference === 'U3')!;
    const [px, py] = viewer.to_screen(u3.x, u3.y);
    const c = viewer.cursor(px, py, '') as { x: number; y: number };
    expect(c.x).toBeCloseTo(u3.x, 3);
    expect(c.y).toBeCloseTo(u3.y, 3);
    // The aux frame moves the origin, and Y up flips the axis.
    const up = viewer.cursor(px, py, JSON.stringify({ origin: [10, 20], y_up: true })) as typeof c;
    expect(up.x).toBeCloseTo(u3.x - 10, 3);
    expect(up.y).toBeCloseTo(-(u3.y - 20), 3);
    // Snap goes to an anchor within the radius, and to nothing outside it.
    const near = viewer.snap(px + 2, py + 1, 6) as { x: number; y: number; id: string } | undefined;
    expect(near).toBeTruthy();
    expect(near!.id).toBeTruthy();
    const [sx, sy] = viewer.to_screen(near!.x, near!.y);
    expect(Math.hypot(sx - (px + 2), sy - (py + 1))).toBeLessThanOrEqual(6.5);
    expect(viewer.snap(0, 0, 3)).toBeUndefined();
    // Seen from the back, the same board point is at the mirrored pixel.
    viewer.set_view_options(JSON.stringify({ from_back: true }));
    const [bx, by] = viewer.to_screen(u3.x, u3.y);
    expect(bx).toBeCloseTo(800 - px, 3);
    expect(by).toBeCloseTo(py, 3);
    const back = viewer.cursor(bx, by, '') as typeof c;
    expect(back.x).toBeCloseTo(u3.x, 3);
    expect(back.y).toBeCloseTo(u3.y, 3);
  });

  it('inspector_follows_change_set: finds and measures a moved footprint', () => {
    const block = blocks.find((b) => /\(property "Reference" "U3"/.test(b))!;
    const id = uuidOf(block);
    const before = findItems({ text: 'U3' });
    const was = before.items.find((i) => i.id === id)!.position_mm;
    expect(viewer.apply_change_set(changeSet(1, [{ id, sexpr: movedTo(block, 30) }]))).toBe(true);
    const after = findItems({ text: 'U3' });
    expect(after.revision).toBe(1);
    expect(after.items.find((i) => i.id === id)!.position_mm.x).toBeCloseTo(30, 6);
    expect(was.x).not.toBeCloseTo(30, 3);
    // Its pads moved with it, and hit testing sees them there.
    const pad = padsOf('U3')[0];
    viewer.fit();
    const [px, py] = viewer.to_screen(pad.position_mm.x, pad.position_mm.y);
    expect((viewer.hits(px, py) as Hit[]).map((h) => h.id)).toContain(pad.id);
    const m = viewer.measure('[0, 0]', '"U3"', '') as Measured;
    expect(m.anchors.dx).toBeCloseTo(30, 6);
    // A snapshot replaces the index too.
    viewer.load_snapshot(text, 5, '{}', '{}');
    const reset = findItems({ text: 'U3' });
    expect(reset.items.find((i) => i.id === id)!.position_mm.x).toBeCloseTo(was.x, 6);
  });

  it('selection, highlight, view options and presets', () => {
    const u3 = (viewer.footprints() as Footprint[]).find((f) => f.reference === 'U3')!;
    viewer.set_selection(JSON.stringify([u3.id, 'U1']));
    viewer.set_selection('[]');
    viewer.set_highlight(JSON.stringify({ ids: ['U3'] }));
    viewer.set_highlight(JSON.stringify({ net: 'GND' }));
    viewer.set_highlight('null');
    viewer.set_view_options(
      JSON.stringify({
        high_contrast: true,
        active_layer: 'B.Cu',
        zone_display: 'outline',
        from_back: false,
      }),
    );
    // Fields left out keep their value; null puts the active layer back.
    viewer.set_view_options('{"from_back": true}');
    viewer.set_view_options('{"from_back": false}');
    viewer.set_view_options('{"high_contrast": false, "active_layer": null, "zone_display": "filled"}');
    expect(() => viewer.set_selection(JSON.stringify(['NOPE']))).toThrow();
    expect(() => viewer.set_view_options(JSON.stringify({ zone_display: 'sideways' }))).toThrow();
    expect(() => viewer.set_view_options(JSON.stringify({ active_layer: 'No.Such' }))).toThrow();
    const layers = () => viewer.layers() as { name: string; visible: boolean }[];
    const [fx, fy] = viewer.to_screen(u3.x, u3.y);
    viewer.apply_preset('front');
    const front = layers().filter((l) => l.visible).map((l) => l.name);
    expect(front).toContain('top_layer');
    expect(front).not.toContain('bottom_layer');
    viewer.apply_preset('back');
    expect(layers().find((l) => l.name === 'bottom_layer')?.visible).toBe(true);
    expect(layers().find((l) => l.name === 'top_layer')?.visible).toBe(false);
    // The back preset shows the board from the back, as KiCad's does.
    const [bx, by] = viewer.to_screen(u3.x, u3.y);
    expect(bx).toBeCloseTo(800 - fx, 3);
    expect(by).toBeCloseTo(fy, 3);
    viewer.apply_preset('all');
    expect(layers().every((l) => l.visible)).toBe(true);
    const [ax] = viewer.to_screen(u3.x, u3.y);
    expect(ax).toBeCloseTo(fx, 3);
    // Front Assembly View: silk, mask, fab and courtyard, and F.Silkscreen active.
    viewer.apply_preset('front_assembly');
    expect(layers().find((l) => l.name === 'top_layer')?.visible).toBe(false);
    expect(layers().find((l) => l.name === 'F.Silkscreen')?.visible).toBe(true);
    expect((viewer.view_options() as { active_layer: string }).active_layer).toBe('F.Silkscreen');
    viewer.apply_preset('back_assembly');
    expect((viewer.view_options() as { from_back: boolean }).from_back).toBe(true);
    viewer.apply_preset('no_layers');
    expect(layers().some((l) => l.visible && l.name === 'F.Silkscreen')).toBe(false);
    viewer.apply_preset('all');
    expect(() => viewer.apply_preset('sideways')).toThrow();
    // high_contrast takes a mode, and true and false mean dimmed and normal.
    for (const [given, reported] of [
      [true, 'dimmed'],
      [false, 'normal'],
      ['hidden', 'hidden'],
      ['dimmed', 'dimmed'],
    ] as const) {
      viewer.set_view_options(JSON.stringify({ high_contrast: given }));
      expect((viewer.view_options() as { high_contrast: string }).high_contrast).toBe(reported);
    }
    expect(() => viewer.set_view_options('{"high_contrast": "bright"}')).toThrow();
  });
});
