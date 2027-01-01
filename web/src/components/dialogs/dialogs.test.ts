// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';

import * as actions from '../../lib/actions';
import {
  dialogKey,
  isOffBoard,
  moveExactFields,
  moveExactForm,
  positionFields,
  positionForm,
  rememberMoveExact,
  rememberPosition,
  resetOffset,
  togglePolar,
  type MoveExactForm,
  type PolarPair,
} from '../../lib/dialogs';
import { PointerController } from '../../lib/drag';
import { handleKey, type KeyLike } from '../../lib/keys';
import { LOCKED } from '../../lib/selection';
import { BoardStore } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import { CommandError } from '../../lib/ws';

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  viewer = new FakeViewer();
  viewer.footprintList.push({ ...viewer.footprintList[0], id: 'b2', reference: 'U2', x: 30, y: 40 });
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
});

const sent = () => link.commands.map(({ board: _b, ...c }) => c);
const refuse = (message: string) => {
  link.reply = async () => {
    throw new CommandError({ code: 'invalid_argument', message });
  };
};

function key(name: string, more: Partial<KeyLike> = {}) {
  const done = { prevented: false, stopped: false };
  const event = {
    key: name,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    target: null,
    preventDefault: () => void (done.prevented = true),
    stopPropagation: () => void (done.stopped = true),
    ...more,
  };
  return { event, done };
}

/** The polar switch, on fields it takes. */
const toggle = <T extends PolarPair>(form: T, yUp: boolean): T => {
  const next = togglePolar(form, yUp);
  if ('error' in next) throw new Error(next.error);
  return next;
};

const form = (patch: Partial<MoveExactForm>): MoveExactForm => ({ ...moveExactForm(store, false), ...patch });

