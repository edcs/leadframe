// SPDX-License-Identifier: GPL-3.0-or-later
// Stand-ins for the tests: a viewer that records what it is asked, and a link to the server
// that records what it is sent.
import type { FoundItem, FoundItems, Frame, ItemDetail, NetInfo, NetList, UnconnectedItem, PropertyInfo, PropertyList } from './api';
import type { HitSummary } from './selection';
import type { PadPreviewShapes } from './stores';
import type { NetChange } from './trackvia';
import type { StorageLike } from './view';
import type { SocketLike } from './ws';

/** Stands in for `localStorage`, so no test reads another's saved options. */
export class MemoryStorage implements StorageLike {
  items = new Map<string, string>();
  getItem(key: string) {
    return this.items.get(key) ?? null;
  }
  setItem(key: string, value: string) {
    this.items.set(key, value);
  }
}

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
  loaded: { text: string; revision: number; netSettings: string; nets: string }[] = [];
  rev = 0;
  /** The nets `nets` lists, and what each item of `others` or each footprint is on. */
  netList: NetInfo[] = [
    { name: 'GND', classes: ['Default'], pads: 2, tracks: 1, vias: 0, unconnected: 0 },
    { name: 'VCC', classes: ['Default'], pads: 1, tracks: 0, vias: 0, unconnected: 0 },
  ];
  itemNets: Record<string, string> = { p: 'GND', t: 'VCC' };
  /** Free texts on the board, by id, for `find`. */
  texts: Record<string, string> = { x1: 'Hello board' };
  /** Every query `find` was given. */
  queries: Record<string, unknown>[] = [];
  /** Makes `apply_change_set` and the previews throw, as the wasm viewer does on bad input. */
  throwOnApply = false;
  throwOnPreview = false;
  /** Makes `set_highlight` throw, as the wasm viewer does for an id it lacks. */
  throwOnHighlight = false;

  footprints() {
    return this.footprintList;
  }
  /** The layers `layers` lists. */
  layerNames = ['F.Cu'];
  layers() {
    return this.layerNames.map((name) => ({ name, canonical: name, color: '#ff0000', visible: true }));
  }
  viewState: { high_contrast: string; active_layer: string | null; from_back: boolean } = {
    high_contrast: 'normal',
    active_layer: null,
    from_back: false,
  };
  /** The layer the viewer makes active, by preset, as `Replica::apply_preset` does. */
  presetActive: Record<string, string> = {};
  view_options() {
    return this.viewState;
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
  /** What `describe_properties` lists for an item; none by default. */
  described: Record<string, PropertyInfo[]> = {};
  describe_properties(id: string): PropertyList {
    return { kind: this.others[id]?.kind ?? 'footprint', properties: this.described[id] ?? [] };
  }
  /** What `net_change` answers, and each call it got. */
  netChange: NetChange = { shorting: [], pads: [], connected: [] };
  netChanges: { ids: string[]; net: string }[] = [];
  net_change(ids: string, net: string): NetChange {
    this.netChanges.push({ ids: JSON.parse(ids) as string[], net });
    return this.netChange;
  }
  /** What `nets_matching_pattern` answers, by pattern; matching is the wasm viewer's own. */
  patternNets: Record<string, string[]> = {};
  nets_matching_pattern(pattern: string): string[] {
    return this.patternNets[pattern] ?? [];
  }
  component_class_choices() {
    return { fields: ['Reference', 'Value'], sheets: [] };
  }
  /** What `stackup_for_layers` answers, and each call it got. */
  stackupFor: (old: string[], next: string[], rows: any[]) => Record<string, any> = () => ({
    impedance_controlled: false,
    board_thickness: 0,
    layers: [],
  });
  stackupCalls: { old: string[]; next: string[]; rows: any[] }[] = [];
  stackup_for_layers(oldJson: string, newJson: string, rowsJson: string) {
    const call = { old: JSON.parse(oldJson), next: JSON.parse(newJson), rows: JSON.parse(rowsJson) };
    this.stackupCalls.push(call);
    return this.stackupFor(call.old, call.next, call.rows);
  }
  /** A dialog's preview: no shapes. */
  preview_pad(_id: string, _stack: string): PadPreviewShapes {
    return { position: { x: 0, y: 0 }, layers: [] };
  }
  describe(id: string, frame: string): ItemDetail & { net?: string | null } {
    const detail = this.item(id, frame);
    if (!this.locked.includes(id)) return detail;
    return { ...detail, properties: [...(detail.properties ?? []), { name: 'Locked', value: 'true' }] };
  }
  private item(id: string, frame: string): ItemDetail & { net?: string | null } {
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
    const text = this.texts[id];
    if (text !== undefined) {
      return { id, kind: 'text', properties: [{ name: 'Text', value: text }] };
    }
    const other = this.others[id];
    if (!other) throw new Error(`no item ${id}`);
    return {
      id,
      kind: other.kind,
      owner: other.owner ?? null,
      net: this.itemNets[id] ?? null,
      properties: this.itemNets[id] ? [{ name: 'Net', value: this.itemNets[id] }] : [],
    };
  }
  find(query: string, _frame: string): FoundItems {
    const q = JSON.parse(query) as { text?: string; limit?: number };
    this.queries.push(q);
    const needle = (q.text ?? '').toLowerCase();
    const items: FoundItem[] = [];
    for (const f of this.footprintList) {
      if (`${f.reference} ${f.value}`.toLowerCase().includes(needle)) {
        items.push({ id: f.id, kind: 'footprint', layers: [f.layer], owner: null });
      }
    }
    for (const [id, text] of Object.entries(this.texts)) {
      if (text.toLowerCase().includes(needle)) items.push({ id, kind: 'text', layers: [], owner: null });
    }
    return { frame: { origin: 'page', y_up: false }, items, revision: this.rev, truncated: false };
  }
  nets_matching(contains: string): NetList {
    return { nets: this.netList.filter((n) => n.name.toLowerCase().includes(contains.toLowerCase())) };
  }
  /** How many times `nets` listed every net. */
  netsCalls = 0;
  nets(filter?: string | null): NetList {
    if (!filter) this.netsCalls++;
    const nets = this.netList.filter((n) => !filter || n.name === filter);
    if (filter && !nets.length) throw new Error(`no net is called ${filter}`);
    return { nets };
  }
  /** The missing connections `unconnected` lists. */
  unconnectedList: UnconnectedItem[] = [];
  unconnected(net: string | null): UnconnectedItem[] {
    if (net !== null && !this.netList.some((n) => n.name === net)) {
      throw new Error(`no net is called ${net}`);
    }
    return this.unconnectedList.filter((u) => net === null || u.net === net);
  }
  /** The counts `unconnected_changes` last gave, by net, from which it reports changes; and
   * nets to report besides, whose connections moved without their count changing. */
  reported = new Map<string, number>();
  moved: string[] = [];
  unconnected_changes() {
    const nets: Record<string, number> = {};
    for (const n of this.netList) {
      if (this.reported.get(n.name) !== n.unconnected || this.moved.includes(n.name)) {
        nets[n.name] = n.unconnected;
      }
    }
    this.moved = [];
    this.reported = new Map(this.netList.map((n) => [n.name, n.unconnected]));
    return { total: this.netList.reduce((t, n) => t + n.unconnected, 0), nets };
  }
  /** Every `set_hidden_nets` argument. */
  hiddenNets: string[][] = [];
  set_hidden_nets(json: string) {
    this.hiddenNets.push(JSON.parse(json) as string[]);
  }
  /** Every `show_box` call: x1, y1, x2, y2 in page mm. */
  boxes: number[][] = [];
  show_box(x1: number, y1: number, x2: number, y2: number) {
    this.boxes.push([x1, y1, x2, y2]);
    this.calls.push('show_box');
  }
  set_selection(json: string) {
    this.selected = JSON.parse(json) as string[];
  }
  /** What `expand_connection` answers for the ids given; by default, the ids themselves.
   * Every call's ids, and every `select_connection` pixel. Each track is 1 mm long. */
  expandWith: (ids: string[]) => string[] = (ids) => ids;
  expansions: string[][] = [];
  private connection(items: string[]) {
    return { items, length_mm: items.filter((id) => this.others[id]?.kind === 'track').length };
  }
  expand_connection(idsJson: string) {
    const ids = JSON.parse(idsJson) as string[];
    this.expansions.push(ids);
    return this.connection(this.expandWith(ids));
  }
  /** What `select_connection` answers: the copper under the pointer and what the press adds. */
  underPointer: string[] = [];
  pointerConnections: [number, number][] = [];
  select_connection(px: number, py: number) {
    this.pointerConnections.push([px, py]);
    return this.connection(this.underPointer);
  }
  connection_summary(idsJson: string) {
    const ids = JSON.parse(idsJson) as string[];
    const has = (id: string) =>
      id in this.others || id in this.texts || this.footprintList.some((f) => f.id === id);
    return this.connection(ids.filter(has));
  }
  /** What `items_in_box` answers, and every box it was given. */
  inBox: string[] = [];
  areas: [number, number, number, number, boolean][] = [];
  items_in_box(x1: number, y1: number, x2: number, y2: number, crossing: boolean) {
    this.areas.push([x1, y1, x2, y2, crossing]);
    return this.inBox;
  }
  set_highlight(json: string) {
    if (this.throwOnHighlight && json !== 'null') throw new Error('no such item');
    this.highlights.push(json);
  }
  to_screen(x: number, y: number) {
    return new Float64Array([x * 10, y * 10]);
  }
  /** A page point in a frame: a point origin and Y up, as the core converts them. */
  to_frame(x: number, y: number, frame: string) {
    const f = (frame ? JSON.parse(frame) : {}) as Frame;
    const [ox, oy] = Array.isArray(f.origin) ? f.origin : [0, 0];
    return { x: x - ox, y: (f.y_up ? -1 : 1) * (y - oy) };
  }
  cursor(px: number, py: number, frame: string) {
    return this.to_frame(px / 10, py / 10, frame);
  }
  /** Where `snap` finds an anchor, if anywhere. */
  anchor: { x: number; y: number; id: string } | null = null;
  snap(_px: number, _py: number, _radius: number) {
    return this.anchor ?? undefined;
  }
  /** Every `measure` call, as its arguments. */
  measures: string[][] = [];
  measure(from: string, to: string, frame: string) {
    this.measures.push([from, to, frame]);
    const [ax, ay] = JSON.parse(from) as number[];
    const [bx, by] = JSON.parse(to) as number[];
    const dx = bx - ax;
    const dy = by - ay;
    const anchors = { dx, dy, distance: Math.hypot(dx, dy), angle_deg: 0 };
    return { revision: this.rev, frame: JSON.parse(frame || '{}'), anchors, bbox_centers: anchors };
  }
  /** Every `preview_items` call: the ids and the offset. */
  previews: [string[], number, number][] = [];
  preview_items(idsJson: string, dx: number, dy: number) {
    if (this.throwOnPreview) throw new Error('no such items');
    this.previews.push([JSON.parse(idsJson) as string[], dx, dy]);
    this.calls.push('preview_items');
  }
  /** Every `preview_turned` call: the ids, the turns, the point and the offset. */
  turned: [string[], unknown[], number, number][] = [];
  preview_turned(ids: string, turns: string, dx: number, dy: number) {
    if (this.throwOnPreview) throw new Error('no such items');
    this.turned.push([JSON.parse(ids) as string[], JSON.parse(turns) as unknown[], dx, dy]);
    this.calls.push('preview_turned');
  }
  /** The anchors `drag_origin` picks items up by, by their first id; a footprint is picked up
   * by its own, and anything else by (10, 20). */
  anchors: Record<string, [number, number]> = {};
  drag_origin(idsJson: string, _px: number, _py: number): [number, number] {
    const [id] = JSON.parse(idsJson) as string[];
    const fp = this.footprintList.find((f) => f.id === id);
    return this.anchors[id] ?? (fp ? [fp.x, fp.y] : [10, 20]);
  }
  /** What `flip_pivot` answers for several items; a lone one flips about the grab point. */
  pivot: [number, number] = [11, 22];
  flip_pivot(idsJson: string, _turns: string, x: number, y: number): [number, number] {
    return (JSON.parse(idsJson) as string[]).length > 1 ? this.pivot : [x, y];
  }
  /** What `move_candidates` answers. */
  moveCandidates: { items: HitSummary[]; more: HitSummary[] } = { items: [], more: [] };
  move_candidates(_x: number, _y: number) {
    return this.moveCandidates;
  }
  /** The ids `holds_locked` answers for. */
  locked: string[] = [];
  holds_locked(idsJson: string) {
    return (JSON.parse(idsJson) as string[]).some((id) => this.locked.includes(id));
  }
  /** The items of `others` owned by the footprints asked for that are in `locked`. */
  locked_children(idsJson: string) {
    const fps = JSON.parse(idsJson) as string[];
    return Object.entries(this.others)
      .filter(([id, other]) => other.owner !== undefined && fps.includes(other.owner) && this.locked.includes(id))
      .map(([id]) => id);
  }
  /** Each group's direct members. */
  members: Record<string, string[]> = {};
  group_members(id: string) {
    return this.members[id] ?? [];
  }
  end_preview() {
    this.calls.push('end_preview');
  }
  /** Every `move_ghost` call, and what `ghost_flip_pivot` answers. */
  ghosts: [number, number, number, boolean][] = [];
  ghostPivot: number[] = [];
  /** As the wasm viewer, it refuses text that isn't an S-expression. */
  show_ghost(text: string): [number, number, number, number] {
    if (!text.trimStart().startsWith('(')) throw 'the text isn’t KiCad’s clipboard text';
    this.calls.push('show_ghost');
    return [-1, -1, 1, 1];
  }
  show_footprint_ghost(sexpr: string): [number, number, number, number] {
    this.calls.push('show_footprint_ghost');
    return this.show_ghost(sexpr);
  }
  move_ghost(x: number, y: number, angle: number, flip: boolean) {
    this.ghosts.push([x, y, angle, flip]);
  }
  ghost_flip_pivot() {
    return this.ghostPivot;
  }
  end_ghost() {
    this.calls.push('end_ghost');
  }
  is_stale() {
    return this.stale;
  }
  load_snapshot(text: string, revision: number, _vars: string, netSettings = '{}', nets = '') {
    this.loaded.push({ text, revision, netSettings, nets });
    this.rev = revision;
    this.reported = new Map(this.netList.map((n) => [n.name, n.unconnected]));
    this.moved = [];
  }
  /** The last list `set_stale_fills` got. */
  staleFills = '';
  set_stale_fills(ids: string) {
    this.staleFills = ids;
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
  set_layer_visible(name: string, visible: boolean) {
    this.calls.push(`set_layer_visible ${name} ${visible}`);
  }
  /** Every `toggle_local_ratsnest` argument. */
  localRatsnest: (string | null)[] = [];
  toggle_local_ratsnest(id: string | null) {
    this.localRatsnest.push(id);
  }
  viewOptions: Record<string, unknown>[] = [];
  presets: string[] = [];
  set_view_options(json: string) {
    const patch = JSON.parse(json) as Record<string, unknown>;
    this.viewOptions.push(patch);
    if ('from_back' in patch) this.viewState.from_back = patch.from_back as boolean;
    if ('active_layer' in patch) this.viewState.active_layer = patch.active_layer as string | null;
  }
  apply_preset(name: string) {
    this.presets.push(name);
    this.viewState.from_back = name === 'back' || name === 'back_assembly';
    if (this.presetActive[name]) this.viewState.active_layer = this.presetActive[name];
  }
  resize(_w: number, _h: number) {}
  set_pixel_ratio(_r: number) {}
  render() {
    this.calls.push('render');
  }
  /** What the next `step` calls answer, in order; 0 (idle) once it runs out. */
  stepResults: number[] = [];
  stepBudgets: number[] = [];
  step(budgetMs: number) {
    this.stepBudgets.push(budgetMs);
    this.calls.push('step');
    return this.stepResults.shift() ?? 0;
  }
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
