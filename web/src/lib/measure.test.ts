// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from 'node:fs';
import { get } from 'svelte/store';
import { beforeAll, beforeEach, describe, expect, it } from 'vitest';

import type { FoundItems, Measured } from './api';
import { formatDelta, snapped45 } from './measure';
import { BoardStore, type ViewerLike } from './stores';
import { FakeLink, MemoryStorage } from './testing';
import init, { Viewer } from './wasm/lf_wasm.js';

const DIR = new URL('./wasm/', import.meta.url);
const BOARD = new URL(
  '../../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb',
  import.meta.url,
);

let text: string;

beforeAll(async () => {
  await init({ module_or_path: readFileSync(new URL('lf_wasm_bg.wasm', DIR)) });
  text = readFileSync(BOARD, 'utf8');
});

describe('the measure tool', () => {
  let viewer: Viewer;
  let store: BoardStore;
  let pads: { id: string; x: number; y: number }[];

  beforeEach(() => {
    viewer = Viewer.headless(800, 600);
    store = new BoardStore({ viewer: viewer as unknown as ViewerLike, link: new FakeLink(), storage: new MemoryStorage() });
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 0, text, text_variables: {} });
    viewer.fit();
    const found = viewer.find(JSON.stringify({ kinds: ['pad'], footprint: 'U3' }), '') as FoundItems;
    const all = found.items.map((p) => ({ id: p.id, x: p.position_mm!.x, y: p.position_mm!.y }));
    // Two pads a few pins apart, zoomed so a pad's edge anchors are well away from its centre.
    pads = [all[0], all[Math.min(3, all.length - 1)]];
    const [cx, cy] = viewer.to_screen((pads[0].x + pads[1].x) / 2, (pads[0].y + pads[1].y) / 2);
    viewer.zoom_at(cx, cy, 3);
  });

  /** The pixel pixel just off a point, so the click has to snap to land on it. */
  const near = (x: number, y: number) => {
    const [px, py] = viewer.to_screen(x, y);
    return [px + 1, py - 1] as const;
  };

  it('measure_two_clicks: snaps both ends and reads the ruler from the core', () => {
    const [a, b] = [pads[0], pads.at(-1)!];
    store.measure.start();
    store.measure.click(...near(a.x, a.y));
    // The end follows the pointer until the second click.
    store.measure.move(...near(b.x, b.y));
    expect(get(store.measure.ruler)!.fixed).toBe(false);
    store.measure.click(...near(b.x, b.y));
    const ruler = get(store.measure.ruler)!;
    expect(ruler.fixed).toBe(true);
    expect(ruler.from.x).toBeCloseTo(a.x, 6);
    expect(ruler.to.y).toBeCloseTo(b.y, 6);
    const api = (viewer.measure(JSON.stringify(a.id), JSON.stringify(b.id), '') as Measured).anchors;
    expect(ruler.delta!.dx).toBeCloseTo(api.dx, 6);
    expect(ruler.delta!.dy).toBeCloseTo(api.dy, 6);
    expect(ruler.delta!.distance).toBeCloseTo(api.distance, 6);
    expect(ruler.delta!.angle_deg).toBeCloseTo(api.angle_deg, 6);
    // Moving the pointer now leaves it; a third click starts another.
    store.measure.move(10, 10);
    expect(get(store.measure.ruler)).toEqual(ruler);
    store.measure.click(...near(b.x, b.y));
    expect(get(store.measure.ruler)!.fixed).toBe(false);
  });

  it('reads the ruler in the frame chosen: Y up flips dy, not the angle', () => {
    const [a, b] = [pads[0], pads.at(-1)!];
    store.measure.start();
    store.measure.click(...near(a.x, a.y));
    store.measure.click(...near(b.x, b.y));
    const page = get(store.measure.ruler)!.delta!;
    store.frame.set({ origin: 'aux', y_up: true });
    const up = get(store.measure.ruler)!.delta!;
    expect(up.dx).toBeCloseTo(page.dx, 6);
    expect(up.dy).toBeCloseTo(-page.dy, 6);
    expect(up.distance).toBeCloseTo(page.distance, 6);
    expect(up.angle_deg).toBeCloseTo(page.angle_deg, 6);
  });

  it('clicks select nothing while it is on, and leaving drops the ruler', () => {
    store.measure.start();
    store.measure.click(...near(pads[0].x, pads[0].y));
    store.measure.leave();
    expect(get(store.measure.active)).toBe(false);
    expect(get(store.measure.ruler)).toBeNull();
    // Off, clicks are not its.
    store.measure.click(...near(pads[0].x, pads[0].y));
    expect(get(store.measure.ruler)).toBeNull();
  });

  it('shift_constrains_to_45_degrees: the end goes onto the nearest 0, 45 or 90 degree line', () => {
    const [a, b] = [pads[0], pads.at(-1)!];
    store.measure.start();
    store.measure.click(...near(a.x, a.y));
    store.setShift(true);
    const at = (x: number, y: number) => [...viewer.to_screen(x, y)] as [number, number];
    store.measure.move(...at(a.x + 7, a.y + 5));
    const r = get(store.measure.ruler)!;
    // KiCad's GetVectorSnapped45 keeps neither the length nor the pointer's smaller offset.
    expect(Math.abs(r.to.x - r.from.x)).toBeCloseTo(Math.abs(r.to.y - r.from.y), 6);
    expect(Math.abs(r.delta!.angle_deg) % 45).toBeCloseTo(0, 6);
    // A shallow offset goes flat, a steep one straight.
    store.measure.move(...at(a.x + 9, a.y + 1));
    expect(get(store.measure.ruler)!.to.y).toBeCloseTo(get(store.measure.ruler)!.from.y, 6);
    store.measure.move(...at(a.x + 1, a.y - 9));
    expect(get(store.measure.ruler)!.to.x).toBeCloseTo(get(store.measure.ruler)!.from.x, 6);
    // The second click keeps it; releasing Shift mid-ruler lets the end follow the pointer.
    store.measure.click(...at(a.x + 7, a.y + 5));
    expect(Math.abs(get(store.measure.ruler)!.delta!.angle_deg) % 45).toBeCloseTo(0, 6);
    store.measure.click(...near(b.x, b.y));
    store.measure.move(...at(a.x + 7, a.y + 5));
    store.setShift(false);
    const free = get(store.measure.ruler)!;
    expect(Math.abs(free.to.x - free.from.x)).not.toBeCloseTo(Math.abs(free.to.y - free.from.y), 3);
    expect(snapped45({ x: -4, y: 3 })).toEqual({ x: -4, y: 4 });
    expect(snapped45({ x: 4, y: -9 })).toEqual({ x: 0, y: -9 });
  });

  it('shift_turns_off_anchor_snap: the ends are the points under the pointer', () => {
    const a = pads[0];
    const [px, py] = near(a.x, a.y);
    store.measure.start();
    store.setShift(true);
    store.measure.click(px, py);
    const raw = viewer.cursor(px, py, '') as { x: number; y: number };
    const r = get(store.measure.ruler)!;
    expect(r.from.x).toBeCloseTo(raw.x, 6);
    expect(Math.hypot(r.from.x - a.x, r.from.y - a.y)).toBeGreaterThan(1e-4);
    // The end too: with Shift held it is the raw point, without it the anchor.
    const [qx, qy] = near(pads.at(-1)!.x, pads.at(-1)!.y);
    const rawEnd = viewer.cursor(qx, qy, '') as { x: number; y: number };
    store.setShift(false);
    store.measure.leave();
    store.measure.start();
    store.setShift(true);
    store.measure.click(px, py);
    store.measure.move(qx, qy);
    expect(get(store.measure.ruler)!.to.x - get(store.measure.ruler)!.from.x).not.toBeCloseTo(
      pads.at(-1)!.x - a.x,
      4,
    );
    store.setShift(false);
    store.measure.leave();
    store.measure.start();
    store.measure.click(px, py);
    expect(get(store.measure.ruler)!.from.x).toBeCloseTo(a.x, 6);
    store.measure.move(qx, qy);
    expect(get(store.measure.ruler)!.to.x).toBeCloseTo(pads.at(-1)!.x, 6);
    expect(Math.abs(rawEnd.x - pads.at(-1)!.x)).toBeGreaterThan(1e-4);
  });

  it('space_sets_origin_at_press_at_snapped_point: pressed, not released, and snapped', () => {
    const [a, b] = [pads[0], pads.at(-1)!];
    store.pointerAt({ x: near(a.x, a.y)[0], y: near(a.x, a.y)[1] });
    store.spacePressed();
    const o = get(store.localOrigin)!;
    expect(o.x).toBeCloseTo(a.x, 5);
    expect(o.y).toBeCloseTo(a.y, 5);
    // The pointer moving on before the release changes nothing.
    store.pointerAt({ x: near(b.x, b.y)[0], y: near(b.x, b.y)[1] });
    store.spaceReleased();
    expect(get(store.localOrigin)!.x).toBeCloseTo(a.x, 5);
    // KiCad binds only plain Space to the reset, so Shift matters only while the measure
    // tool is on: then the origin takes the point under the pointer unsnapped.
    store.setShift(true);
    store.spacePressed();
    expect(get(store.localOrigin)!.x).toBeCloseTo(b.x, 5);
    store.spaceReleased();
    store.measure.start();
    store.spacePressed();
    const raw = viewer.cursor(...near(b.x, b.y), '') as { x: number; y: number };
    expect(get(store.localOrigin)!.x).toBeCloseTo(raw.x, 5);
    store.spaceReleased();
    store.measure.leave();
    // A press that turns into a pan puts the earlier origin back.
    store.setShift(false);
    store.spacePressed();
    store.spacePanned();
    expect(get(store.localOrigin)!.x).toBeCloseTo(raw.x, 5);
  });

  it('status_bar_shows_both_coordinates: the pointer in the frame and from the local origin', () => {
    const [a, b] = [pads[0], pads.at(-1)!];
    store.pointerAt({ x: near(a.x, a.y)[0], y: near(a.x, a.y)[1] });
    expect(get(store.localCursor)).toBeNull();
    store.spacePressed();
    store.spaceReleased();
    store.pointerAt({ x: near(b.x, b.y)[0], y: near(b.x, b.y)[1] });
    const abs = get(store.cursor)!;
    const rel = get(store.localCursor)!;
    expect(rel.dx).toBeCloseTo(abs.x - a.x, 4);
    expect(rel.dy).toBeCloseTo(abs.y - a.y, 4);
    expect(rel.dist).toBeCloseTo(Math.hypot(rel.dx, rel.dy), 6);
    // The offset is the pointer's own distance from the anchor Space snapped to.
    expect(Math.abs(rel.dx)).toBeGreaterThan(0.1);
    expect(rel.dx).toBeCloseTo(abs.x - get(store.localOrigin)!.x, 4);
    // Y up flips the offset's Y, as the absolute one.
    store.setYUp(true);
    expect(get(store.localCursor)!.dy).toBeCloseTo(-rel.dy, 6);
  });

  it('formats the readout as KiCad’s ruler lists it', () => {
    expect(formatDelta({ dx: 1, dy: -2.5, distance: 2.6925824, angle_deg: 68.198 })).toEqual([
      { name: 'dx', value: '1.0000 mm' },
      { name: 'dy', value: '-2.5000 mm' },
      { name: 'Distance', value: '2.6926 mm' },
      { name: 'Angle', value: '68.20°' },
    ]);
  });
});
