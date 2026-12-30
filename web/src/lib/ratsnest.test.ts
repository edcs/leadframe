// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import type { UnconnectedItem } from './api';
import { PointerController } from './drag';
import { handleKey, type KeyLike } from './keys';
import { unconnectedLabel, unconnectedStatus } from './ratsnest';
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
    expect(get(store.selection)).toEqual([]);
    expect(link.commands).toEqual([]);
    // With no pad, the footprint.
    viewer.rawHits = [{ id: 'a', kind: 'footprint', label: 'U1' }];
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    expect(viewer.localRatsnest).toEqual(['p', 'a']);
    expect(get(store.selection)).toEqual([]);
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
    store.select(['t']);
    // Esc ends the tool first, and leaves the selection for the next press.
    expect(handleKey(key('Escape'), store)).toBe(true);
    expect(get(store.localRatsnest.active)).toBe(false);
    expect(viewer.localRatsnest).toEqual([null, null]);
    expect(get(store.selection)).toEqual(['t']);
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

/** A missing connection on a net, from one point to another, in page mm. */
function missing(net: string, from: [number, number], to: [number, number]): UnconnectedItem {
  const end = (id: string, [x, y]: [number, number]) => ({
    id,
    kind: 'pad',
    ref: `${id.toUpperCase()}.1`,
    layers: ['F.Cu'],
    position_mm: { x, y },
  });
  return { net, from: end('u1', from), to: end('u2', to), length_mm: Math.hypot(to[0] - from[0], to[1] - from[1]) };
}

