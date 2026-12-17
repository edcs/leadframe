// SPDX-License-Identifier: GPL-3.0-or-later
import { readFileSync } from 'node:fs';
import { get } from 'svelte/store';
import { beforeAll, beforeEach, describe, expect, it } from 'vitest';

import init, { Viewer } from './wasm/lf_wasm.js';
import { BoardStore } from './stores';
import { FakeSocket, MemoryStorage } from './testing';
import { LiveConnection } from './ws';

const DIR = new URL('./wasm/', import.meta.url);
const BOARD = new URL(
  '../../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb',
  import.meta.url,
);

let text: string;
let viewer: Viewer;
let socket: FakeSocket;
let conn: LiveConnection;
let store: BoardStore;

function firstBlock(): string {
  return /^\t\(footprint [\s\S]*?^\t\)$/m.exec(text)![0];
}

function footprintX(id: string): number {
  return (viewer.footprints() as { id: string; x: number }[]).find((f) => f.id === id)!.x;
}

/** The change set the server sends after moving the first footprint to `x`. */
function moveFrame(revision: number, x: number, origin: object) {
  const block = firstBlock();
  const id = /^\t\t\(uuid "([^"]+)"\)$/m.exec(block)![1];
  const sexpr = block.replace(
    /^\t\t\(at [-\d.]+ ([-\d.]+)( [-\d.]+)?\)$/m,
    (_, y: string, a?: string) => `\t\t(at ${x} ${y}${a ?? ''})`,
  );
  return {
    type: 'change_set',
    board: 'b.kicad_pcb',
    revision,
    origin,
    items: [{ id, deleted: false, sexpr }],
    id,
  };
}

beforeAll(async () => {
  await init({ module_or_path: readFileSync(new URL('lf_wasm_bg.wasm', DIR)) });
  text = readFileSync(BOARD, 'utf8');
});

beforeEach(() => {
  viewer = Viewer.headless(800, 600);
  socket = new FakeSocket();
  conn = new LiveConnection({ url: 'ws://x/ws', open: () => socket });
  store = new BoardStore({ viewer, link: conn, storage: new MemoryStorage() });
  conn.onFrame = (frame) => store.handleFrame(frame);
  conn.connect();
  socket.onopen?.({});
  socket.push({ type: 'snapshot', board: 'b.kicad_pcb', revision: 3, text, text_variables: {} });
});

describe('the live connection and the store', () => {
  it('a change_set updates the revision and the origin in the store', () => {
    expect(get(store.revision)).toBe(3);
    const { id, ...frame } = moveFrame(4, 123.5, { kind: 'agent', client: 'claude' });
    socket.push(frame);
    expect(get(store.revision)).toBe(4);
    expect(get(store.originLabel)).toBe('agent claude');
    expect(footprintX(id)).toBe(123.5);
  });

  it('a browser origin reads as browser', () => {
    const { id: _id, ...frame } = moveFrame(4, 50, { kind: 'browser', client: 'ws-1' });
    socket.push(frame);
    expect(get(store.originLabel)).toBe('browser');
  });

  it('ignores a change_set that is not newer than the store', () => {
    const first = moveFrame(4, 60, { kind: 'agent', client: 'claude' });
    const { id, ...fresh } = first;
    socket.push(fresh);
    const { id: _a, ...old } = moveFrame(4, 70, { kind: 'agent', client: 'other' });
    const { id: _b, ...older } = moveFrame(2, 80, { kind: 'browser', client: 'x' });
    socket.push(old);
    socket.push(older);
    expect(get(store.revision)).toBe(4);
    expect(get(store.originLabel)).toBe('agent claude');
    expect(footprintX(id)).toBe(60);
  });

  it('subscribes again when the viewer goes stale', () => {
    const calls: string[] = [];
    socket.sent.length = 0;
    // A change set whose text can't be read leaves the replica stale.
    socket.push({
      type: 'change_set',
      board: 'b.kicad_pcb',
      revision: 9,
      origin: { kind: 'server' },
      items: [{ id: 'zzz', deleted: false, sexpr: '(not a footprint' }],
    });
    calls.push(...socket.sent.map((f) => (f as { type: string }).type));
    expect(calls).toContain('subscribe');
  });
});
