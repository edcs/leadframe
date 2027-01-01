// SPDX-License-Identifier: GPL-3.0-or-later
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';

import * as actions from './actions';
import { BoardStore, SHOW_LIMIT_MS, type Mover } from './stores';
import { FakeLink, FakeViewer, MemoryStorage } from './testing';
import { CommandError } from './ws';

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  viewer = new FakeViewer();
  viewer.footprintList.push({ ...viewer.footprintList[0], id: 'b2', reference: 'U2' });
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
});

// A test that fails under fake timers would leave them to the next.
afterEach(() => vi.useRealTimers());

const settle = () => new Promise((r) => setTimeout(r, 0));
const sent = () => link.commands.map(({ board: _b, ...c }) => c);
const change = (revision: number) =>
  store.handleFrame({
    type: 'change_set',
    board: 'b',
    revision,
    origin: { kind: 'browser', client: 'me' },
    items: [],
  });
const refuse = (message: string) => {
  link.reply = async () => {
    throw new CommandError({ code: 'invalid_argument', message });
  };
};

describe('select all', () => {
  it('takes a box as wide as board coordinates reach', async () => {
    viewer.inBox = ['a', 't'];
    await actions.selectAll(store);
    const far = 2147.483648;
    expect(viewer.areas).toEqual([[-far, -far, far, far, false]]);
    expect(get(store.selection)).toEqual(['a', 't']);
  });
});

describe('refusals', () => {
  it('titles an item whose ID has regular expression characters', async () => {
    const id = 'a(+.*[$';
    viewer.footprintList.push({ ...viewer.footprintList[0], id, reference: 'U9' });
    refuse(`${id} is locked`);
    store.select([id]);
    await actions.rotateCcw(store);
    expect(get(store.notice)?.text).toBe('Footprint U9 is locked');
  });
});

describe('turns and flips', () => {
  it('turns a selected group as a whole', async () => {
    store.select(['g']);
    await actions.rotateCcw(store);
    expect(sent()).toMatchObject([{ command: 'rotate_items', ids: ['g'] }]);
  });

  it('rotate_sends_rotate_items_with_90_and_the_selection', async () => {
    store.select(['a', 't']);
    expect(await actions.rotateCcw(store)).toBe(true);
    expect(sent()).toEqual([
      { expected_revision: 2, command: 'rotate_items', ids: ['a', 't'], angle: 90 },
    ]);
  });

  it('turns the other way seen from the back, and turns a pad’s footprint', async () => {
    viewer.viewState.from_back = true;
    store.select(['p', 'a']);
    await actions.rotateCcw(store);
    expect(sent()).toMatchObject([{ ids: ['a'], angle: -90 }]);
  });

  it('two_quick_rs_turn_twice', async () => {
    store.select(['a']);
    let revision = 2;
    link.reply = async () => ({ revision: ++revision, changed: [{}] });
    const first = actions.rotateCcw(store);
    const second = actions.rotateCcw(store);
    await settle();
    change(3);
    await Promise.all([first, second]);
    expect(sent().map((c) => [c.command, c.expected_revision, c.angle])).toEqual([
      ['rotate_items', 2, 90],
      ['rotate_items', 3, 90],
    ]);
  });

  it('flips and mirrors, and says when a footprint can’t be mirrored', async () => {
    store.select(['a', 't']);
    await actions.flip(store);
    link.reply = async () => ({ revision: 2, changed: [{}], skipped: ['a'] });
    await actions.mirrorH(store);
    await actions.mirrorV(store);
    expect(sent().map((c) => [c.command, c.direction])).toEqual([
      ['flip_items', undefined],
      ['mirror_items', 'horizontal'],
      ['mirror_items', 'vertical'],
    ]);
    expect(get(store.notice)?.text).toMatch(/Footprints can’t be mirrored/);
  });

  it('with nothing selected, or during a move, sends nothing', async () => {
    const all = [
      actions.rotateCcw, actions.rotateCw, actions.flip, actions.mirrorH, actions.mirrorV,
      actions.deleteSelection, actions.duplicate, actions.duplicateIncrement, actions.toggleLock,
      actions.group, actions.ungroup, actions.align('top'), actions.distribute('vertical_gaps'),
      actions.swap,
    ];
    for (const action of all) expect(await action(store)).toBe(false);
    store.select(['a', 'b2', 't']);
    const turns: string[] = [];
    store.mover = {
      startMoveTool() {},
      moving: () => true,
      turn: (cw: boolean) => turns.push(`turn ${cw}`),
      flip: () => turns.push('flip'),
      escape: () => false,
      pointer: () => null,
      startPaste: () => false,
      startPlacing: () => false,
      placeTool: () => true,
      endPlacing() {},
    } satisfies Mover;
    for (const action of all) await action(store);
    expect(turns).toEqual(['turn false', 'turn true', 'flip']);
    expect(link.commands).toEqual([]);
  });
});

