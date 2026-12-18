// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import { PointerController } from './drag';
import { handleKey, type KeyLike } from './keys';
import { BoardStore } from './stores';
import { FakeLink, FakeViewer, MemoryStorage } from './testing';
import { DEFAULT_VIEW, loadViewOptions, VIEW_KEY } from './view';

let viewer: FakeViewer;
let link: FakeLink;
let storage: MemoryStorage;
let store: BoardStore;
let pointer: PointerController;

beforeEach(() => {
  viewer = new FakeViewer();
  link = new FakeLink();
  storage = new MemoryStorage();
  store = new BoardStore({ viewer, link, storage });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 3, text: '', text_variables: {} });
  pointer = new PointerController(viewer, store);
});

const settle = () => new Promise((r) => setTimeout(r, 0));

const key = (k: string): KeyLike => ({
  key: k,
  ctrlKey: false,
  metaKey: false,
  shiftKey: false,
  target: { tagName: 'DIV' },
  preventDefault() {},
});

/** A press and release at a pixel, moved far enough between them to drag. */
function dragFrom(x: number, y: number) {
  pointer.down({ x, y, button: 0, space: false });
  pointer.move({ x: x + 50, y: y + 30 });
  pointer.up({ x: x + 50, y: y + 30 });
}

describe('the ratsnest options', () => {
  it('saved options without a ratsnest mode load as all', () => {
    storage.setItem(VIEW_KEY, JSON.stringify({ zoneDisplay: 'outline' }));
    expect(loadViewOptions(storage)).toMatchObject({ ratsnest: 'all', ratsnestCurved: false });
    expect(DEFAULT_VIEW).toMatchObject({ ratsnest: 'all', ratsnestCurved: false });
    storage.setItem(VIEW_KEY, JSON.stringify({ ratsnest: 'sideways', ratsnestCurved: 'yes' }));
    expect(loadViewOptions(storage)).toMatchObject({ ratsnest: 'all', ratsnestCurved: false });
    storage.setItem(VIEW_KEY, JSON.stringify({ ratsnest: 'none', ratsnestCurved: true }));
    expect(loadViewOptions(storage)).toMatchObject({ ratsnest: 'none', ratsnestCurved: true });
    storage.setItem(VIEW_KEY, JSON.stringify({ ratsnest: 'visible' }));
    expect(loadViewOptions(storage).ratsnest).toBe('visible');
  });

  it('a snapshot gives the viewer the saved mode and shape', () => {
    storage.setItem(VIEW_KEY, JSON.stringify({ ratsnest: 'visible', ratsnestCurved: true }));
    const next = new FakeViewer();
    const s = new BoardStore({ viewer: next, link, storage });
    s.handleFrame({ type: 'snapshot', board: 'b', revision: 1, text: '', text_variables: {} });
    expect(next.viewOptions.at(-1)).toMatchObject({ ratsnest: 'visible', ratsnest_curved: true });
  });

  it('changing the mode sends only that option', () => {
    viewer.viewOptions = [];
    viewer.calls = [];
    store.setViewOptions({ ratsnest: 'visible' });
    expect(viewer.viewOptions).toEqual([{ ratsnest: 'visible' }]);
    store.setViewOptions({ ratsnestCurved: true });
    expect(viewer.viewOptions).toEqual([{ ratsnest: 'visible' }, { ratsnest_curved: true }]);
    // The layers are left as they are, and the picture is drawn again.
    expect(viewer.calls.filter((c) => c.startsWith('set_layer_visible'))).toEqual([]);
    expect(get(store.redraw)).toBeGreaterThan(0);
    expect(JSON.parse(storage.getItem(VIEW_KEY)!)).toMatchObject({ ratsnest: 'visible', ratsnestCurved: true });
    // Other options still go whole.
    store.setViewOptions({ zoneDisplay: 'outline' });
    expect(viewer.viewOptions.at(-1)).toMatchObject({ zone_display: 'outline', ratsnest: 'visible' });
  });
});

describe('the local ratsnest tool', () => {
  it('the local tool takes the click, and selects and drags nothing', async () => {
    store.localRatsnest.toggle();
    expect(get(store.localRatsnest.active)).toBe(true);
    // A pad under the click goes before its footprint, as KiCad's pad filter is tried first.
    viewer.rawHits = [
      { id: 'a', kind: 'footprint', label: 'U1' },
      { id: 'p', kind: 'pad', label: 'U1.1' },
    ];
    // A drag is no click, as for KiCad's picker: it switches nothing, and moves nothing.
    dragFrom(100, 200);
    await settle();
    expect(viewer.localRatsnest).toEqual([]);
    expect(viewer.previews).toEqual([]);
    expect(link.commands).toEqual([]);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 101, y: 200 });
    await settle();
    expect(viewer.localRatsnest).toEqual(['p']);
    expect(get(store.selection)).toBe(null);
    expect(link.commands).toEqual([]);
    // With no pad, the footprint.
    viewer.rawHits = [{ id: 'a', kind: 'footprint', label: 'U1' }];
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    expect(viewer.localRatsnest).toEqual(['p', 'a']);
    expect(get(store.selection)).toBe(null);
    // A track is neither: the click is on empty board for the tool.
    viewer.rawHits = [{ id: 't', kind: 'track', label: 'VCC' }];
    store.localRatsnest.click(5, 5);
    expect(viewer.localRatsnest).toEqual(['p', 'a', null]);
  });

  it('a click on empty board puts every pad back', () => {
    store.localRatsnest.toggle();
    viewer.rawHits = [];
    store.localRatsnest.click(10, 10);
    expect(viewer.localRatsnest).toEqual([null]);
    expect(get(store.localRatsnest.active)).toBe(true);
  });

  it('leaving the tool puts every pad back, with its button or Esc', () => {
    store.localRatsnest.toggle();
    store.localRatsnest.toggle();
    expect(get(store.localRatsnest.active)).toBe(false);
    expect(viewer.localRatsnest).toEqual([null]);
    store.localRatsnest.toggle();
    store.select('t');
    // Esc ends the tool first, and leaves the selection for the next press.
    expect(handleKey(key('Escape'), store)).toBe(true);
    expect(get(store.localRatsnest.active)).toBe(false);
    expect(viewer.localRatsnest).toEqual([null, null]);
    expect(get(store.selection)).toBe('t');
    // Off, the tool leaves Esc alone.
    expect(store.localRatsnest.escape()).toBe(false);
  });

  it('a click with the tool off is the usual one', () => {
    store.localRatsnest.click(10, 10);
    expect(viewer.localRatsnest).toEqual([]);
  });

  it('starting the measure tool ends this one, and the reverse', () => {
    store.localRatsnest.toggle();
    viewer.rawHits = [{ id: 'p', kind: 'pad', label: 'U1.1' }];
    store.localRatsnest.click(10, 10);
    store.measure.toggle();
    expect(get(store.measure.active)).toBe(true);
    expect(get(store.localRatsnest.active)).toBe(false);
    // As KiCad's tool ends when another starts: the pads keep their switch.
    expect(viewer.localRatsnest).toEqual(['p']);

    store.measure.click(100, 100);
    expect(get(store.measure.ruler)).not.toBe(null);
    store.localRatsnest.toggle();
    expect(get(store.localRatsnest.active)).toBe(true);
    expect(get(store.measure.active)).toBe(false);
    expect(get(store.measure.ruler)).toBe(null);
  });

  it('opening another board leaves the tool', () => {
    store.localRatsnest.toggle();
    store.openBoard('other');
    expect(get(store.localRatsnest.active)).toBe(false);
  });
});
