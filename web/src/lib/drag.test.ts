// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { rotateCcw } from './actions';
import { PointerController } from './drag';
import { handleKey } from './keys';
import { BoardStore, SHOW_LIMIT_MS } from './stores';
import { CommandError } from './ws';
import { FakeLink, FakeViewer, MemoryStorage } from './testing';

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;
let pointer: PointerController;

beforeEach(() => {
  viewer = new FakeViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 7, text: '', text_variables: {} });
  pointer = new PointerController(viewer, store);
});

const settle = () => new Promise((r) => setTimeout(r, 0));

describe('dragging a footprint', () => {
  it('sends one move_items with the current revision on release', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.move({ x: 200, y: 260 });
    expect(viewer.previews.at(-1)).toEqual([['a'], 10, 6]);
    pointer.up({ x: 200, y: 260 });
    await settle();
    expect(link.commands).toEqual([
      { board: 'b', expected_revision: 7, command: 'move_items', ids: ['a'], dx: 10, dy: 6 },
    ]);
  });

  it('a click without movement selects and sends nothing', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 101, y: 200 });
    await settle();
    expect(link.commands).toEqual([]);
    expect(get(store.selection)).toEqual(['a']);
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

  it('is conditional on the revision seen at the press, not at the release', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 200, y: 200 });
    // An agent's change lands during the drag.
    store.handleFrame({
      type: 'change_set',
      board: 'b',
      revision: 8,
      origin: { kind: 'agent', client: 'claude' },
      items: [],
    });
    pointer.up({ x: 200, y: 200 });
    await settle();
    expect(link.commands[0].expected_revision).toBe(7);
  });

  it('keeps the footprint under the pointer when the zoom changes mid-drag', () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 120, y: 200 });
    // Zoom to 20 px per mm about the origin: the pointer now means other board points.
    viewer.to_screen = (x: number, y: number) => new Float64Array([x * 20, y * 20]);
    pointer.move({ x: 240, y: 400 });
    expect(viewer.previews.at(-1)).toEqual([['a'], 2, 0]);
  });

  it('pans on the middle button without touching the footprint', () => {
    pointer.down({ x: 100, y: 200, button: 1, space: false });
    pointer.move({ x: 130, y: 210 });
    pointer.up({ x: 130, y: 210 });
    expect(viewer.calls).toContain('pan');
    expect(viewer.previews).toEqual([]);
  });

  it('Esc abandons a drag: the preview ends and nothing is sent', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    expect(pointer.escape()).toBe(true);
    expect(viewer.calls.at(-1)).toBe('end_preview');
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('Esc with no drag going is left to the keys', () => {
    expect(pointer.escape()).toBe(false);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    expect(pointer.escape()).toBe(false);
    expect(viewer.calls).not.toContain('end_preview');
  });

  it('a cancelled pointer ends the preview and sends nothing', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.cancel();
    expect(viewer.calls.at(-1)).toBe('end_preview');
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('a refused commit ends the preview', async () => {
    link.reply = async () => {
      throw new CommandError({ code: 'invalid_argument', message: 'off the page' });
    };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(viewer.calls.at(-1)).toBe('end_preview');
  });

  it('draws the preview again where the pointer is after a change set mid-drag', () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    // A change set for the footprint (a rotation, say) ends its preview in the viewer.
    store.handleFrame({
      type: 'change_set',
      board: 'b',
      revision: 8,
      origin: { kind: 'browser', client: 'me' },
      items: [],
    });
    expect(viewer.calls.slice(-2)).toEqual(['apply_change_set', 'preview_items']);
    expect(viewer.previews.at(-1)).toEqual([['a'], 5, 3]);
  });

  it('leaves the board alone after a change set once the drag is over', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    const before = viewer.previews.length;
    store.handleFrame({ type: 'change_set', board: 'b', revision: 8, origin: { kind: 'browser', client: 'me' }, items: [] });
    expect(viewer.previews.length).toBe(before);
  });

  it('drops the drag with a notice when the footprint goes away mid-drag', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    viewer.throwOnPreview = true;
    viewer.footprintList = [];
    expect(() => pointer.move({ x: 200, y: 260 })).not.toThrow();
    expect(viewer.calls.at(-1)).toBe('end_preview');
    expect(get(store.notice)?.text).toMatch(/gone/i);
    pointer.up({ x: 200, y: 260 });
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('says the items can’t move there when the board refuses the preview', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    viewer.throwOnPreview = true;
    pointer.move({ x: 200, y: 260 });
    expect(viewer.calls.at(-1)).toBe('end_preview');
    expect(get(store.notice)?.text).toMatch(/can’t move there/i);
    expect(get(store.notice)?.text).not.toMatch(/gone/i);
  });
});