describe('the dialog frame', () => {
  it('a_failed_ok_keeps_the_dialog_open_with_the_message', async () => {
    store.openDialog('moveExact', { ids: ['a'] });
    refuse('a is locked');
    const command = { command: 'move_items', ids: ['a'], dx: 1, dy: 0 } as const;
    expect(await store.submitDialog(command, ['a'])).toBe(false);
    expect(get(store.dialog)).toMatchObject({ name: 'moveExact', error: 'Footprint U1 is locked' });
    expect(get(store.notice)).toBeNull();
    link.reply = async () => ({ revision: 3, changed: [{}] });
    expect(await store.submitDialog(command, ['a'])).toBe(true);
    expect(get(store.dialog)).toBeNull();
    expect(sent().at(-1)).toMatchObject({ expected_revision: 2, command: 'move_items' });
  });

  it('says why when the board moved on, and sends one command for two OKs', async () => {
    store.openDialog('moveExact', { ids: ['a'] });
    link.reply = async () => {
      throw new CommandError({ code: 'revision_mismatch', message: 'x', current_revision: 5 });
    };
    const command = { command: 'move_items', ids: ['a'], dx: 1, dy: 0 } as const;
    await Promise.all([store.submitDialog(command, ['a']), store.submitDialog(command, ['a'])]);
    expect(link.commands).toHaveLength(1);
    expect(get(store.dialog)?.error).toMatch(/board changed.*revision 5/);
  });

  it('a_late_answer_leaves_a_dialog_opened_since_alone', async () => {
    let answer: (v: unknown) => void = () => {};
    link.reply = () => new Promise((resolve) => (answer = resolve));
    store.openDialog('removeUnusedPads');
    const done = vi.fn(() => store.closeDialog());
    const command = { command: 'remove_unused_pads', mode: 'restore' } as const;
    const sending = store.submitDialog(command, [], undefined, undefined, undefined, done);
    await expect.poll(() => link.commands.length).toBe(1);
    store.closeDialog();
    store.openDialog('moveExact', { ids: ['a'] });
    answer({ revision: 3, changed: [], skipped: [{ id: 'a', reason: 'no font' }] });
    expect(await sending).toBe(true);
    expect(done).not.toHaveBeenCalled();
    expect(get(store.dialog)?.name).toBe('moveExact');
    // What was left alone is still said.
    expect(get(store.notice)?.text).toBe('Some items were left unchanged: no font.');
  });

  it('escape_cancels_and_sends_nothing', () => {
    store.select(['a']);
    store.openDialog('moveExact', { ids: ['a'] });
    let oks = 0;
    const frame = { onok: () => void oks++, oncancel: () => store.closeDialog() };
    const { event, done } = key('Escape');
    dialogKey(event, frame);
    expect(done).toEqual({ prevented: true, stopped: true });
    expect(get(store.dialog)).toBeNull();
    expect(get(store.selection)).toEqual(['a']);
    expect(oks).toBe(0);
    expect(link.commands).toEqual([]);
  });

  it('takes Enter as OK, but leaves it to a button', () => {
    let oks = 0;
    const frame = { onok: () => void oks++, oncancel: () => {} };
    dialogKey(key('Enter', { target: { tagName: 'INPUT' } }).event, frame);
    const button = key('Enter', { target: { tagName: 'BUTTON' } });
    dialogKey(button.event, frame);
    expect(oks).toBe(1);
    expect(button.done).toEqual({ prevented: false, stopped: true });
  });

  it('takes_enter_in_a_box_of_several_lines_and_ok_on_ctrl_enter', () => {
    let oks = 0;
    const frame = { onok: () => void oks++, oncancel: () => {} };
    const target = { tagName: 'TEXTAREA' };
    for (const shiftKey of [false, true]) {
      const { event, done } = key('Enter', { target, shiftKey });
      dialogKey(event, frame);
      expect(done).toEqual({ prevented: false, stopped: true });
    }
    expect(oks).toBe(0);
    dialogKey(key('Enter', { target, ctrlKey: true }).event, frame);
    dialogKey(key('Enter', { target, metaKey: true }).event, frame);
    expect(oks).toBe(2);
  });

  it('does_not_rebase_a_dialog_cancelled_while_the_page_caught_up', async () => {
    store.openDialog('moveExact', { ids: ['a'] });
    const edit = store.startEdit();
    let refused = () => {};
    link.reply = () =>
      new Promise((_, reject) => {
        refused = () =>
          reject(new CommandError({ code: 'revision_mismatch', message: 'x', current_revision: 5 }));
      });
    const stale = vi.fn(() => '');
    const command = { command: 'move_items', ids: ['a'], dx: 1, dy: 0 } as const;
    const sending = store.submitDialog(command, ['a'], edit, stale);
    await vi.waitFor(() => expect(link.commands).toHaveLength(1));
    refused();
    await new Promise((r) => setTimeout(r, 0));
    store.closeDialog();
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 5, text: '', text_variables: {} });
    expect(await sending).toBe(false);
    expect(stale).not.toHaveBeenCalled();
    expect(get(store.notice)?.text).toMatch(/board changed.*revision 5/);
  });

  it('keeps the board keys off while a dialog is open', () => {
    store.select(['a']);
    store.openDialog('moveExact', { ids: ['a'] });
    for (const name of ['r', 'f', 'Delete', 'Escape', 'm']) handleKey(key(name).event, store);
    handleKey(key('z', { ctrlKey: true }).event, store);
    const save = key('s', { ctrlKey: true });
    handleKey(save.event, store);
    expect(save.done.prevented).toBe(true);
    expect(link.commands).toEqual([]);
    expect(get(store.selection)).toEqual(['a']);
  });
});

