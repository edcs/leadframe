// SPDX-License-Identifier: GPL-3.0-or-later
// Stand-ins for the tests: a viewer that records what it is asked, and a link to the server
// that records what it is sent.
import type { Frame, ItemDetail } from './api';
import type { HitSummary } from './selection';
import type { SocketLike } from './ws';

export interface FakeFootprint {
  id: string;
  reference: string;
  value: string;
  x: number;
  y: number;
  angle: number;
  layer: string;
  pad_count: number;
}

/** A viewer with one footprint, `a`, at (10, 20) mm; the scale is 10 px per mm. */
export class FakeViewer {
  calls: string[] = [];
  stale = false;
  footprintList: FakeFootprint[] = [
    { id: 'a', reference: 'U1', value: 'x', x: 10, y: 20, angle: 0, layer: 'F.Cu', pad_count: 4 },
  ];
  /** The id `pick` finds, or undefined. */
  hit: string | undefined = 'a';
  /** Items besides the footprints: a pad `p` of footprint `a`, and a track `t`. */
  others: Record<string, { kind: string; owner?: string }> = {
    p: { kind: 'pad', owner: 'a' },
    t: { kind: 'track' },
    g: { kind: 'group' },
  };
  /** What `selection_candidates` answers; by default, the footprint `hit` names. */
  candidates: { items: HitSummary[]; more: HitSummary[] } | null = null;
  /** What `hits` answers; by default, the candidates and what they set aside. */
  rawHits: HitSummary[] | null = null;
  /** The ids last given to `set_selection`, and every `set_highlight` argument. */
  selected: string[] = [];
  highlights: string[] = [];
  previews: [string, number, number][] = [];
  loaded: { text: string; revision: number; netSettings: string }[] = [];
  rev = 0;
  /** Makes `apply_change_set` and `preview_move` throw, as the wasm viewer does on bad input. */
  throwOnApply = false;
  throwOnPreview = false;

  footprints() {
    return this.footprintList;
  }
  layers() {
    return [{ name: 'F.Cu', color: '#ff0000', visible: true }];
  }
  pick(_x: number, _y: number) {
    return this.hit;
  }
  selection_candidates(_x: number, _y: number) {
    if (this.candidates) return this.candidates;
    const fp = this.footprintList.find((f) => f.id === this.hit);
    return { items: fp ? [{ id: fp.id, kind: 'footprint', label: fp.reference }] : [], more: [] };
  }
  hits(x: number, y: number) {
    if (this.rawHits) return this.rawHits;
    const c = this.selection_candidates(x, y);
    return [...c.items, ...c.more];
  }
  describe(id: string, frame: string): ItemDetail {
    const shift = frame ? ((JSON.parse(frame) as Frame).origin as number[] | undefined)?.[0] ?? 0 : 0;
    const fp = this.footprintList.find((f) => f.id === id);
    if (fp) {
      return {
        id,
        kind: 'footprint',
        properties: [
          { name: 'Position X', unit: 'mm', value: String(fp.x - shift) },
          { name: 'Position Y', unit: 'mm', value: String(fp.y) },
          { name: 'Reference', value: fp.reference },
        ],
      };
    }
    const other = this.others[id];
    if (!other) throw new Error(`no item ${id}`);
    return { id, kind: other.kind, owner: other.owner ?? null, properties: [] };
  }
  set_selection(json: string) {
    this.selected = JSON.parse(json) as string[];
  }
  set_highlight(json: string) {
    this.highlights.push(json);
  }
  to_screen(x: number, y: number) {
    return new Float64Array([x * 10, y * 10]);
  }
  preview_move(id: string, x: number, y: number) {
    if (this.throwOnPreview) throw new Error(`no footprint ${id}`);
    this.previews.push([id, x, y]);
    this.calls.push('preview_move');
  }
  end_preview() {
    this.calls.push('end_preview');
  }
  is_stale() {
    return this.stale;
  }
  load_snapshot(text: string, revision: number, _vars: string, netSettings = '{}') {
    this.loaded.push({ text, revision, netSettings });
    this.rev = revision;
  }
  apply_change_set(json: string) {
    if (this.throwOnApply) throw new Error('bad change set');
    const set = JSON.parse(json) as { revision: number };
    if (set.revision <= this.rev) return false;
    this.rev = set.revision;
    this.calls.push('apply_change_set');
    return true;
  }
  revision() {
    return this.rev;
  }
  set_layer_visible(_name: string, _visible: boolean) {}
  resize(_w: number, _h: number) {}
  render() {}
  fit() {
    this.calls.push('fit');
  }
  pan(_dx: number, _dy: number) {
    this.calls.push('pan');
  }
  zoom_at(_x: number, _y: number, _f: number) {
    this.calls.push('zoom_at');
  }
}

/** The server's end of the link: every command is recorded, and answered by `reply`. */
export class FakeLink {
  commands: Record<string, unknown>[] = [];
  subscribed: string[] = [];
  reloaded: string[] = [];
  /** False makes `subscribe` fail, as when the connection is down. */
  connected = true;
  reply: (envelope: Record<string, unknown>) => Promise<unknown> = async () => ({
    revision: 1,
    changed: [{ id: 'a', kind: 'footprint', deleted: false }],
  });
  subscribe(board: string) {
    this.subscribed.push(board);
    return this.connected;
  }
  reload(board: string) {
    this.reloaded.push(board);
    return true;
  }
  command(envelope: Record<string, unknown>) {
    this.commands.push(envelope);
    return this.reply(envelope);
  }
}

/** A WebSocket the test drives by hand. */
export class FakeSocket implements SocketLike {
  sent: unknown[] = [];
  onopen: ((e: unknown) => void) | null = null;
  onmessage: ((e: { data: unknown }) => void) | null = null;
  onclose: ((e: unknown) => void) | null = null;
  onerror: ((e: unknown) => void) | null = null;
  send(data: string) {
    this.sent.push(JSON.parse(data));
  }
  close() {
    this.onclose?.({});
  }
  /** The server sends a frame. */
  push(frame: object) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }
}
