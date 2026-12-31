// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { rotateCcw } from './actions';
import { handleKey } from './keys';
import { staleFillsStatus } from './selection';
import { BoardStore } from './stores';
import { FakeLink, FakeViewer, MemoryStorage } from './testing';

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  viewer = new FakeViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
});

const set = (revision: number, board = 'x.kicad_pcb') => ({
  type: 'change_set' as const,
  board,
  revision,
  origin: { kind: 'agent' as const, client: 'claude' },
  items: [],
});
const settle = () => new Promise((r) => setTimeout(r, 0));
const snap = (board: string, revision: number) => ({
  type: 'snapshot' as const,
  board,
  revision,
  text: '',
  text_variables: {},
});

describe('a snapshot', () => {
  it('hands the viewer the project’s net settings as JSON', () => {
    store.openBoard('x.kicad_pcb');
    const net_settings = { classes: [], netclass_patterns: [{ netclass: 'POWER', pattern: 'GND' }] };
    store.handleFrame({ ...snap('x.kicad_pcb', 1), net_settings });
    expect(JSON.parse(viewer.loaded[0].netSettings)).toEqual(net_settings);
  });

  it('sends an empty object when the snapshot has none', () => {
    store.openBoard('x.kicad_pcb');
    store.handleFrame(snap('x.kicad_pcb', 1));
    expect(viewer.loaded[0].netSettings).toBe('{}');
  });

  it('hands the viewer the server’s nets in its order, as JSON', () => {
    store.openBoard('x.kicad_pcb');
    store.handleFrame({ ...snap('x.kicad_pcb', 1), nets: ['GND', '/B', '/A'] });
    expect(JSON.parse(viewer.loaded[0].nets)).toEqual(['GND', '/B', '/A']);
  });

  it('sends no nets when an older server sends none, so the text’s order stands', () => {
    store.openBoard('x.kicad_pcb');
    store.handleFrame(snap('x.kicad_pcb', 1));
    expect(viewer.loaded[0].nets).toBe('');
  });
});

describe('the stale fill note', () => {
  it('the_status_note_counts_stale_fills', () => {
    expect(staleFillsStatus(1)).toBe('1 zone fill is out of date');
    expect(staleFillsStatus(2)).toBe('2 zone fills are out of date');
    store.openBoard('x.kicad_pcb');
    store.handleFrame({ ...snap('x.kicad_pcb', 1), stale_fills: ['a'] });
    expect(get(store.staleFills)).toEqual(['a']);
    expect(viewer.staleFills).toBe('["a"]');
    store.handleFrame({ ...set(2), stale_fills: ['a', 't'] });
    expect(get(store.staleFills)).toEqual(['a', 't']);
    store.selectStaleFills();
    expect(get(store.selection)).toEqual(['a', 't']);
    store.handleFrame({ ...set(3), stale_fills: [] });
    expect(get(store.staleFills)).toEqual([]);
  });

  it('keeps the list of the revision it has when a change set is old or refused', () => {
    store.handleFrame({ ...snap('x.kicad_pcb', 4), stale_fills: ['a'] });
    store.handleFrame({ ...set(4), stale_fills: [] });
    viewer.throwOnApply = true;
    store.handleFrame({ ...set(5), stale_fills: [] });
    expect(get(store.staleFills)).toEqual(['a']);
  });

  it('is empty for another board, and from a server that sends no list', () => {
    store.openBoard('x.kicad_pcb');
    store.handleFrame({ ...snap('x.kicad_pcb', 1), stale_fills: ['a'] });
    store.openBoard('y.kicad_pcb');
    expect(get(store.staleFills)).toEqual([]);
    store.handleFrame(snap('y.kicad_pcb', 1));
    expect(get(store.staleFills)).toEqual([]);
  });
});

