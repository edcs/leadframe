// SPDX-License-Identifier: GPL-3.0-or-later
// Times the server's side of the commands the browser's edits send, without a browser, on a
// running `leadframe serve` (LEADFRAME_URL, default http://127.0.0.1:4310):
//
// - `copy_items` and `paste` over MCP, of the fixed set `paste-set.mjs` picks, each paste undone
//   before the next;
// - `paste` of the same text over the live connection (`/ws`), as the browser sends it, from
//   the command leaving to the change set arriving, each undone too;
// - `move_footprint` over MCP for MOVED small footprints (as `paste-set.mjs` takes them), ROUNDS
//   moves of each.
//
// The moves change the board, so run it on a scratch copy.
//
//   node web/scripts/browser/server-perf.mjs --board vcu118.kicad_pcb
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';

import { flags, URL_BASE } from './lib.mjs';
import { described, pasteSet, SMALL } from './paste-set.mjs';

const f = flags();
const board = f.board ?? 'vcu118.kicad_pcb';
const RUNS = 5;
const MOVED = 20;
const ROUNDS = 3;

const q = (a, p) => [...a].sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];
const stat = (a) => ({ median: q(a, 0.5), p95: q(a, 0.95), samples: a.length });

const client = new Client({ name: 'server-perf', version: '1.0.0' });
await client.connect(new StreamableHTTPClientTransport(new URL(`${URL_BASE}/mcp`)));
const call = async (name, args) => {
  const r = await client.callTool({ name, arguments: args });
  if (r.isError) throw new Error(`${name}: ${JSON.stringify(r.content).slice(0, 300)}`);
  return r.structuredContent;
};
const timed = async (name, args) => {
  const t = performance.now();
  const result = await call(name, args);
  return [performance.now() - t, result];
};

try {
  await call('open_board', { path: board });
  const footprints = (await call('list_footprints', { board })).footprints;
  const copper = (await call('find_items', { board, kinds: ['track', 'via'], limit: 10000 })).items;
  const set = pasteSet(footprints, copper);

  const copies = [];
  let text = '';
  for (let i = 0; i < RUNS; i++) {
    const [ms, r] = await timed('clipboard', { action: 'copy_items', board, ids: set.ids, ...set.middle });
    copies.push(ms);
    text = r.text;
  }
  console.log(JSON.stringify({ pasteSet: { items: set.ids.length, ...described(text) } }));
  console.log(JSON.stringify({ copyItemsMcpMs: stat(copies) }));

  const at = (i) => ({ x: set.middle.x + 20 + 5 * i, y: set.middle.y + 20 });
  const pastes = [];
  for (let i = 0; i < RUNS; i++) {
    const [ms, r] = await timed('clipboard', { action: 'paste', board, text, ...at(i) });
    if (r.changed.length < set.ids.length) throw new Error(`the paste changed ${r.changed.length} items`);
    pastes.push(ms);
    await call('undo', { board });
  }
  console.log(JSON.stringify({ pasteMcpMs: stat(pastes) }));

  console.log(JSON.stringify({ pasteWsMs: stat(await wsPastes(text, at)) }));

  const small = footprints.filter((fp) => SMALL.test(fp.reference) && !fp.locked).slice(0, MOVED);
  const moves = [];
  for (let round = 1; round <= ROUNDS; round++) {
    for (const fp of small) {
      const x = fp.position_mm.x + 0.1 * round;
      const [ms] = await timed('move_footprint', { board, id: fp.id, x, y: fp.position_mm.y });
      moves.push(ms);
    }
  }
  console.log(JSON.stringify({ moveFootprintMcpMs: stat(moves) }));
} finally {
  await client.close();
}

/** Pastes `text` RUNS times over `/ws`, each undone, and gives the time from each command
 * leaving to its change set arriving. */
function wsPastes(text, at) {
  const ws = new WebSocket(`${URL_BASE.replace(/^http/, 'ws')}/ws`);
  const times = [];
  let revision = 0;
  let id = 0;
  let sent = 0;
  let undoing = false;
  const command = (envelope) =>
    ws.send(JSON.stringify({ type: 'command', id: ++id, envelope: { board, expected_revision: revision, ...envelope } }));
  const paste = () => {
    sent = performance.now();
    command({ command: 'paste', text, ...at(times.length) });
  };
  return new Promise((resolve, reject) => {
    ws.onopen = () => ws.send(JSON.stringify({ type: 'subscribe', board }));
    ws.onerror = (e) => reject(new Error(`/ws: ${e.message ?? e}`));
    ws.onmessage = async (m) => {
      const frame = JSON.parse(typeof m.data === 'string' ? m.data : await m.data.text());
      if (frame.type === 'error') {
        ws.close();
        reject(new Error(`/ws: ${JSON.stringify(frame.error)}`));
      } else if (frame.type === 'snapshot') {
        revision = frame.revision;
        paste();
      } else if (frame.type === 'change_set') {
        revision = frame.revision;
        if (undoing) {
          undoing = false;
          if (times.length < RUNS) paste();
          else {
            ws.close();
            resolve(times);
          }
        } else {
          times.push(performance.now() - sent);
          undoing = true;
          command({ command: 'undo' });
        }
      }
    };
  });
}