describe('the missing connections', () => {
  it('the count follows a change set', () => {
    viewer.netList = [
      { name: 'GND', classes: ['Default'], pads: 2, tracks: 1, vias: 0, unconnected: 2 },
      { name: 'VCC', classes: ['Default'], pads: 3, tracks: 0, vias: 0, unconnected: 1 },
    ];
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 4, text: '', text_variables: {} });
    expect(get(store.unconnected)).toBe(3);
    const vcc = get(store.nets)[1];
    const listed = viewer.netsCalls;
    viewer.netList[0].unconnected = 0;
    store.handleFrame({ type: 'change_set', board: 'b', revision: 5, origin: { kind: 'browser', client: 'me' }, items: [] });
    expect(get(store.unconnected)).toBe(1);
    expect(get(store.nets).map((n) => n.unconnected)).toEqual([0, 1]);
    // Only the changed net's entry is new: no net was listed again.
    expect(viewer.netsCalls).toBe(listed);
    expect(get(store.nets)[1]).toBe(vcc);
    // A net whose connections moved gets a new entry with the same count.
    viewer.moved = ['VCC'];
    store.handleFrame({ type: 'change_set', board: 'b', revision: 6, origin: { kind: 'browser', client: 'me' }, items: [] });
    expect(get(store.nets)[1]).not.toBe(vcc);
    expect(get(store.nets)[1].unconnected).toBe(1);
    expect(viewer.netsCalls).toBe(listed);
  });

  it('a change set that brings a net reads the list again', () => {
    viewer.netList.push({ name: 'NEW', classes: ['Default'], pads: 1, tracks: 0, vias: 0, unconnected: 1 });
    store.handleFrame({ type: 'change_set', board: 'b', revision: 5, origin: { kind: 'browser', client: 'me' }, items: [] });
    expect(get(store.nets).map((n) => n.name)).toEqual(['GND', 'VCC', 'NEW']);
    expect(get(store.unconnected)).toBe(1);
  });

  it('a change to Board Setup reads the list again, as it can change every net\'s classes', () => {
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 4, text: '', text_variables: {} });
    const listed = viewer.netsCalls;
    viewer.netList = [{ name: 'GND', classes: ['Power', 'Default'], pads: 2, tracks: 1, vias: 0, unconnected: 0 }];
    store.handleFrame({
      type: 'change_set',
      board: 'b',
      revision: 5,
      origin: { kind: 'agent', client: 'claude' },
      items: [],
      setup: { project: { net_settings: {} } },
    });
    expect(viewer.netsCalls).toBe(listed + 1);
    expect(get(store.nets)[0].classes).toEqual(['Power', 'Default']);
  });

  it('is unknown, and shows nothing, until the board is read', () => {
    const s = new BoardStore({ viewer: new FakeViewer(), link, storage });
    expect(get(s.unconnected)).toBe(null);
    expect(unconnectedStatus(get(s.unconnected))).toBe('');
    s.openBoard('b');
    expect(get(s.unconnected)).toBe(null);
    s.handleFrame({ type: 'snapshot', board: 'b', revision: 1, text: '', text_variables: {} });
    expect(get(s.unconnected)).toBe(0);
    expect(unconnectedStatus(get(s.unconnected))).toBe('No missing connections');
    expect(unconnectedStatus(12)).toBe('12 unconnected');
    // Another board's counts are unknown again until it is read.
    s.openBoard('other');
    expect(get(s.unconnected)).toBe(null);
  });

  it('is 0 for a board without nets', () => {
    viewer.netList = [];
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 4, text: '', text_variables: {} });
    expect(get(store.unconnected)).toBe(0);
  });

  it('hiding a net keeps its count', () => {
    viewer.netList[0].unconnected = 2;
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 4, text: '', text_variables: {} });
    store.toggleNetHidden('GND');
    expect([...get(store.hiddenNets)]).toEqual(['GND']);
    expect(viewer.hiddenNets.at(-1)).toEqual(['GND']);
    expect(get(store.unconnected)).toBe(2);
    expect(get(store.redraw)).toBeGreaterThan(0);
    store.toggleNetHidden('GND');
    expect(get(store.hiddenNets).size).toBe(0);
    expect(viewer.hiddenNets.at(-1)).toEqual([]);
  });

  it("a reload without a hidden, open or highlighted net doesn't throw", () => {
    store.toggleNetHidden('GND');
    store.toggleNetHidden('VCC');
    store.openNet.set('GND');
    store.setHighlight({ net: 'GND' });
    // The file on disk lost GND, and the viewer would refuse to highlight it.
    viewer.netList = viewer.netList.filter((n) => n.name !== 'GND');
    viewer.throwOnHighlight = true;
    expect(() =>
      store.handleFrame({ type: 'snapshot', board: 'b', revision: 0, text: '', text_variables: {} }),
    ).not.toThrow();
    store.handleFrame({ type: 'board_reloaded', board: 'b', revision: 0, lossless_save: true, warnings: [] });
    expect([...get(store.hiddenNets)]).toEqual(['VCC']);
    expect(viewer.hiddenNets.at(-1)).toEqual(['VCC']);
    expect(get(store.openNet)).toBe(null);
    expect(get(store.highlight)).toBe(null);
  });

  it('opening another board clears the hidden nets', () => {
    store.toggleNetHidden('GND');
    store.openNet.set('GND');
    store.browseUnconnected();
    store.openBoard('other');
    expect(get(store.hiddenNets).size).toBe(0);
    expect(viewer.hiddenNets.at(-1)).toEqual([]);
    expect(get(store.openNet)).toBe(null);
    expect(get(store.onlyUnconnected)).toBe(false);
    expect(get(store.unconnected)).toBe(null);
  });

  it('browsing the missing connections opens the nets that have some', () => {
    store.browseUnconnected();
    expect(get(store.browserTab)).toBe('nets');
    expect(get(store.onlyUnconnected)).toBe(true);
  });

  it('goToUnconnected fits the view to both ends and highlights the net', () => {
    store.select(['t']);
    store.goToUnconnected(missing('GND', [10, 20], [30, 25]));
    const [x1, y1, x2, y2] = viewer.boxes.at(-1)!;
    expect(x1).toBeLessThanOrEqual(10);
    expect(x2).toBeGreaterThanOrEqual(30);
    expect(y1).toBeLessThanOrEqual(20);
    expect(y2).toBeGreaterThanOrEqual(25);
    expect(get(store.highlight)).toEqual({ net: 'GND' });
    // It selects nothing.
    expect(get(store.selection)).toEqual(['t']);
  });

  it('goToUnconnected with both ends on one spot', () => {
    // The viewer's `show_box` widens it to 5 mm about the spot (checked in the replica's tests).
    store.goToUnconnected(missing('GND', [10, 20], [10, 20]));
    expect(viewer.boxes.at(-1)).toEqual([10, 20, 10, 20]);
    expect(get(store.highlight)).toEqual({ net: 'GND' });
  });

  it('lists a net\'s missing connections, and none for a net the board lacks', () => {
    viewer.unconnectedList = [missing('GND', [0, 0], [6.454, 0]), missing('VCC', [0, 0], [1, 0])];
    expect(store.unconnectedOf('GND').map((u) => u.net)).toEqual(['GND']);
    expect(store.unconnectedOf('NOPE')).toEqual([]);
  });
});

describe('a missing connection reads', () => {
  it('by its pads, with the length in mm', () => {
    expect(unconnectedLabel(missing('GND', [0, 0], [6.454, 0]))).toBe('U1.1 to U2.1, 6.45 mm');
  });

  it('by kind and a short id for an end that is no pad', () => {
    const u = missing('GND', [0, 0], [1, 0]);
    u.to = { id: '3f2a9c1e-0000-4000-8000-000000000001', kind: 'track', ref: null, layers: [], position_mm: { x: 1, y: 0 } };
    expect(unconnectedLabel(u)).toBe('U1.1 to track 3f2a9c1e, 1.00 mm');
  });
});