describe('lock', () => {
  it('toggle_lock_unlocks_when_any_item_is_locked_and_locks_otherwise', async () => {
    store.select(['a', 't']);
    viewer.locked = [];
    await actions.toggleLock(store);
    viewer.locked = ['t'];
    await actions.toggleLock(store);
    viewer.locked = ['a', 't'];
    await actions.toggleLock(store);
    expect(sent().map((c) => [c.command, c.ids, c.properties])).toEqual([
      ['set_properties', ['a', 't'], { Locked: true }],
      ['set_properties', ['a', 't'], { Locked: false }],
      ['set_properties', ['a', 't'], { Locked: false }],
    ]);
  });

  it('unlocking a footprint unlocks what it holds, as KiCad does', async () => {
    viewer.others.x = { kind: 'shape', owner: 'a' };
    store.select(['a', 't']);
    viewer.locked = ['a', 'x'];
    const describe = vi.spyOn(viewer, 'describe');
    await actions.toggleLock(store);
    // One replica call finds the locked children: none is described.
    expect(describe.mock.calls.map(([id]) => id)).not.toContain('x');
    // Locking leaves the children's own locks as they are.
    viewer.locked = [];
    await actions.toggleLock(store);
    expect(sent().map((c) => [c.command, c.ids, c.properties])).toEqual([
      ['set_properties', ['a', 't', 'x'], { Locked: false }],
      ['set_properties', ['a', 't'], { Locked: true }],
    ]);
  });

  it('leaves pads out, which KiCad doesn’t lock', async () => {
    store.select(['p']);
    expect(await actions.toggleLock(store)).toBe(false);
    expect(link.commands).toEqual([]);
  });
});

describe('delete', () => {
  it('delete_of_a_locked_item_says_why', async () => {
    store.select(['a']);
    refuse('a is locked, so it can’t be deleted; unlock it first, or give include_locked: true');
    expect(await actions.deleteSelection(store)).toBe(false);
    expect(sent()).toEqual([{ expected_revision: 2, command: 'delete_items', ids: ['a'] }]);
    expect(get(store.notice)?.text).toBe(
      'Footprint U1 is locked, so it can’t be deleted; unlock it first, or give include_locked: true',
    );
  });

  it('first selects the footprint of a selected pad, as KiCad’s Delete does', async () => {
    store.select(['p', 't']);
    expect(await actions.deleteSelection(store)).toBe(false);
    expect(get(store.selection)).toEqual(['a', 't']);
    expect(link.commands).toEqual([]);
    await actions.deleteSelection(store);
    expect(sent()).toMatchObject([{ command: 'delete_items', ids: ['a', 't'] }]);
  });

  it('refuses a locked pad rather than select its footprint', async () => {
    viewer.locked = ['p'];
    store.select(['p', 't']);
    refuse('p is locked, so it can’t be deleted');
    expect(await actions.deleteSelection(store)).toBe(false);
    expect(sent()).toMatchObject([{ command: 'delete_items', ids: ['p', 't'] }]);
    expect(get(store.selection)).toEqual(['p', 't']);
    expect(get(store.notice)?.text).toMatch(/is locked/);
  });

  it('takes a group’s members with it, through nested groups', async () => {
    viewer.others.h = { kind: 'group' };
    viewer.members = { g: ['a', 'h'], h: ['t'] };
    store.select(['g']);
    await actions.deleteSelection(store);
    expect(sent()).toMatchObject([{ command: 'delete_items', ids: ['a', 't', 'h', 'g'] }]);
  });
});

