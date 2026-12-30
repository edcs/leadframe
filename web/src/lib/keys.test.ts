// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import { handleKey, handleKeyUp, type KeyLike } from './keys';
import { BoardStore, type Mover } from './stores';
import { CommandError } from './ws';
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

function fakeMover(over: Partial<Mover>): Mover {
  return {
    startMoveTool() {},
    moving: () => false,
    turn() {},
    flip() {},
    escape: () => false,
    pointer: () => null,
    startPaste: () => false,
    startPlacing: () => false,
    placeTool: () => true,
    endPlacing() {},
    ...over,
  };
}

describe('keys', () => {
  it('Ctrl+Z undoes and Shift+Ctrl+Z redoes', async () => {
    handleKey(key('z', { ctrlKey: true }), store);
    handleKey(key('Z', { metaKey: true, shiftKey: true }), store);
    await settle();
    expect(link.commands.map((c) => c.command)).toEqual(['undo', 'redo']);
  });

  it('R with nothing selected does nothing', async () => {
    handleKey(key('r'), store);
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('kicads_default_keys_run_their_actions', async () => {
    const sent = async (k: KeyLike, selection: string[] = ['a']) => {
      link.commands.length = 0;
      store.select(selection);
      let prevented = false;
      expect(handleKey({ ...k, preventDefault: () => (prevented = true) }, store)).toBe(true);
      expect(prevented).toBe(true);
      await settle();
      return link.commands.map(({ board: _b, expected_revision: _r, ...c }) => c);
    };
    const turn = (angle: number) => [{ command: 'rotate_items', ids: ['a'], angle }];
    expect(await sent(key('r'))).toEqual(turn(90));
    expect(await sent(key('R', { shiftKey: true }))).toEqual(turn(-90));
    expect(await sent(key('f'))).toEqual([{ command: 'flip_items', ids: ['a'] }]);
    for (const k of ['Delete', 'Backspace']) {
      expect(await sent(key(k))).toEqual([{ command: 'delete_items', ids: ['a'] }]);
    }
    expect(await sent(key('l'))).toEqual([
      { command: 'set_properties', ids: ['a'], properties: { Locked: true } },
    ]);
    expect(await sent(key('s', { altKey: true }), ['a', 'g'])).toEqual([
      { command: 'swap_positions', ids: ['a', 'g'] },
    ]);
    // Option+S on a Mac gives another character.
    expect(await sent(key('ß', { altKey: true, code: 'KeyS' }), ['a', 'g'])).toEqual([
      { command: 'swap_positions', ids: ['a', 'g'] },
    ]);
    // Properties opens the footprint's dialog, which sends nothing until its OK.
    expect(await sent(key('e'))).toEqual([]);
    expect(get(store.dialog)?.name).toBe('footprintProperties');
    store.closeDialog();
    // Add Footprint opens the chooser, which sends nothing until a click places one.
    expect(await sent(key('a'))).toEqual([]);
    expect(get(store.dialog)?.name).toBe('footprintChooser');
  });

  it('Ctrl+D duplicates, then moves the copies; Ctrl+Shift+D does the same', async () => {
    for (const extra of [{ ctrlKey: true }, { metaKey: true, shiftKey: true }]) {
      const started: string[][] = [];
      store.mover = fakeMover({ startMoveTool: () => started.push(get(store.selection)) });
      link.commands.length = 0;
      link.reply = async () => ({ revision: 2, added: ['t'] });
      store.select(['a']);
      expect(handleKey(key('d', extra), store)).toBe(true);
      await settle();
      expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['duplicate_items', ['a']]]);
      expect(started).toEqual([['t']]);
    }
  });

  it('a held key repeats only a turn', async () => {
    store.select(['a', 't']);
    handleKey(key('d', { ctrlKey: true, repeat: true }), store);
    handleKey(key('l', { repeat: true }), store);
    handleKey(key('s', { altKey: true, repeat: true }), store);
    handleKey(key('f', { repeat: true }), store);
    handleKey(key('Delete', { repeat: true }), store);
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('Ctrl+A selects all and Ctrl+Shift+A nothing', () => {
    viewer.inBox = ['a', 't'];
    handleKey(key('a', { ctrlKey: true }), store);
    expect(get(store.selection)).toEqual(['a', 't']);
    handleKey(key('A', { ctrlKey: true, shiftKey: true }), store);
    expect(get(store.selection)).toEqual([]);
  });

  it('zoom_to_fit_is_home_and_cmd_0_on_a_mac', () => {
    const fits = () => viewer.calls.filter((c) => c === 'fit').length;
    expect(handleKey(key('Home'), store)).toBe(true);
    expect(fits()).toBe(1);
    expect(handleKey(key('0', { metaKey: true }), store)).toBe(true);
    expect(fits()).toBe(2);
    // Ctrl+0 is the browser's own zoom reset, and F is Flip.
    expect(handleKey(key('0', { ctrlKey: true }), store)).toBe(false);
    handleKey(key('f'), store);
    // A list that moved by Home keeps it.
    expect(handleKey(key('Home', { defaultPrevented: true }), store)).toBe(false);
    expect(fits()).toBe(2);
  });

  it('keys_typed_in_a_field_go_to_the_field', async () => {
    store.select(['a', 't']);
    const ctrl = { ctrlKey: true };
    const shift = { shiftKey: true };
    const keys = [
      key('r'), key('R', shift), key('f'), key('m'), key('l'), key('e'), key('a'), key('Delete'),
      key('Backspace'), key('Home'), key('s', { altKey: true }), key('d', ctrl),
      key('D', { ...ctrl, ...shift }), key('a', ctrl), key('A', { ...ctrl, ...shift }),
      key('0', { metaKey: true }), key('z', ctrl), key('c', ctrl), key('v', ctrl),
    ];
    const fields = [
      { tagName: 'INPUT', type: 'text' },
      { tagName: 'TEXTAREA' },
      // A search box, as the footprint chooser's.
      { tagName: 'INPUT', type: 'search' },
    ];
    for (const target of fields) {
      for (const k of keys) {
        let prevented = false;
        const handled = handleKey({ ...k, target, preventDefault: () => (prevented = true) }, store);
        expect([k.key, handled, prevented]).toEqual([k.key, false, false]);
      }
    }
    await settle();
    expect(link.commands).toEqual([]);
    expect(get(store.selection)).toEqual(['a', 't']);
    expect(viewer.calls).not.toContain('fit');
  });

  it('ignores keys while focus is in an input', async () => {
    store.select(['a']);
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
    store.select(['t']);
    expect(handleKey(key('u'), store)).toBe(true);
    expect(viewer.expansions).toEqual([['t']]);
    expect(get(store.selection)).toEqual(['t', 'p']);
    // Drawn as one selection.
    expect(viewer.selected).toEqual(['t', 'p']);
    // The next press starts from all of it; with nothing to add, it stays.
    handleKey(key('U'), store);
    expect(viewer.expansions[1]).toEqual(['t', 'p']);
    expect(get(store.selection)).toEqual(['t', 'p']);
    // Another selection replaces it all.
    store.select(['a']);
    expect(viewer.selected).toEqual(['a']);
  });

  it('u with nothing connected selected starts from the copper under the pointer', () => {
    store.pointerAt({ x: 30, y: 40 });
    viewer.underPointer = ['t', 'p'];
    handleKey(key('u'), store);
    expect(viewer.pointerConnections).toEqual([[30, 40]]);
    expect(get(store.selection)).toEqual(['t', 'p']);
    // A selection with nothing connected in it gives way to the pointer's, or to nothing.
    store.select(['g']);
    viewer.expandWith = () => [];
    viewer.underPointer = [];
    handleKey(key('u'), store);
    expect(get(store.selection)).toEqual([]);
  });

  it('u works with the measure tool on, as KiCad passes it on, but not over the pick list', () => {
    viewer.expandWith = (ids) => [...ids, 'p'];
    store.select(['t']);
    store.measure.toggle();
    handleKey(key('u'), store);
    expect(get(store.selection)).toEqual(['t', 'p']);
    store.measure.leave();
    store.select(['t']);
    store.offerChoices({ items: [{ id: 'a', kind: 'footprint', label: 'U1' }], more: [] }, { x: 0, y: 0 });
    handleKey(key('u'), store);
    expect(get(store.selection)).toEqual(['t']);
  });

  it('u on a selection it can only give back, as a graphic shape off copper, leaves it', () => {
    store.select(['t']);
    store.pointerAt({ x: 30, y: 40 });
    viewer.underPointer = ['p'];
    handleKey(key('u'), store);
    expect(get(store.selection)).toEqual(['t']);
    expect(viewer.pointerConnections).toEqual([]);
  });

  it('u in a text field types a u', () => {
    store.select(['t']);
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
  it('F on a field sends the field and shows the refusal', async () => {
    viewer.others.r = { kind: 'field', owner: 'a' };
    link.reply = async () => {
      throw new CommandError({ code: 'invalid_argument', message: 'r moves with its footprint' });
    };
    store.select(['r']);
    handleKey(key('f'), store);
    await settle();
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['flip_items', ['r']]]);
    expect(get(store.notice)?.text).toMatch(/moves with its footprint/);
  });

  it('R rotates the pad’s footprint', async () => {
    store.select(['p']);
    handleKey(key('r'), store);
    await settle();
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['rotate_items', ['a']]]);
  });
});