describe('R before a drag', () => {
  /** The server: each command is one revision more than the last. */
  const server = (from: number) => {
    let rev = from;
    link.reply = async () => ({ revision: ++rev, changed: [{ id: 'a', kind: 'footprint', deleted: false }] });
  };
  const changeSet = (revision: number, kind: 'browser' | 'agent') =>
    store.handleFrame({
      type: 'change_set',
      board: 'b',
      revision,
      origin: { kind, client: kind === 'agent' ? 'claude' : 'me' },
      items: [],
    });
  /** Selects the footprint, turns it, and drags it before the turn's result is in. */
  const turnThenDrag = () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    const turned = rotateCcw(store);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    return turned;
  };

  it('the drop expects the revision the turn made, and goes through', async () => {
    server(7);
    const turned = turnThenDrag();
    await settle();
    changeSet(8, 'browser');
    expect(await turned).toBe(true);
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => [c.command, c.expected_revision])).toEqual([
      ['rotate_items', 7],
      ['move_items', 8],
    ]);
    expect(viewer.calls.at(-1)).not.toBe('end_preview');
    expect(get(store.notice)).toBeNull();
  });

  it('the drop still conflicts when someone else changed the board first', async () => {
    server(8);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    changeSet(8, 'agent');
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => [c.command, c.expected_revision])).toEqual([['move_items', 7]]);
  });
});

