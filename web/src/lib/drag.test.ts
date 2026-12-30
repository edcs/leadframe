// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import { PointerController } from './drag';
import { BoardStore } from './stores';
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
    expect(viewer.previews.at(-1)).toEqual(['a', 12, 20]);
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
    expect(viewer.calls.slice(-2)).toEqual(['apply_change_set', 'preview_move']);
    expect(viewer.previews.at(-1)).toEqual(['a', 15, 23]);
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

  it('says the footprint can’t move there when the board refuses the preview', async () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    viewer.throwOnPreview = true;
    pointer.move({ x: 200, y: 260 });
    expect(viewer.calls.at(-1)).toBe('end_preview');
    expect(get(store.notice)?.text).toMatch(/can’t move there/i);
    expect(get(store.notice)?.text).not.toMatch(/gone/i);
  });
});

describe('R during a drag', () => {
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
  /** Selects the footprint, then presses on it and drags. */
  const dragSelected = () => {
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
  };

  it('the drop expects the revision the turn made, and goes through', async () => {
    server(7);
    dragSelected();
    const turned = store.rotateSelected();
    await settle();
    changeSet(8, 'browser');
    expect(await turned).toBe(true);
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => [c.command, c.expected_revision])).toEqual([
      ['rotate_footprint', 7],
      ['move_footprint', 8],
    ]);
    expect(viewer.calls.at(-1)).not.toBe('end_preview');
    expect(get(store.notice)).toBeNull();
  });

  it('the drop still conflicts when someone else changed the board first', async () => {
    server(8);
    dragSelected();
    changeSet(8, 'agent');
    const turned = store.rotateSelected();
    await settle();
    changeSet(9, 'browser');
    expect(await turned).toBe(true);
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => [c.command, c.expected_revision])).toEqual([
      ['rotate_footprint', 8],
      ['move_footprint', 7],
    ]);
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
    expect(viewer.previews.at(-1)?.[0]).toBe('a');
    expect(link.commands.map((c) => [c.command, c.id])).toEqual([['move_footprint', 'a']]);
    expect(get(store.selection)).toEqual(['p']);
  });

  it('selects a track on a click and never drags it', async () => {
    viewer.candidates = { items: [track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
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
    expect(link.commands.map((c) => c.id)).toEqual(['a']);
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

  it('drags a grouped footprint with its group, as one move_group, and keeps the group selected', async () => {
    // A footprint in a group: KiCad selects the group; the click was on the footprint's pad.
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.move({ x: 200, y: 260 });
    // The preview moves the whole group (the viewer expands it to every member), by the
    // offset from the press, and never one footprint alone.
    expect(viewer.groupPreviews.at(-1)).toEqual([['g'], 10, 6]);
    expect(viewer.previews).toEqual([]);
    pointer.up({ x: 200, y: 260 });
    await settle();
    expect(link.commands).toEqual([
      { board: 'b', expected_revision: 7, command: 'move_group', id: 'g', dx: 10, dy: 6 },
    ]);
    expect(get(store.selection)).toEqual(['g']);
  });

  it('drags the selected group from a press on one of its members', async () => {
    store.select(['g'], 'replace', 'p');
    viewer.rawHits = [pad, track];
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(link.commands.map((c) => [c.command, c.id, c.dx, c.dy])).toEqual([['move_group', 'g', 5, 3]]);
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
    expect(viewer.groupPreviews.at(-1)).toEqual([['g'], 5, 3]);
  });

  it('R during a group drag does nothing: there is no turn for a group', async () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    expect(pointer.draggingGroup()).toBe(false);
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    expect(pointer.draggingGroup()).toBe(false);
    pointer.move({ x: 150, y: 230 });
    expect(pointer.draggingGroup()).toBe(true);
    pointer.up({ x: 150, y: 230 });
    await settle();
    expect(pointer.draggingGroup()).toBe(false);
  });

  it('drops a group drag with a notice when the group goes away mid-drag', () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.move({ x: 150, y: 230 });
    viewer.throwOnPreview = true;
    delete viewer.others.g;
    pointer.move({ x: 200, y: 260 });
    expect(viewer.calls.at(-1)).toBe('end_preview');
    expect(get(store.notice)?.text).toMatch(/group .*gone/i);
  });

  it('R turns the footprint a click on its group landed on', async () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    expect(get(store.selection)).toEqual(['g']);
    expect(await store.rotateSelected()).toBe(true);
    expect(link.commands.map((c) => [c.command, c.id])).toEqual([['rotate_footprint', 'a']]);
  });

  it('a group chosen from the pick list turns the footprint it stands for', async () => {
    viewer.candidates = { items: [{ id: 'g', kind: 'group', label: 'group', from: 'p' }, track], more: [] };
    pointer.down({ x: 100, y: 200, button: 0, space: false });
    pointer.up({ x: 100, y: 200 });
    store.choose('g');
    expect(await store.rotateSelected()).toBe(true);
    expect(link.commands.map((c) => [c.command, c.id])).toEqual([['rotate_footprint', 'a']]);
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
