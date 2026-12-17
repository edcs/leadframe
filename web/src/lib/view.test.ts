// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import { handleKey, type KeyLike } from './keys';
import { BoardStore } from './stores';
import { FakeLink, FakeViewer } from './testing';
import { DEFAULT_VIEW, loadViewOptions, saveViewOptions, VIEW_KEY, type StorageLike } from './view';

class MemoryStorage implements StorageLike {
  items = new Map<string, string>();
  getItem(key: string) {
    return this.items.get(key) ?? null;
  }
  setItem(key: string, value: string) {
    this.items.set(key, value);
  }
}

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
    store.setViewOptions({ zoneDisplay: 'outline', highContrast: true, fromBack: true, padNames: false });
    expect(JSON.parse(storage.getItem(VIEW_KEY)!)).toMatchObject({
      zoneDisplay: 'outline',
      highContrast: true,
      fromBack: true,
      padNames: false,
    });
    // A later visit starts from them and hands them to the viewer.
    const next = new FakeViewer();
    viewer = next;
    const again = open();
    expect(get(again.viewOptions)).toMatchObject({ zoneDisplay: 'outline', highContrast: true, fromBack: true });
    expect(next.viewOptions.at(-1)).toEqual({
      high_contrast: true,
      zone_display: 'outline',
      from_back: true,
      active_layer: null,
    });
    expect(next.calls).toContain('set_layer_visible Pad net names false');
    expect(next.calls).toContain('set_layer_visible Via net names true');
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

  it('drops a saved active layer the board does not have', () => {
    storage.setItem(VIEW_KEY, JSON.stringify({ activeLayer: 'In9.Cu' }));
    const store = open();
    expect(get(store.viewOptions).activeLayer).toBeNull();
    expect(viewer.viewOptions.at(-1)).toMatchObject({ active_layer: null });
    store.setViewOptions({ activeLayer: 'F.Cu' });
    expect(viewer.viewOptions.at(-1)).toMatchObject({ active_layer: 'F.Cu' });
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

  it('Ctrl+H and H toggle high contrast, except in a text field', () => {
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
    expect(get(store.viewOptions).highContrast).toBe(true);
    expect(handleKey(key('h'), store)).toBe(true);
    expect(get(store.viewOptions).highContrast).toBe(false);
    expect(handleKey(key('h', { target: { tagName: 'INPUT', type: 'text' } }), store)).toBe(false);
    expect(handleKey(key('h', { target: { tagName: 'INPUT', type: 'checkbox' } }), store)).toBe(true);
  });
});