describe('selecting what is under the pointer', () => {
  const pad = { id: 'p', kind: 'pad', label: 'U1.1' };
  const track = { id: 't', kind: 'track', label: 'VCC' };

  it('drags a pad’s footprint and keeps the pad selected', async () => {
    viewer.candidates = { items: [pad], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(viewer.previews.at(-1)?.[0]).toEqual(['a']);
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['move_items', ['a']]]);
    expect(get(store.selection)).toEqual(['p']);
  });

  it('drags a footprint’s field as itself, and shows the refusal', async () => {
    viewer.others.r = { kind: 'field', owner: 'a' };
    viewer.candidates = { items: [{ id: 'r', kind: 'field', label: 'U1' }], more: [] };
    link.reply = async () => {
      throw new CommandError({ code: 'invalid_argument', message: 'r moves with its footprint' });
    };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(viewer.previews.at(-1)?.[0]).toEqual(['r']);
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['move_items', ['r']]]);
    expect(get(store.notice)?.text).toMatch(/moves with its footprint/);
  });

  it('sends the drop of a field the viewer can’t draw, for the server to refuse', async () => {
    viewer.others.r = { kind: 'field', owner: 'a' };
    viewer.candidates = { items: [{ id: 'r', kind: 'field', label: 'U1' }], more: [] };
    viewer.throwOnPreview = true;
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['move_items', ['r']]]);
  });

  it('gives up a footprint held with its own field when that can’t be drawn', () => {
    viewer.others.r = { kind: 'field', owner: 'a' };
    store.select(['a', 'r']);
    viewer.candidates = { items: [{ id: 'r', kind: 'field', label: 'U1' }], more: [] };
    viewer.throwOnPreview = true;
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    expect(get(store.notice)?.text).toBe('The items can’t move there.');
  });

  it('selects a track on a click, without moving it', async () => {
    viewer.candidates = { items: [track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 101, y: 200 });
    await settle();
    expect(viewer.previews).toEqual([]);
    expect(link.commands).toEqual([]);
    expect(get(store.selection)).toEqual(['t']);
    expect(viewer.selected).toEqual(['t']);
  });

  it('offers a pick list where KiCad would ask, and selects nothing until a choice', () => {
    viewer.candidates = { items: [pad, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    expect(get(store.pickChoices)).toEqual([pad, track]);
    expect(get(store.pickAt)).toEqual({ x: 100, y: 200 });
    expect(get(store.pickNotes)).toEqual(['', '']);
    expect(get(store.selection)).toEqual([]);
    store.previewChoice('t');
    expect(viewer.highlights.at(-1)).toBe('{"ids":["t"]}');
    store.choose('t');
    expect(get(store.pickChoices)).toBeNull();
    expect(get(store.selection)).toEqual(['t']);
    expect(viewer.highlights.at(-1)).toBe('null');
  });

  it('does not drag where it would have to ask', async () => {
    viewer.candidates = { items: [pad, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 160, y: 240 });
    pointer.up({ x: 160, y: 240 });
    await settle();
    expect(viewer.previews).toEqual([]);
    expect(get(store.pickChoices)).toEqual([pad, track]);
  });

  it('drags the selection when the press is on it, however many items are there', async () => {
    store.select(['p']);
    viewer.rawHits = [pad, track];
    viewer.candidates = { items: [pad, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => c.ids)).toEqual([['a']]);
    expect(get(store.pickChoices)).toBeNull();
    expect(get(store.selection)).toEqual(['p']);
  });

  it('a press while the pick list is open only closes it', () => {
    viewer.candidates = { items: [pad, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    viewer.candidates = { items: [track], more: [] };
    pointer.down({ x: 300, y: 300, button: 0, space: false });
    pointer.up({ x: 300, y: 300 });
    expect(get(store.pickChoices)).toBeNull();
    expect(get(store.selection)).toEqual([]);
  });

  it('a pan or a zoom closes the pick list', () => {
    viewer.candidates = { items: [pad, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    pointer.wheel(100, 200, -100);
    expect(get(store.pickChoices)).toBeNull();
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    pointer.down({ x: 100, y: 200, button: 1, space: false });
    expect(get(store.pickChoices)).toBeNull();
    expect(viewer.calls).toContain('zoom_at');
  });

  it('shows the items the narrowing set aside on request', () => {
    viewer.candidates = { items: [pad, track], more: [{ id: 'a', kind: 'footprint', label: 'U1' }] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    expect(get(store.pickHasMore)).toBe(true);
    store.showMoreChoices();
    expect(get(store.pickChoices)?.map((c) => c.id)).toEqual(['p', 't', 'a']);
    expect(get(store.pickNotes)).toEqual(['', '', '']);
    expect(get(store.pickHasMore)).toBe(false);
  });

  it('drags a grouped footprint with its group, as one move_items, and keeps the group selected', async () => {
    // A footprint in a group: KiCad selects the group; the click was on the footprint's pad.
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.move({ x: 200, y: 260 });
    // The preview moves the whole group (the viewer expands it to every member), by the
    // offset from the press, and never one footprint alone.
    expect(viewer.previews.at(-1)).toEqual([['g'], 10, 6]);
    pointer.up({ x: 200, y: 260 });
    await settle();
    expect(link.commands).toEqual([
      { board: 'b', expected_revision: 7, command: 'move_items', ids: ['g'], dx: 10, dy: 6 },
    ]);
    expect(get(store.selection)).toEqual(['g']);
  });

  it('drags the selected group from a press on one of its members', async () => {
    store.select(['g']);
    viewer.rawHits = [pad, track];
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => [c.command, c.ids, c.dx, c.dy])).toEqual([['move_items', ['g'], 5, 3]]);
    expect(get(store.pickChoices)).toBeNull();
    expect(get(store.selection)).toEqual(['g']);
  });

  it('Esc abandons a group drag and sends nothing', async () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    expect(pointer.escape()).toBe(true);
    expect(viewer.calls.at(-1)).toBe('end_preview');
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('draws the group again where the pointer is after a change set mid-drag', () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    store.handleFrame({ type: 'change_set', board: 'b', revision: 8, origin: { kind: 'agent', client: 'claude' }, items: [] });
    expect(viewer.calls.slice(-2)).toEqual(['apply_change_set', 'preview_items']);
    expect(viewer.previews.at(-1)).toEqual([['g'], 5, 3]);
  });

  it('drops a group drag with a notice when the group goes away mid-drag', () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    viewer.throwOnPreview = true;
    delete viewer.others.g;
    pointer.move({ x: 200, y: 260 });
    expect(viewer.calls.at(-1)).toBe('end_preview');
    expect(get(store.notice)?.text).toMatch(/gone/i);
  });

  it('R turns the whole group a click selected, as KiCad’s Rotate does', async () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    expect(get(store.selection)).toEqual(['g']);
    expect(await rotateCcw(store)).toBe(true);
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['rotate_items', ['g']]]);
  });

  it('a group chosen from the pick list turns whole', async () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    store.choose('g');
    expect(await rotateCcw(store)).toBe(true);
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['rotate_items', ['g']]]);
  });

  it('a net highlight survives opening, hovering and closing the pick list', () => {
    store.setHighlight({ net: 'VCC' });
    expect(viewer.highlights.at(-1)).toBe('{"net":"VCC"}');
    viewer.candidates = { items: [pad, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    store.previewChoice('t');
    expect(viewer.highlights.at(-1)).toBe('{"ids":["t"],"net":"VCC"}');
    store.closeChoices();
    expect(viewer.highlights.at(-1)).toBe('{"net":"VCC"}');
    expect(get(store.highlight)).toEqual({ net: 'VCC' });
    // Choosing an entry keeps it too.
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    store.previewChoice('p');
    store.choose('p');
    expect(viewer.highlights.at(-1)).toBe('{"net":"VCC"}');
  });

  it('a click on nothing clears the selection', () => {
    store.select(['t']);
    viewer.candidates = { items: [], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    expect(get(store.selection)).toEqual([]);
    expect(viewer.selected).toEqual([]);
  });
});

describe('the pointer with the measure tool on', () => {
  it('a click measures instead of selecting, and a drag ends the ruler where it is let go', async () => {
    store.measure.start();
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 300, y: 200 });
    store.pointerAt({ x: 300, y: 200 });
    pointer.up({ x: 300, y: 200 });
    await settle();
    expect(get(store.selection)).toEqual([]);
    expect(link.commands).toEqual([]);
    expect(viewer.previews).toEqual([]);
    const ruler = get(store.measure.ruler)!;
    expect(ruler.fixed).toBe(true);
    expect(ruler.from).toEqual({ x: 10, y: 20 });
    expect(ruler.to).toEqual({ x: 30, y: 20 });
    expect(ruler.delta!.dx).toBe(20);
  });

  it('a Space drag pans and keeps the local origin where it was', () => {
    store.pointerAt({ x: 100, y: 200 });
    store.spacePressed();
    pointer.down({ x: 100, y: 200, button: 0, space: true });
    pointer.move({ x: 150, y: 200 });
    pointer.up({ x: 150, y: 200 });
    store.spaceReleased();
    expect(viewer.calls).toContain('pan');
    expect(get(store.localOrigin)).toBeNull();
  });
});