describe('opening', () => {
  it('opens Move Exactly on Shift+M with what Move takes, and Position Relative on Shift+P', async () => {
    store.select(['p', 'b2']);
    handleKey(key('M', { shiftKey: true }).event, store);
    expect(get(store.dialog)).toMatchObject({ name: 'moveExact', props: { ids: ['a', 'b2'] } });
    store.closeDialog();
    // The server moves a pad's footprint, and anchors on the pad, as KiCad does.
    handleKey(key('P', { shiftKey: true }).event, store);
    expect(get(store.dialog)).toMatchObject({ name: 'positionRelative', props: { ids: ['p', 'b2'] } });
  });

  it('opens nothing over a locked item or no selection', async () => {
    expect(await actions.moveExactly(store)).toBe(false);
    store.select(['a']);
    viewer.locked = ['a'];
    expect(await actions.moveExactly(store)).toBe(false);
    expect(await actions.positionRelative(store)).toBe(false);
    expect(get(store.dialog)).toBeNull();
    expect(get(store.notice)?.text).toBe(LOCKED);
  });

  it('closes on a change of board', () => {
    store.openDialog('moveExact', { ids: ['a'] });
    store.openBoard('other');
    expect(get(store.dialog)).toBeNull();
  });

  it('puts both entries in the context menu', () => {
    store.select(['a']);
    const labels = actions.contextMenu(store, false).map((e) => (e === 'separator' ? e : e.label));
    expect(labels).toContain('Move Exactly…');
    expect(labels).toContain('Position Relative To…');
  });
});

