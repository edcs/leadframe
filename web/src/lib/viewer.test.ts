// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from 'node:fs';
import { beforeAll, beforeEach, describe, expect, it } from 'vitest';

// The generated bindings: `pnpm -C web build:wasm` writes them.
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
    expect(viewer.pick(px, py)).toBe(fp.id);
    viewer.preview_move(fp.id, fp.x + 20, fp.y);
    expect(viewer.revision()).toBe(0);
    expect(find(viewer, fp.id).x).toBeCloseTo(fp.x, 6);
    const [qx, qy] = viewer.to_screen(fp.x + 20, fp.y);
    expect(viewer.pick(qx, qy)).toBe(fp.id);
    viewer.end_preview();
    expect(viewer.pick(px, py)).toBe(fp.id);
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
    expect(viewer.pick(px, py)).toBe(id);
  });
});

describe('the view', () => {
  it('picks the footprint under a pixel after fit', () => {
    viewer.fit();
    const fps = viewer.footprints() as Footprint[];
    let hits = 0;
    for (const fp of fps) {
      const [px, py] = viewer.to_screen(fp.x, fp.y);
      if (viewer.pick(px, py) === fp.id) hits++;
    }
    expect(hits).toBeGreaterThan(fps.length / 2);
    expect(viewer.pick(0, 0)).toBeUndefined();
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