describe('selecting with a box and with modifiers', () => {
  const nothing = { items: [], more: [] };
  const hit = (id: string, kind = 'track') => ({ items: [{ id, kind, label: id }], more: [] });
  const click = (mode?: 'add' | 'remove' | 'toggle') => {
    pointer.down({ x: 100, y: 200, button: 0, space: false, mode });
    pointer.up({ x: 100, y: 200 });
  };

  it('a drag from empty board draws a box and selects what it takes', () => {
    store.select(['a']);
    viewer.candidates = nothing;
    viewer.inBox = ['t', 'p'];
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 300, y: 300 });
    // The box starts from nothing.
    expect(get(store.selection)).toEqual([]);
    expect(get(store.selectionBox)).toEqual({ from: { x: 10, y: 20 }, to: { x: 30, y: 30 }, crossing: false });
    pointer.up({ x: 300, y: 300 });
    expect(viewer.areas).toEqual([[10, 20, 30, 30, false]]);
    expect(viewer.calls).not.toContain('pan');
    expect(get(store.selection)).toEqual(['t', 'p']);
    expect(get(store.selectionBox)).toBeNull();
  });

  it('a box drawn right to left crosses, and Shift adds what it takes, from an item too', () => {
    store.select(['a']);
    viewer.inBox = ['a', 't'];
    pointer.down({ x: 100, y: 200, button: 0, space: false, mode: 'add' });
    pointer.move({ x: 50, y: 250 });
    expect(get(store.selection)).toEqual(['a']);
    pointer.up({ x: 50, y: 250 });
    expect(viewer.areas).toEqual([[10, 20, 5, 25, true]]);
    expect(viewer.previews).toEqual([]);
    expect(get(store.selection)).toEqual(['a', 't']);
  });

  it('seen from the back, the box’s corners stay under the pointer', () => {
    viewer.candidates = nothing;
    viewer.to_screen = (x: number, y: number) => new Float64Array([1000 - x * 10, y * 10]);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 300, y: 300 });
    pointer.up({ x: 300, y: 300 });
    expect(viewer.areas).toEqual([[90, 20, 70, 30, false]]);
  });

  it('a drag from a zone’s fill draws a box, and a click there selects the zone', () => {
    viewer.others.z = { kind: 'zone' };
    viewer.candidates = { items: [{ id: 'z', kind: 'zone', label: 'GND', fill: true }], more: [] };
    click();
    expect(get(store.selection)).toEqual(['z']);
    store.select([]);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 300, y: 300 });
    pointer.up({ x: 300, y: 300 });
    expect(viewer.areas).toHaveLength(1);
  });

  it('Esc drops the box and takes nothing', () => {
    viewer.candidates = nothing;
    viewer.inBox = ['t'];
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 300, y: 300 });
    expect(pointer.escape()).toBe(true);
    pointer.up({ x: 300, y: 300 });
    expect(viewer.areas).toEqual([]);
    expect(get(store.selectionBox)).toBeNull();
    expect(get(store.selection)).toEqual([]);
  });

  it('a click adds, toggles or removes, and on nothing keeps the selection', () => {
    viewer.candidates = hit('t');
    store.select(['a']);
    click('add');
    expect(get(store.selection)).toEqual(['a', 't']);
    click('toggle');
    expect(get(store.selection)).toEqual(['a']);
    click('toggle');
    expect(get(store.selection)).toEqual(['a', 't']);
    click('remove');
    expect(get(store.selection)).toEqual(['a']);
    click('remove');
    expect(get(store.selection)).toEqual(['a']);
    viewer.candidates = nothing;
    click('add');
    expect(get(store.selection)).toEqual(['a']);
  });

  it('a choice from the pick list takes the click’s modifier', () => {
    viewer.candidates = { items: [...hit('t').items, ...hit('p', 'pad').items], more: [] };
    store.select(['a']);
    click('add');
    store.choose('p');
    expect(get(store.selection)).toEqual(['a', 'p']);
    // Removing asks only among the selected, and there is one.
    click('remove');
    expect(get(store.pickChoices)).toBeNull();
    expect(get(store.selection)).toEqual(['a']);
  });
});