describe('net highlight keys', () => {
  it('backtick_highlights_selected_net', () => {
    store.select(['p']);
    expect(handleKey(key('`'), store)).toBe(true);
    expect(get(store.highlight)).toEqual({ net: 'GND' });
    expect(viewer.highlights.at(-1)).toBe('{"net":"GND"}');
    // Pressed again on the same net, it turns the highlight off, as KiCad's does.
    handleKey(key('`'), store);
    expect(get(store.highlight)).toBeNull();
    expect(viewer.highlights.at(-1)).toBe('null');
  });

  it('backtick prefers the net under the pointer, and falls back to the selection', () => {
    store.select(['p']);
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
    store.select(['a']);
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
    store.select(['p']);
    store.setHighlight({ net: 'GND' });
    handleKey(key('Escape'), store);
    expect(get(store.selection)).toEqual([]);
    expect(get(store.highlight)).toEqual({ net: 'GND' });
    handleKey(key('Escape'), store);
    expect(get(store.highlight)).toBeNull();
  });

  it('Esc closes an open pick list and leaves the highlight and selection', () => {
    store.select(['a']);
    store.setHighlight({ net: 'GND' });
    store.offerChoices(
      { items: [{ id: 'p', kind: 'pad', label: 'U1.1' }, { id: 't', kind: 'track', label: 'x' }], more: [] },
      { x: 1, y: 1 },
    );
    handleKey(key('Escape'), store);
    expect(get(store.pickChoices)).toBeNull();
    expect(get(store.selection)).toEqual(['a']);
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
    store.select(['a']);
    expect(handleKey(key('M', { ctrlKey: true, shiftKey: true }), store)).toBe(true);
    expect(get(store.measure.active)).toBe(true);
    // A ruler being drawn is dropped first, as KiCad's tool does.
    store.measure.click(0, 0);
    handleKey(key('Escape'), store);
    expect(get(store.measure.active)).toBe(true);
    expect(get(store.measure.ruler)).toBeNull();
    handleKey(key('Escape'), store);
    expect(get(store.measure.active)).toBe(false);
    expect(get(store.selection)).toEqual(['a']);
    handleKey(key('Escape'), store);
    expect(get(store.selection)).toEqual([]);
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

describe('clipboard keys', () => {
  it('copy and cut only with a selection, and leave the browser the key without one', async () => {
    const e = key('c', { ctrlKey: true });
    expect(handleKey(e, store)).toBe(false);
    store.select(['a']);
    link.reply = async () => ({ text: '(kicad_pcb)' });
    expect(handleKey(key('c', { ctrlKey: true }), store)).toBe(true);
    await settle();
    expect(link.commands.at(-1)).toMatchObject({ command: 'copy_items', ids: ['a'] });
  });

  it('a field keeps the clipboard keys', () => {
    store.select(['a']);
    for (const k of ['c', 'x', 'v']) {
      expect(handleKey(key(k, { ctrlKey: true, target: { tagName: 'INPUT' } }), store)).toBe(false);
    }
    expect(link.commands).toEqual([]);
  });
});