describe('Move Exactly', () => {
  it('move_exact_polar_mode_sends_the_cartesian_delta', () => {
    // KiCad's angles turn counter-clockwise on screen, so 90 degrees is up.
    expect(moveExactFields(form({ x: '10', y: '90', polar: true }), ['a'], null, false)).toEqual({
      command: 'move_items',
      ids: ['a'],
      dx: 0,
      dy: -10,
    });
    expect(moveExactFields(form({ x: '2', y: '30', polar: true }), ['a'], null, false)).toMatchObject({
      dx: 1.732051,
      dy: -1,
    });
  });

  // On screen, a delta's Y points down in the Y-down frame and up in the Y-up one.
  const upScreen = (dy: number, yUp: boolean) => (yUp ? dy : -dy);

  it.each([false, true])('takes 90 degrees as up on screen, with Y up %s', (yUp) => {
    const fields = moveExactFields(form({ x: '10', y: '90', polar: true }), ['a'], null, yUp);
    expect(fields).toMatchObject({ dx: 0 });
    expect(upScreen((fields as unknown as { dy: number }).dy, yUp)).toBe(10);
  });

  it.each([false, true])('keeps the screen direction across the polar switch, with Y up %s', (yUp) => {
    // Up and to the right on screen.
    const typed = form({ x: '3', y: yUp ? '4' : '-4' });
    const polar = toggle(typed, yUp);
    expect(polar).toMatchObject({ x: '5', y: '53.1301' });
    expect(toggle(polar, yUp)).toMatchObject({ x: typed.x, y: typed.y });
    // Typed as polar, then switched to X and Y.
    const cartesian = toggle({ ...polar, x: '10', y: '90' }, yUp);
    expect(cartesian).toMatchObject({ x: '0', y: yUp ? '10' : '-10' });
  });

  it('keeps the values across the polar switch', () => {
    const cartesian = form({ x: '3', y: '4' });
    const polar = toggle(cartesian, false);
    expect(polar).toMatchObject({ polar: true, x: '5', y: '-53.1301' });
    expect(toggle(polar, false)).toMatchObject({ polar: false, x: '3', y: '4' });
    expect(toggle({ ...polar, x: '10', y: '0' }, false)).toMatchObject({ x: '10', y: '0' });
  });

  it('refuses the polar switch while a field is refused, and keeps both as typed', () => {
    const typed = form({ x: '1+', y: '10 mils' });
    expect(togglePolar(typed, false)).toEqual({ error: '“1+” is not a number.' });
    expect(togglePolar({ ...typed, x: '1', y: 'r', polar: true }, false)).toEqual({
      error: '“r” is not a number.',
    });
    expect(toggle(form({ x: '0.3in', y: '0' }), false)).toMatchObject({ x: '7.62', y: '0' });
  });

  it('works the pair out again when Y up has changed since the last switch', () => {
    const polar = toggle(form({ x: '3', y: '4' }), false);
    const back = toggle(polar, false);
    // The same X and Y now point the other way on screen.
    expect(toggle(back, true)).toMatchObject({ x: '5', y: '53.1301' });
    // And the same angle gives the opposite Y.
    expect(toggle(polar, true)).toMatchObject({ x: '3', y: '-4' });
    expect(toggle(toggle(back, true), false)).toMatchObject({ x: '3', y: '-4' });
  });

  it('turns in one batch with the move, about what the choice says', () => {
    const turned = form({ x: '1', rotate: '45' });
    expect(moveExactFields(turned, ['a'], null, false)).toEqual({
      command: 'batch',
      commands: [
        { command: 'move_items', ids: ['a'], dx: 1, dy: 0 },
        { command: 'rotate_items', ids: ['a'], angle: 45, about: 'anchor' },
      ],
    });
    expect(moveExactFields(turned, ['a', 'b2'], null, false)).toMatchObject({
      commands: [{}, { command: 'rotate_items', about: undefined }],
    });
    expect(moveExactFields({ ...turned, anchor: 'user' }, ['a'], { x: 5, y: 6 }, false)).toMatchObject({
      frame: { origin: [5, 6], y_up: false },
      commands: [{}, { about: { x: 0, y: 0 } }],
    });
    expect(moveExactFields({ ...turned, anchor: 'aux' }, ['a'], null, false)).toMatchObject({
      frame: { origin: 'aux' },
    });
  });

  it('takes an empty field for zero and refuses what is no number', () => {
    expect(moveExactFields(form({ x: '', y: ' ' }), ['a'], null, false)).toMatchObject({ dx: 0, dy: 0 });
    expect(moveExactFields(form({ x: '1+' }), ['a'], null, false)).toEqual({
      error: '“1+” is not a number.',
    });
  });

  it('takes units and expressions, and an angle in the Y field once polar', () => {
    const typed = form({ x: '0.1in', y: '2*0.635', rotate: '90/2°' });
    expect(moveExactFields(typed, ['a'], null, false)).toMatchObject({
      commands: [{ dx: 2.54, dy: 1.27 }, { angle: 45 }],
    });
    const polar = form({ x: '10 mils', y: '90°', polar: true });
    expect(moveExactFields(polar, ['a'], null, false)).toMatchObject({ dx: 0, dy: -0.254 });
  });

  it('refuses a move off the board', () => {
    expect(isOffBoard(viewer, ['a'], form({ x: '1000' }), false)).toBe(false);
    expect(isOffBoard(viewer, ['a'], form({ x: '1510' }), false)).toBe(true);
  });

  it('move_exact_remembers_its_last_values_for_the_session', () => {
    expect(moveExactForm(store, false)).toMatchObject({ x: '0', y: '0', rotate: '0', polar: false, anchor: 'own' });
    rememberMoveExact(store, false, form({ x: '1.5', rotate: '90', polar: true, anchor: 'aux' }));
    store.openBoard('other');
    expect(moveExactForm(store, false)).toMatchObject({ x: '1.5', rotate: '90', polar: true, anchor: 'aux' });
    // KiCad keys what it keeps on whether several items are selected.
    expect(moveExactForm(store, true)).toMatchObject({ x: '0', rotate: '0' });
  });
});