describe('moving any item', () => {
  const via = { id: 'v', kind: 'via', label: 'GND' };
  const track = { id: 't', kind: 'track', label: 'VCC' };
  const press = (x = 100, y = 200) => pointer.down({ x, y, button: 0, space: false });
  const key = (k: string, shiftKey = false, ctrlKey = false) =>
    handleKey({ key: k, ctrlKey, metaKey: false, shiftKey, target: null, preventDefault() {} }, store);
  /** The pointer over a canvas pixel, as the canvas reports it. */
  const hover = (x: number, y: number) => {
    pointer.move({ x, y });
    store.pointerAt({ x, y });
  };
  beforeEach(() => {
    viewer.others.v = { kind: 'via' };
  });

  it('dragging_a_track_sends_one_move_items_with_the_snapped_delta', async () => {
    viewer.candidates = { items: [track], more: [] };
    // The press is off the track's end, which is then what lands under the pointer.
    viewer.anchors.t = [10.2, 20.1];
    press();
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands).toEqual([
      { board: 'b', expected_revision: 7, command: 'move_items', ids: ['t'], dx: 4.8, dy: 2.9 },
    ]);
    expect(get(store.selection)).toEqual(['t']);
  });

  it('dragging_a_selection_of_three_moves_all_three', async () => {
    store.select(['p', 't', 'v']);
    viewer.rawHits = [track];
    viewer.candidates = { items: [track], more: [] };
    press();
    pointer.move({ x: 150, y: 230 });
    expect(viewer.previews.at(-1)?.[0]).toEqual(['a', 't', 'v']);
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['move_items', ['a', 't', 'v']]]);
    expect(get(store.selection)).toEqual(['p', 't', 'v']);
  });

  it('the_move_tool_follows_the_pointer_and_a_click_drops_it', async () => {
    viewer.anchors.v = [30, 30];
    store.select(['v']);
    hover(310, 300);
    key('m');
    expect(viewer.previews.at(-1)).toEqual([['v'], 1, 0]);
    hover(350, 320);
    expect(viewer.previews.at(-1)).toEqual([['v'], 5, 2]);
    press(350, 320);
    pointer.up({ x: 350, y: 320 });
    await settle();
    expect(link.commands).toEqual([
      { board: 'b', expected_revision: 7, command: 'move_items', ids: ['v'], dx: 5, dy: 2 },
    ]);
    expect(get(store.selection)).toEqual(['v']);
    // The tool is over: the pointer moves nothing.
    const drawn = viewer.previews.length;
    hover(400, 400);
    expect(viewer.previews.length).toBe(drawn);
    expect(pointer.moving()).toBe(false);
  });

  it('a middle drag pans during the move tool, and the items stay under the pointer', () => {
    store.select(['v']);
    hover(100, 200);
    key('m');
    pointer.down({ x: 100, y: 200, button: 1, space: false });
    pointer.move({ x: 130, y: 210 });
    pointer.up({ x: 130, y: 210 });
    expect(viewer.calls).toContain('pan');
    expect(pointer.moving()).toBe(true);
    expect(link.commands).toEqual([]);
  });

  it('r_and_f_while_moving_turn_and_flip_about_the_grab_point_and_the_drop_sends_one_batch', async () => {
    store.select(['a', 't']);
    hover(120, 210);
    key('m');
    key('r');
    key('R', true);
    key('f');
    // Several items flip about the middle of their box, not the point they were picked up by.
    const turn = (degrees: number) => ({ rotate: { degrees, about: [10, 20] } });
    expect(viewer.turned.at(-1)).toEqual([
      ['a', 't'],
      [turn(90), turn(-90), { flip: { about: [11, 22] } }],
      2,
      1,
    ]);
    press(150, 230);
    await settle();
    const about = { x: 10, y: 20 };
    const ids = ['a', 't'];
    expect(link.commands).toEqual([
      {
        board: 'b',
        expected_revision: 7,
        command: 'batch',
        commands: [
          { command: 'rotate_items', ids, angle: 90, about },
          { command: 'rotate_items', ids, angle: -90, about },
          { command: 'flip_items', ids, about: { x: 11, y: 22 } },
          { command: 'move_items', ids, dx: 5, dy: 3 },
        ],
      },
    ]);
  });

  it('r during a drag turns the preview, the other way seen from the back', async () => {
    viewer.viewState.from_back = true;
    press();
    pointer.move({ x: 150, y: 230 });
    key('r');
    expect(viewer.turned.at(-1)?.[1]).toEqual([{ rotate: { degrees: -90, about: [10, 20] } }]);
    expect(link.commands).toEqual([]);
  });

  it('a lone footprint is marked where its turns and the move put it', () => {
    store.select(['a']);
    viewer.anchors.a = [12, 20];
    hover(120, 200);
    key('m');
    key('r');
    // 2 mm left of the anchor, turned counter-clockwise, is 2 mm below it.
    expect(get(store.selectedAt)).toEqual({ x: 12, y: 22 });
  });

  it('f while moving a lone footprint flips it about the point it was picked up by', () => {
    store.select(['a']);
    viewer.anchors.a = [12, 20];
    hover(120, 200);
    key('m');
    key('f');
    expect(viewer.turned.at(-1)?.[1]).toEqual([{ flip: { about: [12, 20] } }]);
    expect(get(store.selectedAt)).toEqual({ x: 14, y: 20 });
  });

  it('M over an unselected item with nothing selected moves it, and leaves nothing selected', async () => {
    viewer.moveCandidates = { items: [via], more: [] };
    viewer.anchors.v = [30, 30];
    hover(310, 300);
    key('m');
    expect(viewer.previews.at(-1)).toEqual([['v'], 1, 0]);
    expect(get(store.selection)).toEqual(['v']);
    press(350, 320);
    await settle();
    expect(link.commands).toEqual([
      { board: 'b', expected_revision: 7, command: 'move_items', ids: ['v'], dx: 5, dy: 2 },
    ]);
    expect(get(store.selection)).toEqual([]);
  });

  it('M with nothing selected and nothing under the pointer does nothing', async () => {
    hover(310, 300);
    key('m');
    expect(pointer.moving()).toBe(false);
    hover(350, 320);
    expect(viewer.previews).toEqual([]);
    expect(get(store.pickChoices)).toBeNull();
  });

  it('M over several items asks which, then moves the one chosen; Esc selects nothing', () => {
    viewer.moveCandidates = { items: [via, track], more: [] };
    hover(100, 200);
    key('m');
    expect(pointer.moving()).toBe(false);
    expect(get(store.pickChoices)?.map((c) => c.id)).toEqual(['v', 't']);
    store.choose('t');
    expect(pointer.moving()).toBe(true);
    hover(150, 230);
    expect(viewer.previews.at(-1)?.[0]).toEqual(['t']);
    pointer.escape();
    expect(get(store.selection)).toEqual([]);
    expect(link.commands).toEqual([]);
  });

  it('escape_puts_a_moving_selection_back_and_sends_nothing', async () => {
    store.select(['a', 't']);
    hover(100, 200);
    key('m');
    hover(150, 230);
    expect(pointer.escape()).toBe(true);
    expect(viewer.calls.at(-1)).toBe('end_preview');
    press(150, 230);
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('Ctrl+Z during a move puts the items back and undoes nothing', async () => {
    store.select(['t']);
    hover(100, 200);
    key('m');
    key('z', false, true);
    await settle();
    expect(pointer.moving()).toBe(false);
    expect(link.commands).toEqual([]);
  });

  it('a drop where the items were picked up sends nothing', async () => {
    store.select(['t']);
    hover(100, 200);
    key('m');
    press();
    await settle();
    expect(link.commands).toEqual([]);
    expect(viewer.calls.at(-1)).toBe('end_preview');
  });

  it('a locked item in the selection moves nothing, by drag or with M, and says why', async () => {
    store.select(['a', 't']);
    viewer.locked = ['t'];
    viewer.rawHits = [track];
    press();
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    expect(get(store.notice)?.text).toMatch(/locked/i);
    store.dismiss();
    hover(100, 200);
    key('m');
    expect(get(store.notice)?.text).toMatch(/locked/i);
    await settle();
    expect(viewer.previews).toEqual([]);
    expect(link.commands).toEqual([]);
    expect(get(store.selection)).toEqual(['a', 't']);
  });

  it('M on a footprint’s field picks up the field, not the footprint', async () => {
    viewer.others.r = { kind: 'field', owner: 'a' };
    store.select(['r']);
    hover(100, 200);
    key('m');
    hover(150, 230);
    press(150, 230);
    await settle();
    expect(viewer.previews.at(-1)?.[0]).toEqual(['r']);
    expect(link.commands.map((c) => [c.command, c.ids])).toEqual([['move_items', ['r']]]);
  });

  it('a drag on a pad of a locked footprint selects the pad and moves nothing', async () => {
    viewer.candidates = { items: [{ id: 'p', kind: 'pad', label: 'U1.1' }], more: [] };
    viewer.locked = ['a'];
    press();
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(get(store.selection)).toEqual(['p']);
    expect(get(store.notice)?.text).toMatch(/locked/i);
    expect(viewer.previews).toEqual([]);
    expect(link.commands).toEqual([]);
  });

  it('R on a pad of a locked footprint asks for its footprint, and shows the refusal', async () => {
    viewer.candidates = { items: [{ id: 'p', kind: 'pad', label: 'U1.1' }], more: [] };
    link.reply = async () => {
      throw new CommandError({
        code: 'invalid_argument',
        message: 'a is locked, so it can’t turn; unlock it first, or give include_locked: true',
      });
    };
    press();
    pointer.up({ x: 100, y: 200 });
    expect(get(store.selection)).toEqual(['p']);
    key('r');
    await settle();
    expect(link.commands.map((c) => [c.command, c.ids, c.include_locked])).toEqual([
      ['rotate_items', ['a'], undefined],
    ]);
    expect(get(store.notice)?.text).toMatch(/^Footprint U1 is locked, so it can’t turn/);
  });

  it('an agent deleting one of the moving items ends the move with a notice', () => {
    store.select(['t', 'v']);
    hover(100, 200);
    key('m');
    viewer.throwOnPreview = true;
    delete viewer.others.v;
    store.handleFrame({ type: 'change_set', board: 'b', revision: 8, origin: { kind: 'agent', client: 'claude' }, items: [] });
    expect(pointer.moving()).toBe(false);
    expect(get(store.notice)?.text).toMatch(/gone/i);
  });
});

