// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import { handleKey, handleKeyUp, type KeyLike } from './keys';
import { BoardStore } from './stores';
import { FakeLink, FakeViewer, MemoryStorage } from './testing';

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  viewer = new FakeViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
});

function key(k: string, extra: Partial<KeyLike> = {}): KeyLike {
  return {
    key: k,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    target: { tagName: 'DIV' },
    preventDefault() {},
    ...extra,
  };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

describe('keys', () => {
  it('Ctrl+Z undoes and Shift+Ctrl+Z redoes', async () => {
    handleKey(key('z', { ctrlKey: true }), store);
    handleKey(key('Z', { metaKey: true, shiftKey: true }), store);
    await settle();
    expect(link.commands.map((c) => c.command)).toEqual(['undo', 'redo']);
  });

  it('R rotates the selection by +90 as an absolute angle', async () => {
    viewer.footprintList[0].angle = 180;
    store.select('a');
    handleKey(key('r'), store);
    await settle();
    expect(link.commands).toEqual([
      { board: 'b', expected_revision: 2, command: 'rotate_footprint', id: 'a', angle: -90 },
    ]);
  });

  it('R with nothing selected does nothing', async () => {
    handleKey(key('r'), store);
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('F fits the view', () => {
    handleKey(key('f'), store);
    expect(viewer.calls).toContain('fit');
  });

  it('ignores keys while focus is in an input', async () => {
    store.select('a');
    for (const tagName of ['INPUT', 'TEXTAREA', 'SELECT']) {
      handleKey(key('z', { ctrlKey: true, target: { tagName } }), store);
      handleKey(key('r', { target: { tagName } }), store);
      handleKey(key('f', { target: { tagName } }), store);
    }
    handleKey(key('r', { target: { tagName: 'DIV', isContentEditable: true } }), store);
    await settle();
    expect(link.commands).toEqual([]);
    expect(viewer.calls).not.toContain('fit');
  });

  it('u expands the selection', () => {
    viewer.expandWith = (ids) => (ids.includes('p') ? ids : [...ids, 'p']);
    store.select('t');
    expect(handleKey(key('u'), store)).toBe(true);
    expect(viewer.expansions).toEqual([['t']]);
    expect(get(store.selection)).toBe('t');
    expect(get(store.connection)).toEqual(['p']);
    // Drawn as one selection.
    expect(viewer.selected).toEqual(['t', 'p']);
    // The next press starts from all of it; with nothing to add, it stays.
    handleKey(key('U'), store);
    expect(viewer.expansions[1]).toEqual(['t', 'p']);
    expect(get(store.connection)).toEqual(['p']);
    // Any other change of the selection empties it.
    store.select('a');
    expect(get(store.connection)).toEqual([]);
    expect(viewer.selected).toEqual(['a']);
  });

  it('u with nothing connected selected starts from the copper under the pointer', () => {
    store.pointerAt({ x: 30, y: 40 });
    viewer.underPointer = ['t', 'p'];
    handleKey(key('u'), store);
    expect(viewer.pointerConnections).toEqual([[30, 40]]);
    expect(get(store.selection)).toBe('t');
    expect(get(store.connection)).toEqual(['p']);
    // A selection with nothing connected in it gives way to the pointer's, or to nothing.
    store.select('g');
    viewer.expandWith = () => [];
    viewer.underPointer = [];
    handleKey(key('u'), store);
    expect(get(store.selection)).toBeNull();
  });

  it('u works with the measure tool on, as KiCad passes it on, but not over the pick list', () => {
    viewer.expandWith = (ids) => [...ids, 'p'];
    store.select('t');
    store.measure.toggle();
    handleKey(key('u'), store);
    expect(get(store.connection)).toEqual(['p']);
    store.measure.leave();
    store.select('t');
    store.offerChoices({ items: [{ id: 'a', kind: 'footprint', label: 'U1' }], more: [] }, { x: 0, y: 0 });
    handleKey(key('u'), store);
    expect(get(store.connection)).toEqual([]);
  });

  it('u on a selection it can only give back, as a graphic shape off copper, leaves it', () => {
    store.select('t');
    store.pointerAt({ x: 30, y: 40 });
    viewer.underPointer = ['p'];
    handleKey(key('u'), store);
    expect(get(store.selection)).toBe('t');
    expect(get(store.connection)).toEqual([]);
    expect(viewer.pointerConnections).toEqual([]);
  });

  it('u in a text field types a u', () => {
    store.select('t');
    for (const tagName of ['INPUT', 'TEXTAREA']) {
      expect(handleKey(key('u', { target: { tagName } }), store)).toBe(false);
    }
    expect(handleKey(key('u', { target: { tagName: 'DIV', isContentEditable: true } }), store)).toBe(false);
    expect(viewer.expansions).toEqual([]);
  });

  it('Ctrl+S saves without force', async () => {
    handleKey(key('s', { ctrlKey: true }), store);
    await settle();
    expect(link.commands).toEqual([{ board: 'b', command: 'save', force: false }]);
  });

  it('Ctrl+S saves from a text field too, and keeps the browser’s save dialog away', async () => {
    let prevented = false;
    const handled = handleKey(
      key('s', { metaKey: true, target: { tagName: 'INPUT' }, preventDefault: () => (prevented = true) }),
      store,
    );
    await settle();
    expect(handled).toBe(true);
    expect(prevented).toBe(true);
    expect(link.commands.map((c) => c.command)).toEqual(['save']);
  });
});

describe('keys on a selected pad', () => {
  it('R rotates the pad’s footprint', async () => {
    store.select('p');
    handleKey(key('r'), store);
    await settle();
    expect(link.commands.map((c) => [c.command, c.id])).toEqual([['rotate_footprint', 'a']]);
  });
});

describe('net highlight keys', () => {
  it('backtick_highlights_selected_net', () => {
    store.select('p');
    expect(handleKey(key('`'), store)).toBe(true);
    expect(get(store.highlight)).toEqual({ net: 'GND' });
    expect(viewer.highlights.at(-1)).toBe('{"net":"GND"}');
    // Pressed again on the same net, it turns the highlight off, as KiCad's does.
    handleKey(key('`'), store);
    expect(get(store.highlight)).toBeNull();
    expect(viewer.highlights.at(-1)).toBe('null');
  });

  it('backtick prefers the net under the pointer, and falls back to the selection', () => {
    store.select('p');
    store.hoverAt = { x: 5, y: 6 };
    viewer.rawHits = [
      { id: 'a', kind: 'footprint', label: 'U1' },
      { id: 't', kind: 'track', label: 'VCC' },
    ];
    handleKey(key('`'), store);
    expect(get(store.highlight)).toEqual({ net: 'VCC' });
    store.hoverAt = null;
    handleKey(key('`'), store);
    expect(get(store.highlight)).toEqual({ net: 'GND' });
  });

  it('backtick on nothing with a net clears the highlight', () => {
    store.setHighlight({ net: 'GND' });
    store.select('a');
    handleKey(key('`'), store);
    expect(get(store.highlight)).toBeNull();
  });

  it('esc_clears_highlight', () => {
    store.setHighlight({ net: 'GND' });
    expect(handleKey(key('Escape'), store)).toBe(true);
    expect(get(store.highlight)).toBeNull();
    expect(viewer.highlights.at(-1)).toBe('null');
  });

  it('Esc clears the selection first and the highlight on the next press', () => {
    store.select('p');
    store.setHighlight({ net: 'GND' });
    handleKey(key('Escape'), store);
    expect(get(store.selection)).toBeNull();
    expect(get(store.highlight)).toEqual({ net: 'GND' });
    handleKey(key('Escape'), store);
    expect(get(store.highlight)).toBeNull();
  });

  it('Esc closes an open pick list and leaves the highlight and selection', () => {
    store.select('a');
    store.setHighlight({ net: 'GND' });
    store.offerChoices(
      { items: [{ id: 'p', kind: 'pad', label: 'U1.1' }, { id: 't', kind: 'track', label: 'x' }], more: [] },
      { x: 1, y: 1 },
    );
    handleKey(key('Escape'), store);
    expect(get(store.pickChoices)).toBeNull();
    expect(get(store.selection)).toBe('a');
    expect(get(store.highlight)).toEqual({ net: 'GND' });
  });

  it('a highlight the viewer refuses is taken off, and a new board clears the drawn one', () => {
    store.setHighlight({ net: 'GND' });
    viewer.throwOnHighlight = true;
    store.setHighlight({ net: 'VCC' });
    expect(get(store.highlight)).toBeNull();
    viewer.throwOnHighlight = false;
    store.setHighlight({ net: 'GND' });
    store.openBoard('other');
    expect(viewer.highlights.at(-1)).toBe('null');
  });
});

describe('the local origin and the measure tool', () => {
  it('space_sets_local_origin: Space puts the local origin under the pointer, as KiCad', () => {
    expect(get(store.localOrigin)).toBeNull();
    expect(get(store.frameChoices)).toEqual(['page', 'aux', 'grid']);
    store.pointerAt({ x: 123, y: 456 });
    let prevented = false;
    expect(handleKey(key(' ', { preventDefault: () => (prevented = true) }), store)).toBe(true);
    expect(prevented).toBe(true);
    handleKeyUp(key(' '), store);
    // FakeViewer: 10 px per mm.
    expect(get(store.localOrigin)).toEqual({ x: 12.3, y: 45.6 });
    // The picker offers it once it is set.
    expect(get(store.frameChoices)).toEqual(['page', 'aux', 'grid', 'local']);
    store.setFrameChoice('local');
    expect(get(store.frame)).toEqual({ origin: [12.3, 45.6], y_up: false });
    expect(get(store.cursor)).toEqual({ x: 0, y: 0 });
    // Pressed again elsewhere, it moves, and the local frame with it.
    store.pointerAt({ x: 200, y: 100 });
    handleKey(key(' '), store);
    handleKeyUp(key(' '), store);
    expect(get(store.localOrigin)).toEqual({ x: 20, y: 10 });
    expect(get(store.frame)).toEqual({ origin: [20, 10], y_up: false });
  });

  it('Space held to pan leaves the local origin where it was', () => {
    store.pointerAt({ x: 10, y: 10 });
    handleKey(key(' '), store);
    store.spacePanned();
    handleKeyUp(key(' '), store);
    expect(get(store.localOrigin)).toBeNull();
  });

  it('a missed Space release does not stick: a press after a blur, or a fresh press, sets the origin', () => {
    store.pointerAt({ x: 100, y: 100 });
    handleKey(key(' '), store);
    // The release never came (window blur, alt-tab); the window says it lost focus.
    store.windowBlurred();
    store.pointerAt({ x: 200, y: 100 });
    handleKey(key(' '), store);
    expect(get(store.localOrigin)).toEqual({ x: 20, y: 10 });
    // Even with no blur, a new press (not an auto-repeat) is a new press.
    store.pointerAt({ x: 300, y: 100 });
    handleKey(key(' '), store);
    expect(get(store.localOrigin)).toEqual({ x: 30, y: 10 });
    // An auto-repeat is not.
    store.pointerAt({ x: 400, y: 100 });
    handleKey(key(' ', { repeat: true }), store);
    expect(get(store.localOrigin)).toEqual({ x: 30, y: 10 });
  });

  it('a Space release with focus in a field leaves the origin Space set', () => {
    store.pointerAt({ x: 100, y: 100 });
    handleKey(key(' '), store);
    handleKeyUp(key(' ', { target: { tagName: 'INPUT', type: 'search' } }), store);
    expect(get(store.localOrigin)).toEqual({ x: 10, y: 10 });
  });

  it('a pan that took the press puts back no origin, and a local frame with it', () => {
    store.pointerAt({ x: 100, y: 100 });
    handleKey(key(' '), store);
    store.setFrameChoice('local');
    store.spacePanned();
    expect(get(store.localOrigin)).toBeNull();
    expect(get(store.frame).origin).toBe('page');
  });

  it('Space while typing or on a button is the field’s', () => {
    store.pointerAt({ x: 10, y: 10 });
    for (const tagName of ['INPUT', 'TEXTAREA', 'SELECT', 'BUTTON']) {
      expect(handleKey(key(' ', { target: { tagName } }), store)).toBe(false);
      handleKeyUp(key(' ', { target: { tagName } }), store);
    }
    expect(get(store.localOrigin)).toBeNull();
    // Off the board, there is no point to put it at.
    store.pointerAt(null);
    handleKey(key(' '), store);
    handleKeyUp(key(' '), store);
    expect(get(store.localOrigin)).toBeNull();
  });

  it('Ctrl+Shift+M starts the measure tool and Esc leaves it before the selection clears', () => {
    store.select('a');
    expect(handleKey(key('M', { ctrlKey: true, shiftKey: true }), store)).toBe(true);
    expect(get(store.measure.active)).toBe(true);
    // A ruler being drawn is dropped first, as KiCad's tool does.
    store.measure.click(0, 0);
    handleKey(key('Escape'), store);
    expect(get(store.measure.active)).toBe(true);
    expect(get(store.measure.ruler)).toBeNull();
    handleKey(key('Escape'), store);
    expect(get(store.measure.active)).toBe(false);
    expect(get(store.selection)).toBe('a');
    handleKey(key('Escape'), store);
    expect(get(store.selection)).toBeNull();
    // Plain M is not the tool's key.
    handleKey(key('m'), store);
    expect(get(store.measure.active)).toBe(false);
  });
});

describe('keys on a checkbox', () => {
  it('Esc on the Y up checkbox still leaves the measure tool; Space toggles the box', () => {
    const box = { tagName: 'INPUT', type: 'checkbox' };
    store.measure.start();
    handleKey(key('Escape', { target: box }), store);
    expect(get(store.measure.active)).toBe(false);
    store.pointerAt({ x: 10, y: 10 });
    expect(handleKey(key(' ', { target: box }), store)).toBe(false);
    handleKeyUp(key(' ', { target: box }), store);
    expect(get(store.localOrigin)).toBeNull();
    // A text input still keeps its keys.
    store.measure.start();
    handleKey(key('Escape', { target: { tagName: 'INPUT', type: 'search' } }), store);
    expect(get(store.measure.active)).toBe(true);
  });
});