describe('duplicate', () => {
  const mover = (over: Partial<Mover> = {}): Mover => ({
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
  });

  it('selects the copies once they are on the board, and moves them', async () => {
    const started: string[][] = [];
    let cancel: (() => void) | undefined;
    store.mover = mover({
      startMoveTool: (onCancel) => {
        cancel = onCancel;
        started.push(get(store.selection));
      },
    });
    link.reply = async () => ({ revision: 3, added: ['t'] });
    store.select(['a']);
    const done = actions.duplicate(store);
    await settle();
    expect(started).toEqual([]);
    change(3);
    expect(await done).toBe(true);
    expect(started).toEqual([['t']]);
    // Abandoning the move takes the copies back, as KiCad reverts them.
    cancel!();
    await settle();
    expect(sent().at(-1)).toEqual({ expected_revision: 3, command: 'undo' });
  });

  it('waits for its own revision, however late the change set is', async () => {
    vi.useFakeTimers();
    let started = 0;
    store.mover = mover({ startMoveTool: () => void started++ });
    link.reply = async () => ({ revision: 4, added: ['t'] });
    store.select(['a']);
    const done = actions.duplicate(store);
    await vi.advanceTimersByTimeAsync(10_000);
    change(3);
    await vi.advanceTimersByTimeAsync(0);
    expect(get(store.selection)).toEqual(['a']);
    change(4);
    expect(await done).toBe(true);
    expect(get(store.selection)).toEqual(['t']);
    expect(started).toBe(1);
  });

  it('says so and moves nothing when the change set never arrives', async () => {
    vi.useFakeTimers();
    let started = 0;
    store.mover = mover({ startMoveTool: () => void started++ });
    link.reply = async () => ({ revision: 3, added: ['t'] });
    store.select(['a']);
    const done = actions.duplicate(store);
    await vi.advanceTimersByTimeAsync(SHOW_LIMIT_MS);
    await done;
    expect(started).toBe(0);
    expect(get(store.selection)).toEqual(['a']);
    expect(get(store.notice)?.text).toMatch(/hasn’t reached this page/);
  });

  it('gives up quietly when another board is opened meanwhile', async () => {
    let started = 0;
    store.mover = mover({ startMoveTool: () => void started++ });
    link.reply = async () => ({ revision: 3, added: ['t'] });
    store.select(['a']);
    const done = actions.duplicate(store);
    await settle();
    store.openBoard('c');
    await done;
    expect(started).toBe(0);
    expect(get(store.notice)).toBeNull();
  });

  it('leaves a selection made meanwhile alone, and moves nothing', async () => {
    let started = 0;
    store.mover = mover({ startMoveTool: () => void started++ });
    link.reply = async () => ({ revision: 3, added: ['t'] });
    store.select(['a']);
    const done = actions.duplicate(store);
    await settle();
    store.select(['b2']);
    change(3);
    expect(await done).toBe(true);
    expect(get(store.selection)).toEqual(['b2']);
    expect(started).toBe(0);
  });

  // The page shows revision 2: a restarted server can come back there, where the revision
  // store doesn't change at all, or lower.
  it.each([1, 2])(
    'stops waiting when the server restarts at revision %i before the change set comes',
    async (restart) => {
      vi.useFakeTimers();
      let started = 0;
      store.mover = mover({ startMoveTool: () => void started++ });
      link.reply = async () => ({ revision: 5, added: ['t'] });
      store.select(['a']);
      let finished = false;
      const done = actions.duplicate(store).then(() => (finished = true));
      await vi.advanceTimersByTimeAsync(0);
      // A restarted server's snapshot counts revisions again from wherever it starts.
      store.handleFrame({ type: 'snapshot', board: 'b', revision: restart, text: '', text_variables: {} });
      await vi.advanceTimersByTimeAsync(1_000);
      expect(finished).toBe(true);
      await done;
      expect(started).toBe(0);
      expect(get(store.notice)).toBeNull();
    },
  );

  it('moves nothing when the change set lacks the copies', async () => {
    let started = 0;
    store.mover = mover({ startMoveTool: () => void started++ });
    link.reply = async () => ({ revision: 3, added: ['nowhere'] });
    store.select(['a']);
    const done = actions.duplicate(store);
    await settle();
    change(3);
    await done;
    expect(started).toBe(0);
  });
});

