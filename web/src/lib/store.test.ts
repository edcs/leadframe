// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import { BoardStore } from './stores';
import { FakeLink, FakeViewer } from './testing';

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  viewer = new FakeViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link });
});

const set = (revision: number, board = 'x.kicad_pcb') => ({
  type: 'change_set' as const,
  board,
  revision,
  origin: { kind: 'agent' as const, client: 'claude' },
  items: [],
});
const settle = () => new Promise((r) => setTimeout(r, 0));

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
});

describe('conditional commands', () => {
  it('wait for the change a result announced, so two rotations both apply', async () => {
    store.handleFrame({ type: 'snapshot', board: 'x.kicad_pcb', revision: 2, text: '', text_variables: {} });
    store.select('a');
    link.reply = async (envelope) => ({ revision: envelope.expected_revision === 2 ? 3 : 4, changed: [{}] });
    const first = store.rotateSelected();
    const second = store.rotateSelected();
    await settle();
    // The second waits for the first one's change set.
    expect(link.commands.map((c) => c.expected_revision)).toEqual([2]);
    store.handleFrame(set(3));
    await Promise.all([first, second]);
    expect(link.commands.map((c) => c.expected_revision)).toEqual([2, 3]);
  });

  it('gives up waiting after a short time and uses the announced revision', async () => {
    store.handleFrame({ type: 'snapshot', board: 'x.kicad_pcb', revision: 2, text: '', text_variables: {} });
    store.select('a');
    link.reply = async () => ({ revision: 3, changed: [{}] });
    await store.rotateSelected();
    await store.rotateSelected();
    expect(link.commands.map((c) => c.expected_revision)).toEqual([2, 3]);
  });
});
