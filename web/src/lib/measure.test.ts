// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from 'node:fs';
import { get } from 'svelte/store';
import { beforeAll, beforeEach, describe, expect, it } from 'vitest';

import type { FoundItems, Measured } from './api';
import { formatDelta } from './measure';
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

  it('formats the readout as KiCad’s ruler lists it', () => {
    expect(formatDelta({ dx: 1, dy: -2.5, distance: 2.6925824, angle_deg: 68.198 })).toEqual([
      { name: 'dx', value: '1.0000 mm' },
      { name: 'dy', value: '-2.5000 mm' },
      { name: 'Distance', value: '2.6926 mm' },
      { name: 'Angle', value: '68.20°' },
    ]);
  });
});
