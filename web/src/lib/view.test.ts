// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import { handleKey, type KeyLike } from './keys';
import { BoardStore } from './stores';
import { FakeLink, FakeViewer, MemoryStorage } from './testing';
import {
  DEFAULT_VIEW,
  loadViewOptions,
  netNameMode,
  netNameSwitches,
  saveViewOptions,
  VIEW_KEY,
} from './view';

let viewer: FakeViewer;
let storage: MemoryStorage;

function open(): BoardStore {
  const store = new BoardStore({ viewer, link: new FakeLink(), storage });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 1, text: '', text_variables: {} });
  return store;
}

beforeEach(() => {
  viewer = new FakeViewer();
  storage = new MemoryStorage();
});

describe('view options', () => {
  it('view_options_persist', () => {
    const store = open();
    store.setViewOptions({ zoneDisplay: 'outline', highContrast: 'dimmed', fromBack: true, padNames: false });
    expect(JSON.parse(storage.getItem(VIEW_KEY)!)).toMatchObject({
      zoneDisplay: 'outline',
      highContrast: 'dimmed',
      fromBack: true,
      padNames: false,
    });
    // A later visit starts from them and hands them to the viewer.
    const next = new FakeViewer();
    viewer = next;
    const again = open();
    expect(get(again.viewOptions)).toMatchObject({ zoneDisplay: 'outline', highContrast: 'dimmed', fromBack: true });
    expect(next.viewOptions.at(-1)).toEqual({
      high_contrast: 'dimmed',
      zone_display: 'outline',
      from_back: true,
      active_layer: null,
      ratsnest: 'all',
      ratsnest_curved: false,
    });
    expect(next.calls).toContain('set_layer_visible Pad net names false');
    expect(next.calls).toContain('set_layer_visible Via net names true');
  });

  it('reads a high contrast saved as on or off before the hidden mode', () => {
    storage.setItem(VIEW_KEY, JSON.stringify({ highContrast: true }));
    expect(loadViewOptions(storage).highContrast).toBe('dimmed');
    storage.setItem(VIEW_KEY, JSON.stringify({ highContrast: false }));
    expect(loadViewOptions(storage).highContrast).toBe('normal');
    storage.setItem(VIEW_KEY, JSON.stringify({ highContrast: 'hidden' }));
    expect(loadViewOptions(storage).highContrast).toBe('hidden');
  });

  it('falls back to the defaults for corrupt, old or odd saved values', () => {
    for (const raw of ['not json', 'null', '[]', '42', '{"zoneDisplay":"bogus","highContrast":"yes"}']) {
      storage.setItem(VIEW_KEY, raw);
      expect(loadViewOptions(storage)).toEqual(DEFAULT_VIEW);
    }
    storage.setItem(VIEW_KEY, '{"fromBack":true,"future":1}');
    expect(loadViewOptions(storage)).toEqual({ ...DEFAULT_VIEW, fromBack: true });
    expect(loadViewOptions(null)).toEqual(DEFAULT_VIEW);
    expect(() => saveViewOptions(DEFAULT_VIEW, null)).not.toThrow();
  });

  it('keeps a saved active layer the board lacks, and leaves it out for the viewer', () => {
    storage.setItem(VIEW_KEY, JSON.stringify({ activeLayer: 'In9.Cu' }));
    const store = open();
    expect(get(store.viewOptions).activeLayer).toBe('In9.Cu');
    expect(JSON.parse(storage.getItem(VIEW_KEY)!).activeLayer).toBe('In9.Cu');
    expect(viewer.viewOptions.at(-1)).toMatchObject({ active_layer: null });
    store.setViewOptions({ activeLayer: 'F.Cu' });
    expect(viewer.viewOptions.at(-1)).toMatchObject({ active_layer: 'F.Cu' });
  });

  it('a preset that leaves the viewer with no active layer keeps the saved one', () => {
    storage.setItem(VIEW_KEY, JSON.stringify({ activeLayer: 'In9.Cu' }));
    const store = open();
    store.applyPreset('all');
    expect(get(store.viewOptions).activeLayer).toBe('In9.Cu');
    expect(JSON.parse(storage.getItem(VIEW_KEY)!).activeLayer).toBe('In9.Cu');
    expect(viewer.viewOptions.at(-1)).toMatchObject({ active_layer: null });
  });

  it('a preset goes to the viewer, and only the back preset shows the back', () => {
    const store = open();
    store.applyPreset('back');
    expect(viewer.presets).toEqual(['back']);
    expect(get(store.viewOptions).fromBack).toBe(true);
    expect(viewer.viewOptions.at(-1)).toMatchObject({ from_back: true });
    store.applyPreset('front');
    expect(get(store.viewOptions).fromBack).toBe(false);
  });

  it('a preset moves the active layer as the viewer does, and high contrast follows it', () => {
    viewer.layerNames = ['F.Cu', 'B.Cu'];
    viewer.presetActive = { back: 'B.Cu' };
    const store = open();
    store.setViewOptions({ highContrast: 'hidden' });
    store.applyPreset('back');
    expect(get(store.viewOptions)).toMatchObject({ activeLayer: 'B.Cu', highContrast: 'hidden' });
    expect(viewer.viewOptions.at(-1)).toMatchObject({ high_contrast: 'hidden', active_layer: 'B.Cu' });
    expect(JSON.parse(storage.getItem(VIEW_KEY)!).activeLayer).toBe('B.Cu');
  });

  it('pad numbers and net names are separate, and the net-name choice is KiCad’s four', () => {
    const store = open();
    store.setViewOptions({ padNumbers: false });
    expect(viewer.calls).toContain('set_layer_visible Pad numbers false');
    expect(viewer.calls.at(-3)).toBe('set_layer_visible Pad net names true');
    const o = get(store.viewOptions);
    expect(netNameMode(o)).toBe('both');
    expect(netNameMode({ ...o, padNames: false })).toBe('tracks');
    expect(netNameMode({ ...o, viaNames: false, trackNames: false })).toBe('pads');
    expect(netNameMode({ ...o, padNames: false, viaNames: false, trackNames: false })).toBe('off');
  });

  it('every net-name choice but Off keeps the vias’ names, as KiCad does', () => {
    expect(netNameSwitches('off')).toEqual({ padNames: false, viaNames: false, trackNames: false });
    expect(netNameSwitches('pads')).toEqual({ padNames: true, viaNames: true, trackNames: false });
    expect(netNameSwitches('tracks')).toEqual({ padNames: false, viaNames: true, trackNames: true });
    expect(netNameSwitches('both')).toEqual({ padNames: true, viaNames: true, trackNames: true });
    for (const id of ['off', 'pads', 'tracks', 'both'] as const) {
      expect(netNameMode({ ...DEFAULT_VIEW, ...netNameSwitches(id) })).toBe(id);
    }
  });

  it('H and Ctrl+H cycle high contrast through normal, dimmed and hidden; Cmd+H, text fields and other modifiers do not', () => {
    const store = open();
    const key = (k: string, extra: Partial<KeyLike> = {}): KeyLike => ({
      key: k,
      ctrlKey: false,
      metaKey: false,
      shiftKey: false,
      target: { tagName: 'DIV' },
      preventDefault() {},
      ...extra,
    });
    expect(handleKey(key('h', { ctrlKey: true }), store)).toBe(true);
    expect(get(store.viewOptions).highContrast).toBe('dimmed');
    expect(handleKey(key('h'), store)).toBe(true);
    expect(get(store.viewOptions).highContrast).toBe('hidden');
    expect(handleKey(key('h'), store)).toBe(true);
    expect(get(store.viewOptions).highContrast).toBe('normal');
    expect(handleKey(key('h', { metaKey: true }), store)).toBe(false);
    expect(handleKey(key('h', { shiftKey: true }), store)).toBe(false);
    expect(get(store.viewOptions).highContrast).toBe('normal');
    expect(handleKey(key('h', { target: { tagName: 'INPUT', type: 'text' } }), store)).toBe(false);
    expect(handleKey(key('h', { target: { tagName: 'INPUT', type: 'checkbox' } }), store)).toBe(true);
  });
});