describe('choosing a board', () => {
  it('takes the server’s name for a board opened by an alias', () => {
    store.openBoard('./x.kicad_pcb');
    store.handleFrame({ type: 'snapshot', board: 'x.kicad_pcb', revision: 1, text: '', text_variables: {} });
    expect(viewer.loaded).toHaveLength(1);
    expect(get(store.board)).toBe('x.kicad_pcb');
    store.handleFrame(set(2));
    expect(get(store.revision)).toBe(2);
    // From here on, frames for another board are not ours.
    store.handleFrame(set(3, 'other.kicad_pcb'));
    expect(get(store.revision)).toBe(2);
  });

  it('shows an error with no command id as a notice that stays', () => {
    store.openBoard('nope.kicad_pcb');
    store.handleFrame({
      type: 'error',
      id: null,
      error: { code: 'not_found', message: 'no board nope.kicad_pcb' },
    });
    expect(get(store.notice)).toEqual({ text: 'no board nope.kicad_pcb', sticky: true });
  });

  it('ignores the old board’s snapshot while the new one is coming', () => {
    store.openBoard('a.kicad_pcb');
    store.handleFrame(snap('a.kicad_pcb', 5));
    store.openBoard('./sub/b.kicad_pcb');
    // A lagging client of the old board is resynced with a snapshot of it.
    store.handleFrame(snap('a.kicad_pcb', 6));
    expect(get(store.board)).toBe('./sub/b.kicad_pcb');
    expect(viewer.loaded).toHaveLength(1);
    store.handleFrame(snap('sub/b.kicad_pcb', 1));
    expect(get(store.board)).toBe('sub/b.kicad_pcb');
    expect(viewer.loaded).toHaveLength(2);
  });

  it('adopts a board opened again after switching away from it', () => {
    store.openBoard('a.kicad_pcb');
    store.handleFrame(snap('a.kicad_pcb', 5));
    store.openBoard('b.kicad_pcb');
    store.handleFrame(snap('b.kicad_pcb', 1));
    store.openBoard('a.kicad_pcb');
    store.handleFrame(snap('a.kicad_pcb', 5));
    expect(get(store.board)).toBe('a.kicad_pcb');
    expect(viewer.loaded).toHaveLength(3);
  });
});

describe('the revision commands expect', () => {
  it('follows a snapshot lower than an announced revision (a server restart)', async () => {
    store.handleFrame(snap('x.kicad_pcb', 7));
    link.reply = async () => ({ revision: 8, changed: [{}] });
    await store.moveSelection(1, 2, 7, ['a']);
    expect(store.expectedRevision()).toBe(8);
    // The server restarted: its snapshot starts again at revision 0.
    store.handleFrame(snap('x.kicad_pcb', 0));
    expect(store.expectedRevision()).toBe(0);
  });

  it('ignores a result that arrives after the board changed', async () => {
    store.openBoard('a.kicad_pcb');
    store.handleFrame(snap('a.kicad_pcb', 0));
    let finish: (v: unknown) => void = () => {};
    link.reply = () => new Promise((r) => (finish = r));
    const sent = store.moveSelection(1, 2, 0, ['a']);
    store.openBoard('b.kicad_pcb');
    store.handleFrame(snap('b.kicad_pcb', 0));
    finish({ revision: 9, changed: [{}] });
    await sent;
    expect(store.expectedRevision()).toBe(0);
  });

  it('ignores the result of a command queued before the board changed', async () => {
    store.openBoard('a.kicad_pcb');
    store.handleFrame(snap('a.kicad_pcb', 0));
    let finish: (v: unknown) => void = () => {};
    link.reply = () => new Promise((r) => (finish = r));
    // The first command holds the queue; the second waits behind it.
    const first = store.moveSelection(1, 2, undefined, ['a']);
    const second = store.moveSelection(3, 4, undefined, ['a']);
    await settle();
    const refused = expect(second).rejects.toThrow('board changed');
    // `fail` shows the message alone, with no "Error:" prefix.
    second.catch((e) => store.fail(e));
    store.openBoard('b.kicad_pcb');
    store.handleFrame(snap('b.kicad_pcb', 0));
    link.reply = async () => ({ revision: 9, changed: [{}] });
    finish({ revision: 5, changed: [{}] });
    await first;
    await refused;
    expect(get(store.notice)?.text).toBe('The board changed before the command was sent.');
    // Only the first command reached the link; the queued one was never sent to board b.
    expect(link.commands).toHaveLength(1);
    expect(link.commands[0].board).toBe('a.kicad_pcb');
    expect(store.expectedRevision()).toBe(0);
  });

  it('starts again for another board', async () => {
    store.handleFrame(snap('x.kicad_pcb', 7));
    link.reply = async () => ({ revision: 8, changed: [{}] });
    await store.moveSelection(1, 2, 7, ['a']);
    store.openBoard('y.kicad_pcb');
    expect(store.expectedRevision()).toBe(0);
    store.handleFrame(snap('y.kicad_pcb', 2));
    expect(store.expectedRevision()).toBe(2);
  });
});

