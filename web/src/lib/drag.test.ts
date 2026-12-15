// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import { PointerController } from './drag';
import { BoardStore } from './stores';
import { CommandError } from './ws';
import { FakeLink, FakeViewer } from './testing';

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;
let pointer: PointerController;

beforeEach(() => {
  viewer = new FakeViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 7, text: '', text_variables: {} });
  pointer = new PointerController(viewer, store);
});

const settle = () => new Promise((r) => setTimeout(r, 0));

describe('dragging a footprint', () => {
  it('sends one move_footprint with the current revision on release', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.move({ x: 200, y: 260 });
    expect(viewer.previews.at(-1)).toEqual(['a', 20, 26]);
    pointer.up({ x: 200, y: 260 });
    await settle();
    expect(link.commands).toEqual([
      { board: 'b', expected_revision: 7, command: 'move_footprint', id: 'a', x: 20, y: 26 },
    ]);
  });

  it('a click without movement selects and sends nothing', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 101, y: 200 });
    await settle();
    expect(link.commands).toEqual([]);
    expect(get(store.selection)).toBe('a');
    expect(viewer.previews).toEqual([]);
  });

  it('rolls the preview back on a revision_mismatch and says so', async () => {
    link.reply = async () => {
      throw new CommandError({ code: 'revision_mismatch', message: 'x', current_revision: 9 });
    };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 200, y: 200 });
    pointer.up({ x: 200, y: 200 });
    await settle();
    expect(viewer.calls.at(-1)).toBe('end_preview');
    expect(get(store.notice)?.text).toMatch(/changed/i);
  });

  it('pans on the middle button without touching the footprint', () => {
    pointer.down({ x: 100, y: 200, button: 1, space: false });
    pointer.move({ x: 130, y: 210 });
    pointer.up({ x: 130, y: 210 });
    expect(viewer.calls).toContain('pan');
    expect(viewer.previews).toEqual([]);
  });
});
