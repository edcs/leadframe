// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';

import { handleKey, type KeyLike } from './keys';
import { BoardStore } from './stores';
import { FakeLink, FakeViewer } from './testing';

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  viewer = new FakeViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link });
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