describe('a double click', () => {
  it('opens_the_properties_of_the_one_item_selected', () => {
    for (const [ids, mode] of [[[], 'replace'], [['a', 't'], 'replace'], [['g'], 'replace'], [['a'], 'toggle']] as const) {
      store.select([...ids]);
      pointer.doubleClick({ button: 0, mode });
      expect(get(store.dialog)).toBeNull();
    }
    store.select(['a']);
    pointer.doubleClick({ button: 2 });
    expect(get(store.dialog)).toBeNull();
    pointer.doubleClick({ button: 0 });
    expect(get(store.dialog)).toMatchObject({ name: 'footprintProperties', props: { id: 'a' } });
  });
});

describe('pasting', () => {
  const options = { references: 'keep', clearNets: false } as const;
  const hover = (x: number, y: number) => {
    pointer.move({ x, y });
    store.hoverAt = { x, y };
  };

  it('follows the pointer and sends one paste at the click, with what R and F made', async () => {
    store.select(['a']);
    hover(100, 200);
    expect(pointer.startPaste('(kicad_pcb)', options)).toBe(true);
    expect(pointer.moving()).toBe(true);
    expect(get(store.selection)).toEqual([]);
    expect(viewer.ghosts.at(-1)).toEqual([10, 20, 0, false]);
    pointer.turn(false);
    pointer.flip();
    // A turn after a flip goes the other way before it.
    pointer.turn(false);
    expect(viewer.ghosts.at(-1)).toEqual([10, 20, 0, true]);
    pointer.turn(false);
    pointer.down({ x: 150, y: 230, button: 0, space: false });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(pointer.moving()).toBe(false);
    expect(link.commands).toEqual([
      {
        board: 'b',
        expected_revision: 7,
        command: 'paste',
        text: '(kicad_pcb)',
        x: 15,
        y: 23,
        references: 'keep',
        angle: 270,
        flip: true,
      },
    ]);
  });

  it('flips several items about their middle, moving the origin off the pointer', () => {
    hover(100, 200);
    pointer.startPaste('(kicad_pcb)', options);
    viewer.ghostPivot = [13, 20];
    pointer.flip();
    expect(viewer.ghosts.at(-1)).toEqual([16, 20, 0, true]);
    // The offset turns with the items, about the pointer.
    pointer.turn(false);
    expect(viewer.ghosts.at(-1)).toEqual([10, 14, 270, true]);
  });

  it('Esc drops it and sends nothing', async () => {
    hover(100, 200);
    pointer.startPaste('(kicad_pcb)', options);
    expect(pointer.escape()).toBe(true);
    expect(viewer.calls.at(-1)).toBe('end_ghost');
    expect(pointer.moving()).toBe(false);
    await settle();
    expect(link.commands).toEqual([]);
  });

  it('text the viewer refuses says why and draws nothing', () => {
    expect(pointer.startPaste('hello', options)).toBe(false);
    expect(pointer.moving()).toBe(false);
    expect(get(store.notice)?.text).toMatch(/clipboard/);
  });

  it('selects what it pasted once its change set lands, however late', async () => {
    vi.useFakeTimers();
    link.reply = async () => ({ revision: 8, added: ['t'] });
    hover(100, 200);
    pointer.startPaste('(kicad_pcb)', options);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    await vi.advanceTimersByTimeAsync(10_000);
    expect(get(store.selection)).toEqual([]);
    store.handleFrame({ type: 'change_set', board: 'b', revision: 8, origin: { kind: 'browser', client: 'me' }, items: [] });
    await vi.advanceTimersByTimeAsync(0);
    expect(get(store.selection)).toEqual(['t']);
    vi.useRealTimers();
  });

  it('leaves a selection made while the paste is on its way alone', async () => {
    vi.useFakeTimers();
    link.reply = async () => ({ revision: 8, added: ['t'] });
    hover(100, 200);
    pointer.startPaste('(kicad_pcb)', options);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    await vi.advanceTimersByTimeAsync(0);
    store.select(['a']);
    store.handleFrame({ type: 'change_set', board: 'b', revision: 8, origin: { kind: 'browser', client: 'me' }, items: [] });
    await vi.advanceTimersByTimeAsync(0);
    expect(get(store.selection)).toEqual(['a']);
    vi.useRealTimers();
  });

  it('says so when the change set of a paste never arrives', async () => {
    vi.useFakeTimers();
    link.reply = async () => ({ revision: 8, added: ['t'] });
    hover(100, 200);
    pointer.startPaste('(kicad_pcb)', options);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    await vi.advanceTimersByTimeAsync(SHOW_LIMIT_MS);
    expect(get(store.selection)).toEqual([]);
    expect(get(store.notice)?.text).toMatch(/hasn’t reached this page/);
    vi.useRealTimers();
  });

  it('a paste the server refuses shows its message and leaves no ghost', async () => {
    link.reply = async () => {
      throw new CommandError({ code: 'invalid_argument', message: 'a pasted pad is on no layer' });
    };
    hover(100, 200);
    pointer.startPaste('(kicad_pcb)', options);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    await settle();
    expect(pointer.moving()).toBe(false);
    expect(get(store.notice)?.text).toBe('a pasted pad is on no layer');
  });

  it('another board drops it', () => {
    hover(100, 200);
    pointer.startPaste('(kicad_pcb)', options);
    store.openBoard('c');
    expect(pointer.moving()).toBe(false);
  });
});