describe('the revisions this client made', () => {
  /** The server: each command is one revision more than the last. */
  const server = (from: number) => {
    let rev = from;
    link.reply = async () => ({ revision: ++rev, changed: [{}] });
  };
  const own = () => (store as unknown as { own: Map<number, number> }).own;

  it('keeps none that no drag can still ask about', async () => {
    store.handleFrame(snap('x.kicad_pcb', 7));
    server(7);
    for (let r = 7; r < 17; r++) await store.moveSelection(1, 2, r, ['a']);
    expect(store.expectedRevision()).toBe(17);
    expect(own().size).toBe(0);
  });

  it('keeps those after a pressed drag’s revision until its drop walks them', async () => {
    store.handleFrame(snap('x.kicad_pcb', 7));
    server(7);
    const pressed = store.pressRevision();
    for (let r = 7; r < 10; r++) await store.moveSelection(1, 2, r, ['a']);
    expect(await store.revisionAfterOwn(pressed)).toBe(10);
    // Once the drop has walked them, the next command drops them.
    await store.moveSelection(1, 2, 10, ['a']);
    expect(own().size).toBe(0);
  });
});

describe('a stale viewer', () => {
  it('asks for a fresh snapshot once per episode', () => {
    store.handleFrame({ type: 'snapshot', board: 'x.kicad_pcb', revision: 1, text: '', text_variables: {} });
    viewer.stale = true;
    store.handleFrame(set(2));
    store.handleFrame(set(3));
    expect(link.subscribed).toEqual(['x.kicad_pcb']);
    // A snapshot ends the episode; a later one is a new episode.
    viewer.stale = false;
    store.handleFrame({ type: 'snapshot', board: 'x.kicad_pcb', revision: 3, text: '', text_variables: {} });
    viewer.stale = true;
    store.handleFrame(set(4));
    expect(link.subscribed).toEqual(['x.kicad_pcb', 'x.kicad_pcb']);
  });

  it('asks again after the request failed with an error frame', () => {
    store.handleFrame(snap('x.kicad_pcb', 1));
    viewer.stale = true;
    store.handleFrame(set(2));
    store.handleFrame({ type: 'error', id: null, error: { code: 'not_found', message: 'gone' } });
    store.handleFrame(set(3));
    expect(link.subscribed).toEqual(['x.kicad_pcb', 'x.kicad_pcb']);
  });

  it('asks again after the request couldn’t be sent', () => {
    store.handleFrame(snap('x.kicad_pcb', 1));
    viewer.stale = true;
    link.connected = false;
    store.handleFrame(set(2));
    link.connected = true;
    store.handleFrame(set(3));
    expect(link.subscribed).toEqual(['x.kicad_pcb', 'x.kicad_pcb']);
  });

  it('takes nothing from a change set the viewer threw on, and asks for a snapshot', () => {
    store.handleFrame(snap('x.kicad_pcb', 1));
    viewer.throwOnApply = true;
    store.handleFrame(set(2));
    expect(get(store.revision)).toBe(1);
    expect(get(store.origin)).toBeNull();
    expect(link.subscribed).toEqual(['x.kicad_pcb']);
  });
});

