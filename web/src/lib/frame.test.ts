// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from 'node:fs';
import { get } from 'svelte/store';
import { beforeAll, describe, expect, it } from 'vitest';

import { choiceOf, frameFor, frameJson, PAGE_FRAME } from './frame';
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

describe('frames', () => {
  it('names each origin the picker offers, and back', () => {
    expect(frameFor('page', false, null)).toEqual(PAGE_FRAME);
    expect(frameFor('aux', true, null)).toEqual({ origin: 'aux', y_up: true });
    expect(frameFor('grid', false, null)).toEqual({ origin: 'grid', y_up: false });
    expect(frameFor('local', false, { x: 1.5, y: -2 })).toEqual({ origin: [1.5, -2], y_up: false });
    // No local origin yet: the page.
    expect(frameFor('local', true, null)).toEqual({ origin: 'page', y_up: true });
    for (const f of [PAGE_FRAME, { origin: 'aux' as const }, { origin: 'grid' as const }]) {
      expect(choiceOf(f)).toBe(f.origin);
    }
    expect(choiceOf({ origin: [1, 2] })).toBe('local');
    expect(choiceOf({})).toBe('page');
    expect(frameJson(PAGE_FRAME)).toBe('{"origin":"page","y_up":false}');
  });

  it('cursor_in_aux_y_up: the status bar reads the pointer in the frame chosen', () => {
    const viewer = Viewer.headless(800, 600);
    const store = new BoardStore({ viewer: viewer as unknown as ViewerLike, link: new FakeLink(), storage: new MemoryStorage() });
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 0, text, text_variables: {} });
    viewer.fit();
    const u3 = viewer.footprints().find((f: { reference: string }) => f.reference === 'U3');
    const [px, py] = viewer.to_screen(u3.x, u3.y);
    store.pointerAt({ x: px, y: py });
    expect(get(store.cursor)!.x).toBeCloseTo(u3.x, 3);
    expect(get(store.cursor)!.y).toBeCloseTo(u3.y, 3);
    // The board's `aux_axis_origin` is (62.23, 153.67): the cursor follows a change of frame
    // without the pointer moving.
    store.frame.set({ origin: 'aux', y_up: true });
    expect(get(store.cursor)!.x).toBeCloseTo(u3.x - 62.23, 3);
    expect(get(store.cursor)!.y).toBeCloseTo(-(u3.y - 153.67), 3);
    // Off the board, it keeps the last point, as KiCad's status bar does, and still follows
    // the frame.
    store.pointerAt(null);
    store.frame.set({ origin: 'page', y_up: false });
    expect(get(store.cursor)!.x).toBeCloseTo(u3.x, 3);
  });

  it('Properties follow the same frame', () => {
    const viewer = Viewer.headless(800, 600);
    const store = new BoardStore({ viewer: viewer as unknown as ViewerLike, link: new FakeLink(), storage: new MemoryStorage() });
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 0, text, text_variables: {} });
    const u3 = viewer.footprints().find((f: { reference: string }) => f.reference === 'U3');
    store.select([u3.id]);
    const x = () => get(store.detail)!.properties!.find((p) => p.name === 'Position X')!.value;
    expect(Number(x())).toBeCloseTo(u3.x, 4);
    store.setFrameChoice('aux');
    expect(Number(x())).toBeCloseTo(u3.x - 62.23, 4);
  });
});