describe('group', () => {
  it('groups two or more items and selects the group', async () => {
    store.select(['a']);
    expect(await actions.group(store)).toBe(false);
    link.reply = async () => ({ revision: 2, group: 'g', changed: [] });
    store.select(['a', 't']);
    await actions.group(store);
    expect(sent()).toMatchObject([{ command: 'group_items', ids: ['a', 't'] }]);
    expect(get(store.selection)).toEqual(['g']);
  });

  it('ungroups the groups selected and selects what they held', async () => {
    viewer.members = { g: ['a', 't'] };
    store.select(['g', 'v']);
    await actions.ungroup(store);
    // KiCad's Ungroup checks no locks.
    expect(sent()).toMatchObject([{ command: 'ungroup', ids: ['g'], include_locked: true }]);
    expect(get(store.selection)).toEqual(['a', 't']);
  });

  const cases = [
    { name: 'group', run: actions.group, from: ['a', 't'], to: ['g'] },
    { name: 'ungroup', run: actions.ungroup, from: ['g'], to: ['a', 't'] },
  ];

  it.each(cases)('$name selects once its own revision is shown', async ({ run, from, to }) => {
    vi.useFakeTimers();
    viewer.members = { g: ['a', 't'] };
    link.reply = async () => ({ revision: 4, group: 'g' });
    store.select(from);
    const done = run(store);
    await vi.advanceTimersByTimeAsync(10_000);
    change(3);
    await vi.advanceTimersByTimeAsync(0);
    expect(get(store.selection)).toEqual(from);
    change(4);
    expect(await done).toBe(true);
    expect(get(store.selection)).toEqual(to);
  });

  it.each(cases)('$name leaves a selection made meanwhile alone', async ({ run, from }) => {
    viewer.members = { g: ['a', 't'] };
    link.reply = async () => ({ revision: 3, group: 'g' });
    store.select(from);
    const done = run(store);
    await settle();
    store.select(['b2']);
    change(3);
    expect(await done).toBe(true);
    expect(get(store.selection)).toEqual(['b2']);
  });

  it.each(cases)('$name says so when the change set never arrives', async ({ run, from }) => {
    vi.useFakeTimers();
    viewer.members = { g: ['a', 't'] };
    link.reply = async () => ({ revision: 3, group: 'g' });
    store.select(from);
    const done = run(store);
    await vi.advanceTimersByTimeAsync(SHOW_LIMIT_MS);
    expect(await done).toBe(true);
    expect(get(store.selection)).toEqual(from);
    expect(get(store.notice)?.text).toMatch(/hasn’t reached this page/);
  });
});

describe('arranging', () => {
  it('align_needs_two_items', async () => {
    store.select(['a']);
    expect(await actions.align('top')(store)).toBe(false);
    store.select(['a', 'b2']);
    expect(await actions.align('top')(store)).toBe(true);
    expect(sent()).toEqual([
      { expected_revision: 2, command: 'align_items', ids: ['a', 'b2'], to: 'top' },
    ]);
  });

  it('aligns a selection that holds a locked item, which KiCad lines the others up with', async () => {
    store.select(['a', 'b2']);
    viewer.locked = ['b2'];
    expect(await actions.align('left')(store)).toBe(true);
    expect(sent()).toEqual([
      { expected_revision: 2, command: 'align_items', ids: ['a', 'b2'], to: 'left' },
    ]);
  });

  it('leaves tracks out of a swap before the lock is asked about, as KiCad’s Swap does', async () => {
    store.select(['a', 't']);
    expect(await actions.swap(store)).toBe(false);
    store.select(['a', 't', 'b2']);
    await actions.swap(store);
    expect(sent()).toMatchObject([{ command: 'swap_positions', ids: ['a', 'b2'] }]);
  });

  it('sends a field as it is and shows the refusal', async () => {
    viewer.others.r = { kind: 'field', owner: 'a' };
    store.select(['r']);
    for (const run of [actions.flip, actions.rotateCcw, actions.mirrorH]) {
      refuse('r moves with its footprint');
      expect(await run(store)).toBe(false);
      expect(get(store.notice)?.text).toMatch(/moves with its footprint/);
    }
    expect(sent().map((c) => c.ids)).toEqual([['r'], ['r'], ['r']]);
  });

  it('distributes pads as they are, which the server refuses', async () => {
    store.select(['p', 'b2', 't']);
    refuse('p moves with its footprint');
    expect(await actions.distribute('horizontal_gaps')(store)).toBe(false);
    expect(sent()).toMatchObject([{ command: 'distribute_items', ids: ['p', 'b2', 't'] }]);
    expect(get(store.notice)?.text).toMatch(/moves with its footprint/);
  });

  it('distributes three or more, and swaps two or more', async () => {
    store.select(['a', 'b2']);
    expect(await actions.distribute('horizontal_gaps')(store)).toBe(false);
    await actions.swap(store);
    store.select(['a', 'b2', 't']);
    await actions.distribute('horizontal_gaps')(store);
    expect(sent().map((c) => [c.command, c.ids, c.by])).toEqual([
      ['swap_positions', ['a', 'b2'], undefined],
      ['distribute_items', ['a', 'b2', 't'], 'horizontal_gaps'],
    ]);
  });
});