describe('conditional commands', () => {
  it('wait for the change a result announced, so two rotations both apply', async () => {
    store.handleFrame({ type: 'snapshot', board: 'x.kicad_pcb', revision: 2, text: '', text_variables: {} });
    store.select(['a']);
    link.reply = async (envelope) => ({ revision: envelope.expected_revision === 2 ? 3 : 4, changed: [{}] });
    const first = rotateCcw(store);
    const second = rotateCcw(store);
    await settle();
    // The second waits for the first one's change set.
    expect(link.commands.map((c) => c.expected_revision)).toEqual([2]);
    store.handleFrame(set(3));
    await Promise.all([first, second]);
    expect(link.commands.map((c) => c.expected_revision)).toEqual([2, 3]);
  });

  describe('with a slow server', () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    // Each result comes 600 ms after its command, past the wait for a change set, and no
    // change set comes at all.
    const slow = () => {
      link.reply = (envelope) =>
        new Promise((done) =>
          setTimeout(() => done({ revision: Number(envelope.expected_revision) + 1, changed: [{}] }), 600),
        );
    };

    it('turns twice for two quick presses', async () => {
      store.handleFrame({ type: 'snapshot', board: 'x.kicad_pcb', revision: 2, text: '', text_variables: {} });
      store.select(['a']);
      slow();
      const first = rotateCcw(store);
      const second = rotateCcw(store);
      await vi.advanceTimersByTimeAsync(5000);
      await Promise.all([first, second]);
      expect(link.commands.map((c) => [c.expected_revision, c.angle])).toEqual([
        [2, 90],
        [3, 90],
      ]);
    });
  });

  it('gives up waiting after a short time and uses the announced revision', async () => {
    store.handleFrame({ type: 'snapshot', board: 'x.kicad_pcb', revision: 2, text: '', text_variables: {} });
    store.select(['a']);
    link.reply = async () => ({ revision: 3, changed: [{}] });
    await rotateCcw(store);
    await rotateCcw(store);
    expect(link.commands.map((c) => c.expected_revision)).toEqual([2, 3]);
  });
});

describe('search', () => {
  beforeEach(() => {
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 0, text: '', text_variables: {} });
  });

  it('finds footprints and texts through find, and nets by name', () => {
    const none = store.search('  ');
    expect(none).toEqual({ nets: [], items: [], truncated: false });
    const r = store.search('u1');
    expect(r.items).toEqual([{ id: 'a', kind: 'footprint', title: 'Footprint U1', note: 'x' }]);
    expect(viewer.queries.at(-1)).toEqual({
      text: 'u1',
      kinds: ['footprint', 'text', 'text_box'],
      limit: 100,
    });
    expect(store.search('gnd').nets.map((n) => n.name)).toEqual(['GND']);
    expect(store.search('hello').items.map((i) => i.title)).toEqual(['Text Hello board']);
  });

  it('lists the board\'s nets once the snapshot is in', () => {
    expect(get(store.nets).map((n) => n.name)).toEqual(['GND', 'VCC']);
  });
});

describe('a selection of many items', () => {
  beforeEach(() => {
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 0, text: '', text_variables: {} });
  });

  it('a_change_set_drops_deleted_items_from_the_selection_and_keeps_the_rest', () => {
    store.select(['a', 't', 'p']);
    expect(get(store.selectionSummary)).toEqual({ count: 3, length: 1 });
    delete viewer.others.t;
    store.handleFrame(set(1, 'b'));
    expect(get(store.selection)).toEqual(['a', 'p']);
    expect(get(store.selectionSummary)).toEqual({ count: 2, length: 0 });
    expect(viewer.selected).toEqual(['a', 'p']);
    // Down to one, it is described as one again.
    delete viewer.others.p;
    store.handleFrame(set(2, 'b'));
    expect(get(store.selection)).toEqual(['a']);
    expect(get(store.selectionSummary)).toBeNull();
    expect(get(store.detail)?.id).toBe('a');
  });

  it('escape_clears_the_whole_selection', () => {
    store.select(['a', 't']);
    const key = { key: 'Escape', ctrlKey: false, metaKey: false, shiftKey: false, target: null, preventDefault() {} };
    expect(handleKey(key, store)).toBe(true);
    expect(get(store.selection)).toEqual([]);
    expect(get(store.selectionSummary)).toBeNull();
    expect(viewer.selected).toEqual([]);
  });
});

describe('a change set that renames a net', () => {
  const net = (name: string) => ({ name, pads: 2, unconnected: 0 }) as never;

  it('keeps_it_highlighted_hidden_and_open_under_its_new_name', () => {
    viewer.netList = [net('A'), net('B')];
    store.openBoard('x.kicad_pcb');
    store.handleFrame(snap('x.kicad_pcb', 1));
    store.setHighlight({ net: 'A' });
    store.toggleNetHidden('A');
    store.openNet.set('A');

    viewer.netList = [net('C'), net('B')];
    store.handleFrame({ ...set(2), nets_renamed: [['A', 'C']] });
    expect(get(store.nets).map((n) => n.name)).toEqual(['C', 'B']);
    expect(get(store.highlight)).toEqual({ net: 'C' });
    expect([...get(store.hiddenNets)]).toEqual(['C']);
    expect(get(store.openNet)).toBe('C');
  });
});