describe('Position Relative', () => {
  it('starts polar from the grid origin, and names the reference in its command', () => {
    const start = positionForm(store);
    expect(start).toMatchObject({ polar: true, x: '0', y: '0', reference: { type: 'grid' } });
    const typed = { ...start, polar: false, x: '1', y: '2' };
    expect(positionFields(typed, ['a'], null, false)).toEqual({
      command: 'position_relative',
      ids: ['a'],
      reference: 'grid_origin',
      dx: 1,
      dy: 2,
    });
    const from = (reference: typeof start.reference) =>
      positionFields({ ...typed, reference }, ['a'], { x: 5, y: 6 }, false);
    expect(from({ type: 'local' })).toMatchObject({ reference: 'origin', frame: { origin: [5, 6] } });
    expect(from({ type: 'item', id: 'b2', title: 'Footprint U2' })).toMatchObject({ reference: 'b2' });
    expect(from({ type: 'point', x: 7, y: 8 })).toMatchObject({
      reference: 'origin',
      frame: { origin: [7, 8] },
    });
  });

  it('resets to the offset from the reference as it is now', () => {
    // The anchor is the top-left footprint, U1 at (10, 20).
    const base = { ...positionForm(store), reference: { type: 'item', id: 'b2', title: '' } as const };
    const cartesian = { ...base, polar: false };
    expect(resetOffset(store, ['b2'], cartesian, 'x', false)?.x).toBe('0');
    expect(resetOffset(store, ['a'], cartesian, 'x', false)?.x).toBe('-20');
    expect(resetOffset(store, ['a'], cartesian, 'y', false)?.y).toBe('-20');
    expect(resetOffset(store, ['a'], cartesian, 'y', true)?.y).toBe('20');
    expect(resetOffset(store, ['a'], base, 'x', false)?.x).toBe('28.284271');
    // The reference is down and to the right on screen, so the item is up and to the left.
    expect(resetOffset(store, ['a'], base, 'y', false)?.y).toBe('135');
    expect(resetOffset(store, ['a'], base, 'y', true)?.y).toBe('135');
  });

  it('keeps its values, and drops the reference with the board', () => {
    const reference = { type: 'item', id: 'b2', title: 'Footprint U2' } as const;
    const form = { ...positionForm(store), x: '3', reference };
    rememberPosition(store, form);
    expect(positionForm(store)).toMatchObject({ x: '3', reference });
    store.openBoard('other');
    expect(positionForm(store)).toMatchObject({ x: '3', reference: { type: 'grid' } });
    // The open dialog is remembered as it closes, after the board has changed.
    rememberPosition(store, form);
    expect(positionForm(store)).toMatchObject({ x: '3', reference: { type: 'grid' } });
  });

  it('picks the reference with a click, which selects nothing, and Esc only ends the pick', () => {
    const pointer = new PointerController(viewer, store);
    store.select(['b2']);
    store.openDialog('positionRelative', { ids: ['b2'] });
    const picked: string[] = [];
    store.startPick({ kind: 'item', message: '', done: (id) => picked.push(id) });
    pointer.down({ x: 0, y: 0, button: 0, space: false });
    expect(picked).toEqual(['a']);
    expect(get(store.picking)).toBeNull();
    expect(get(store.selection)).toEqual(['b2']);

    store.startPick({ kind: 'item', message: '', done: (id) => picked.push(id) });
    handleKey(key('r').event, store);
    handleKey(key('Escape').event, store);
    expect(get(store.picking)).toBeNull();
    expect(get(store.dialog)).not.toBeNull();
    expect(get(store.selection)).toEqual(['b2']);
    expect(link.commands).toEqual([]);
    pointer.dispose();
  });

  it('picks a point, snapped to an anchor', () => {
    const pointer = new PointerController(viewer, store);
    store.openDialog('positionRelative', { ids: ['a'] });
    viewer.anchor = { x: 7, y: 8, id: 't' };
    const picked: unknown[] = [];
    store.startPick({ kind: 'point', message: '', done: (p) => picked.push(p) });
    pointer.down({ x: 0, y: 0, button: 0, space: false });
    expect(picked).toEqual([{ x: 7, y: 8 }]);
    pointer.dispose();
  });
});