describe('cut', () => {
  it('copies, then deletes in a second command', async () => {
    link.reply = async () => ({ text: '(kicad_pcb)', revision: 8, changed: [] });
    store.select(['a']);
    expect(await actions.cut(store)).toBe(true);
    expect(link.commands.map((c) => c.command)).toEqual(['copy_items', 'delete_items']);
  });

  it('copy says so, as KiCad does', async () => {
    let system = '';
    vi.stubGlobal('navigator', {
      clipboard: { writeText: async (text: string) => void (system = text) },
    });
    link.reply = async () => ({ text: '(kicad_pcb)' });
    store.select(['a']);
    expect(await actions.copy(store)).toBe(true);
    expect(system).toBe('(kicad_pcb)');
    expect(get(store.notice)?.text).toBe('Selection copied');
    vi.unstubAllGlobals();
  });

  it('leaves a locked selection on the board and the clipboard alone', async () => {
    viewer.locked = ['a'];
    store.select(['a']);
    expect(await actions.cut(store)).toBe(false);
    expect(link.commands).toEqual([]);
    expect(get(store.notice)?.text).toBe('Selection contains locked items.');
  });
});

describe('menu entries', () => {
  const labels = (entries: actions.MenuEntry[]) =>
    entries.flatMap((e) => (e === 'separator' ? [] : [e.label]));

  it('lists the Edit menu with its keys, greying what can’t run', () => {
    const edit = actions.editMenu(store, false);
    expect(edit.flatMap((e) => (e === 'separator' ? [] : [[e.label, e.key, e.enabled]]))).toEqual([
      ['Undo', 'Ctrl+Z', true],
      ['Redo', 'Ctrl+Shift+Z', true],
      ['Cut', 'Ctrl+X', false],
      ['Copy', 'Ctrl+C', false],
      ['Paste', 'Ctrl+V', true],
      ['Paste Special…', 'Ctrl+Shift+V', true],
      ['Delete', 'Del', false],
      ['Duplicate', 'Ctrl+D', false],
      ['Select All', 'Ctrl+A', true],
      ['Unselect All', 'Ctrl+Shift+A', false],
      ['Edit Track & Via Properties…', undefined, true],
      ['Edit Text & Graphics Properties…', undefined, true],
      ['Change Footprints…', undefined, true],
      ['Properties…', 'E', false],
    ]);
  });

  it('offers in the context menu only what applies to the selection', () => {
    store.select(['a']);
    const one = labels(actions.contextMenu(store, false));
    expect(one).toContain('Rotate Counterclockwise');
    expect(one).toContain('Update Footprint…');
    expect(one).toContain('Change Footprint…');
    expect(one).not.toContain('Align to Top');
    expect(one).not.toContain('Ungroup');
    store.select(['a', 'b2']);
    const two = labels(actions.contextMenu(store, false));
    expect(two).toContain('Align to Top');
    expect(two).toContain('Swap');
    expect(two).not.toContain('Distribute Vertically by Centers');
    const entries = actions.contextMenu(store, false);
    expect(entries[0]).not.toBe('separator');
    expect(entries.at(-1)).not.toBe('separator');
  });
});