describe('placing a library footprint', () => {
  const choice = { library: 'L', name: 'F', sexpr: '(footprint)' };
  const click = (x: number) => pointer.down({ x, y: 200, button: 0, space: false });
  const sent = () => link.commands.map(({ board: _b, expected_revision: _r, ...c }) => c);
  const chooserOpen = () => get(store.dialog)?.name === 'footprintChooser';
  const place = () => {
    pointer.move({ x: 100, y: 200 });
    expect(pointer.placeTool()).toBe(true);
    expect(pointer.startPlacing(choice)).toBe(true);
  };

  it('places at a click, turned and on the side shown, and the next click opens the chooser', async () => {
    place();
    pointer.turn(false);
    pointer.flip();
    click(100);
    await settle();
    expect(sent()).toEqual([
      { command: 'place_footprint', library: 'L', name: 'F', x: 10, y: 20, angle: 90, side: 'back' },
    ]);
    expect(pointer.moving()).toBe(false);
    expect(viewer.calls).toContain('end_ghost');
    expect(chooserOpen()).toBe(false);
    click(200);
    expect(chooserOpen()).toBe(true);
    // Cancelling it leaves the tool on.
    store.closeDialog();
    click(200);
    expect(chooserOpen()).toBe(true);
    expect(sent()).toHaveLength(1);
  });

  it('drops the footprint at the first Esc and ends at the second', () => {
    place();
    expect(pointer.escape()).toBe(true);
    expect(pointer.moving()).toBe(false);
    click(100);
    expect(chooserOpen()).toBe(true);
    // The dialog's own Esc isn't the tool's.
    expect(pointer.escape()).toBe(false);
    store.closeDialog();
    expect(pointer.escape()).toBe(true);
    expect(pointer.escape()).toBe(false);
    click(100);
    expect(chooserOpen()).toBe(false);
    expect(link.commands).toEqual([]);
  });

  it('drops the footprint at Ctrl+Z and stays on', () => {
    place();
    handleKey({ key: 'z', ctrlKey: true, preventDefault() {} } as KeyboardEvent, store);
    expect(pointer.moving()).toBe(false);
    expect(link.commands).toEqual([]);
    click(100);
    expect(chooserOpen()).toBe(true);
  });

  it.each([
    ['the measure tool', () => store.measure.toggle()],
    ['the local ratsnest tool', () => store.localRatsnest.toggle()],
    ['opening another board', () => store.openBoard('c')],
  ])('ends with %s', (_, start) => {
    place();
    start();
    expect(pointer.moving()).toBe(false);
    store.measure.leave();
    store.localRatsnest.end();
    click(100);
    expect(chooserOpen()).toBe(false);
  });

  it('drops the footprint for the move tool and comes back after it', async () => {
    place();
    viewer.moveCandidates = {
      items: [{ id: 'a', description: 'a', fill: false }],
      more: [],
    } as unknown as typeof viewer.moveCandidates;
    pointer.startMoveTool();
    expect(viewer.calls).toContain('end_ghost');
    expect(pointer.moving()).toBe(true);
    click(200);
    await settle();
    expect(sent().map((c) => c.command)).toEqual(['move_items']);
    click(200);
    expect(chooserOpen()).toBe(true);
  });
});
