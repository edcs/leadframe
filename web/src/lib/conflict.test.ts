// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import { BoardStore } from './stores';
import { CommandError } from './ws';
import { FakeLink, FakeViewer, MemoryStorage } from './testing';

let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  link = new FakeLink();
  store = new BoardStore({ viewer: new FakeViewer(), link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
  store.handleFrame({ type: 'conflict', board: 'b' });
});

const settle = () => new Promise((r) => setTimeout(r, 0));

describe('the conflict banner', () => {
  it('shows on a conflict frame', () => {
    expect(get(store.conflict)).toBe(true);
  });

  it('Reload sends the reload frame', () => {
    store.reload();
    expect(link.reloaded).toEqual(['b']);
  });

  it('Keep mine and save sends save with force', async () => {
    await store.save(true);
    expect(link.commands).toEqual([{ board: 'b', command: 'save', force: true }]);
  });

  it('a snapshot or board_reloaded clears the banner', () => {
    store.handleFrame({
      type: 'board_reloaded',
      board: 'b',
      revision: 3,
      lossless_save: true,
      warnings: [],
    });
    expect(get(store.conflict)).toBe(false);
  });

  it('shows save_conflict and lossy_save errors plainly and keeps them', async () => {
    link.reply = async () => {
      throw new CommandError({ code: 'save_conflict', message: 'the file changed on disk' });
    };
    await store.save(false);
    expect(get(store.notice)).toMatchObject({ sticky: true });
    expect(get(store.notice)?.text).toContain('the file changed on disk');
    link.reply = async () => {
      throw new CommandError({ code: 'lossy_save', message: 'would lose data' });
    };
    await store.save(true);
    await settle();
    expect(get(store.notice)?.text).toContain('would lose data');
  });
});
