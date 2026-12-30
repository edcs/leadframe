// Ported from KiCad: pcbnew/dialogs/dialog_track_via_properties.cpp (DIALOG_TRACK_VIA_PROPERTIES: the constructor's reading of a selection, TransferDataFromWindow, confirmShortingNets, confirmPadChange, onNetSelector, onViaNotFreeClicked, onBackdrillChange, onPadstackModeChanged) and pcbnew/via_protection_ui_mixin.h (VIA_PROTECTION_UI_MIXIN: the IPC-4761 presets) @ 97647cd
// Deliberate differences: OK sends what changed as one batch, conditional on the revision the dialog opened at, and nothing for no change. The questions about a net change are asked before anything is sent and look at the copper as it is, where KiCad asks after it has applied the sizes, so a short that only a new size or position makes isn't asked about, and a change that keeps the nets asks nothing. KiCad can apply, look and revert; here the question has to come before the command, as the browser never edits its copy of the board and a batch gives no `shorted`. The teardrop settings are left out, as the API has no property for them. The predefined track widths and via sizes aren't offered. A layer of a padstack keeps each via's own diameter unless the field is changed.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the track and via properties dialog holds, and the commands its OK sends.
import type { PadStack, PadStackMode, UnconnectedLayers } from './api';
import { rebaseDialog } from './dialogs';
import { MIXED } from './panel';
import type { BoardStore, EditStart, Fields, ViewerLike } from './stores';
import { parseValue, UNIT_OF, type ValueKind } from './units';

export type Tri = 'on' | 'off' | 'mixed';

export const RING_CHOICES: { value: UnconnectedLayers; label: string }[] = [
  { value: 'keep_all', label: 'All copper layers' },
  { value: 'remove_except_start_and_end', label: 'Start, end, and connected layers' },
  { value: 'remove_all', label: 'Connected layers only' },
  { value: 'start_end_only', label: 'Start and end layers only' },
];

export const VIA_TYPE_CHOICES = ['Through', 'Micro', 'Blind', 'Buried'];

export const BACKDRILL_CHOICES = [
  { value: 'No backdrill', label: 'None' },
  { value: 'Backdrill bottom', label: 'Bottom' },
  { value: 'Backdrill top', label: 'Top' },
  { value: 'Backdrill both', label: 'Both' },
];

export const MACHINING_CHOICES = [
  { value: 'Not post-machined', label: 'None' },
  { value: 'Countersink', label: 'Countersink' },
  { value: 'Counterbore', label: 'Counterbore' },
];

// A preset's tenting, covering and plugging (from the rules, none, front, back, both), then
// its filling and capping (from the rules, not set, set).
const PRESET_CODES: [string, string][] = [
  ['From rules', 'rrrrr'],
  ['None', 'nnnss'],
  ['Type I-a (tented top)', 'fnnss'],
  ['Type I-b (tented both sides)', '2nnss'],
  ['Type I-a (tented bottom)', 'bnnss'],
  ['Type II-a (covered & tented top)', 'ffnss'],
  ['Type II-b (covered & tented both sides)', '22nss'],
  ['Type II-a (covered & tented bottom)', 'bbnss'],
  ['Type III-a (plugged top)', 'nnfss'],
  ['Type III-b (plugged both sides)', 'nn2ss'],
  ['Type III-a (plugged bottom)', 'nnbss'],
  ['Type IV-a (plugged & tented top)', 'fnfss'],
  ['Type IV-b (plugged & tented both sides)', '2n2ss'],
  ['Type IV-a (plugged & tented bottom)', 'bnbss'],
  ['Type V (filled)', 'nnnys'],
  ['Type VI-a (filled & tented top)', 'fnnys'],
  ['Type VI-b (filled & tented both sides)', '2nnys'],
  ['Type VI-a (filled & tented bottom)', 'bnnys'],
  ['Type VII (filled & capped)', 'nnnyy'],
];

export const CUSTOM = 'Custom';
export const PRESET_CHOICES = [...PRESET_CODES.map(([name]) => name), CUSTOM];

const SURFACES = [
  ['Tenting', 'Tented', 'Not tented'],
  ['Covering', 'Covered', 'Not covered'],
  ['Plugging', 'Plugged', 'Not plugged'],
] as const;

const DRILLS = [
  ['Filling', 'Filled', 'Not filled'],
  ['Capping', 'Capped', 'Not capped'],
] as const;

const RULES = 'From board stackup';

/** The protection properties a preset sets. */
export function presetProperties(name: string): Record<string, string> {
  const code = PRESET_CODES.find(([n]) => n === name)?.[1];
  const out: Record<string, string> = {};
  if (!code) return out;
  SURFACES.forEach(([property, on, off], i) => {
    const c = code[i];
    out[`Front ${property}`] = c === 'r' ? RULES : c === 'f' || c === '2' ? on : off;
    out[`Back ${property}`] = c === 'r' ? RULES : c === 'b' || c === '2' ? on : off;
  });
  DRILLS.forEach(([property, on, off], i) => {
    const c = code[3 + i];
    out[property] = c === 'r' ? RULES : c === 'y' ? on : off;
  });
  return out;
}

/** The preset a via's protection is, as `getViaConfiguration` finds it. */
function presetOf(values: Map<string, string>): string {
  const match = PRESET_CODES.find(([name]) =>
    Object.entries(presetProperties(name)).every(([k, v]) => values.get(k) === v),
  );
  return match?.[0] ?? CUSTOM;
}

/** Text fields hold what the items share, or the mixed values placeholder. */
export interface TrackFields {
  startX: string;
  startY: string;
  endX: string;
  endY: string;
  width: string;
  layer: string;
  mask: Tri;
  margin: string;
}

export interface ViaFields {
  x: string;
  y: string;
  drill: string;
  type: string;
  top: string;
  bottom: string;
  preset: string;
  backdrill: string;
  bottomSize: string;
  bottomLayer: string;
  topSize: string;
  topLayer: string;
  front: MachiningFields;
  back: MachiningFields;
  mode: PadStackMode | typeof MIXED;
  rings: UnconnectedLayers | typeof MIXED;
  editLayer: string;
  /** The diameter on each copper layer. */
  diameters: Record<string, string>;
}

export interface MachiningFields {
  mode: string;
  size: string;
  depth: string;
  angle: string;
}

/** One via's padstack as the board has it. */
interface Stack {
  mode: PadStackMode;
  rings: UnconnectedLayers;
  sizes: Record<string, number>;
  drill: number;
}

export interface TrackViaForm {
  tracks: string[];
  vias: string[];
  copperLayers: string[];
  layerNames: Record<string, string>;
  stacks: Record<string, Stack>;
  net: string;
  /** `Automatically update via nets`. */
  autoNet: Tri;
  locked: Tri;
  track: TrackFields;
  via: ViaFields;
}

export interface NetChange {
  /** The other nets the change would short the net with. */
  shorting: string[];
  /** The pads of the old net that the copper touches. */
  pads: { id: string; reference: string; number: string }[];
  /** The tracks and vias joined to the selection, without the selection. */
  connected: string[];
}

export type Ask = (message: string, yes: string, no: string) => Promise<boolean>;

const number = (text: string, kind: ValueKind = 'length') => parseValue(text, kind, UNIT_OF[kind]);

function shared(values: string[]): string {
  if (values.length === 0) return '';
  return values.every((v) => v === values[0]) ? values[0] : MIXED;
}

function tri(values: string[]): Tri {
  const v = shared(values);
  return v === MIXED ? 'mixed' : v === 'true' ? 'on' : 'off';
}

const isCopper = (layer: string) => layer.endsWith('.Cu');
const INNER = 'In1.Cu';

/** The layers a mode's shapes are on. */
export function modeLayers(mode: PadStackMode, copper: string[]): string[] {
  if (mode === 'normal') return ['F.Cu'];
  if (mode === 'front_inner_back') return ['F.Cu', INNER, 'B.Cu'];
  return copper;
}

/** Whether `ids` are all tracks, arcs and vias, which this dialog edits together. */
export function isTrackOrVia(viewer: ViewerLike, ids: string[]): boolean {
  const copper = (id: string) => {
    try {
      return ['track', 'arc', 'via'].includes(viewer.describe(id, '').kind);
    } catch {
      return false;
    }
  };
  return ids.length > 0 && ids.every(copper);
}

export function readTrackVia(
  viewer: ViewerLike,
  ids: string[],
  frame: EditStart['frame'],
): TrackViaForm {
  const frameJson = JSON.stringify(frame);
  const tracks: string[] = [];
  const vias: string[] = [];
  const trackValues: Map<string, string>[] = [];
  const viaValues: Map<string, string>[] = [];
  const boardLayers = viewer.layers();
  const layerNames = Object.fromEntries(boardLayers.map((l) => [l.canonical, l.name]));
  const copperLayers = boardLayers.map((l) => l.canonical).filter(isCopper);
  const stacks: Record<string, Stack> = {};

  for (const id of ids) {
    const detail = viewer.describe(id, frameJson);
    const values = new Map((detail.properties ?? []).map((p) => [p.name, p.value]));
    if (detail.kind === 'via') {
      const stack = detail.padstack;
      if (!stack) throw new Error(`${id} has no padstack`);
      vias.push(id);
      viaValues.push(values);
      const given = Object.fromEntries(stack.copper_layers.map((c) => [c.layer, c.size_mm.x]));
      const sizes: Record<string, number> = {};
      for (const layer of new Set(['F.Cu', INNER, 'B.Cu', ...copperLayers])) {
        const inner = layer !== 'F.Cu' && layer !== 'B.Cu' ? given[INNER] : undefined;
        sizes[layer] = given[layer] ?? inner ?? given['F.Cu'];
      }
      stacks[id] = {
        mode: stack.mode,
        rings: stack.unconnected_layers ?? 'keep_all',
        sizes,
        drill: Number(values.get('Hole') ?? 0),
      };
    } else {
      tracks.push(id);
      trackValues.push(values);
    }
  }

  const all = [...trackValues, ...viaValues];
  const of = (list: Map<string, string>[], name: string) =>
    shared(list.map((v) => v.get(name) ?? ''));
  const trackText = (name: string) => of(trackValues, name);
  const viaText = (name: string) => of(viaValues, name);
  const machining = (side: 'Front' | 'Back'): MachiningFields => ({
    mode: viaText(`${side} Post-machining`) || 'Not post-machined',
    size: viaText(`${side} Post-machining Size`),
    depth: viaText(`${side} Post-machining Depth`),
    angle: viaText(`${side} Post-machining Angle`),
  });
  const list = vias.map((id) => stacks[id]);
  const mode = shared(list.map((s) => s.mode)) as ViaFields['mode'];
  const diameters: Record<string, string> = {};
  if (list.length > 0) {
    for (const layer of Object.keys(list[0].sizes)) {
      diameters[layer] = shared(list.map((s) => String(s.sizes[layer])));
    }
  }
  const margins = trackValues.map((v) => v.get('Soldermask Margin Override') ?? '');
  const masks = trackValues.filter((v) => v.has('Soldermask')).map((v) => v.get('Soldermask')!);

  return {
    tracks,
    vias,
    copperLayers,
    layerNames,
    stacks,
    net: of(all, 'Net'),
    autoNet: tri(viaValues.map((v) => v.get('Automatically Update Net') ?? 'true')),
    locked: tri(all.map((v) => v.get('Locked') ?? 'false')),
    track: {
      startX: trackText('Start X'),
      startY: trackText('Start Y'),
      endX: trackText('End X'),
      endY: trackText('End Y'),
      width: trackText('Width'),
      layer: trackText('Layer'),
      mask: masks.length ? tri(masks) : 'off',
      margin: shared(margins),
    },
    via: {
      x: viaText('Position X'),
      y: viaText('Position Y'),
      drill: viaText('Hole'),
      type: viaText('Via Type'),
      top: viaText('Layer Top'),
      bottom: viaText('Layer Bottom'),
      preset: shared(viaValues.map(presetOf)),
      backdrill: viaText('Backdrill Mode') || 'No backdrill',
      bottomSize: viaText('Bottom Backdrill Size'),
      bottomLayer: viaText('Bottom Backdrill Must-Cut'),
      topSize: viaText('Top Backdrill Size'),
      topLayer: viaText('Top Backdrill Must-Cut'),
      front: machining('Front'),
      back: machining('Back'),
      mode,
      rings: shared(list.map((s) => s.rings)) as ViaFields['rings'],
      editLayer: 'F.Cu',
      diameters,
    },
  };
}

/** `onBackdrillChange`: a side just backdrilled gets the outer layer and a drill a tenth
 * over the hole. */
export function setBackdrill(form: TrackViaForm, mode: string): void {
  const via = form.via;
  via.backdrill = mode;
  const drill = number(via.drill);
  const size = drill === null ? '' : String(Math.round(drill * 1.1 * 1e6) / 1e6);
  if (mode === 'Backdrill bottom' || mode === 'Backdrill both') {
    via.bottomSize ||= size;
    via.bottomLayer ||= 'B.Cu';
  }
  if (mode === 'Backdrill top' || mode === 'Backdrill both') {
    via.topSize ||= size;
    via.topLayer ||= 'F.Cu';
  }
}

type Problem = { error: string };

/** The commands for everything but the nets; none when the form says nothing new. */
export function trackViaCommands(was: TrackViaForm, form: TrackViaForm): Fields[] | Problem {
  let refused: string | null = null;
  const value = (text: string, kind: ValueKind = 'length') => {
    const parsed = number(text, kind);
    if (parsed === null) refused ??= text;
    return parsed;
  };
  const changed = (text: string, before: string, kind: ValueKind = 'length') =>
    text !== before &&
    text !== MIXED &&
    (number(text, kind) === null || number(text, kind) !== number(before, kind));

  const tracks: Record<string, unknown> = {};
  const vias: Record<string, unknown> = {};
  const length = (
    into: Record<string, unknown>,
    name: string,
    text: string,
    before: string,
    kind: ValueKind = 'length',
  ) => {
    if (changed(text, before, kind)) into[name] = value(text, kind);
  };
  const choice = (into: Record<string, unknown>, name: string, text: string, before: string) => {
    if (text !== before && text !== MIXED) into[name] = text;
  };

  const [t, t0] = [form.track, was.track];
  length(tracks, 'Start X', t.startX, t0.startX);
  length(tracks, 'Start Y', t.startY, t0.startY);
  length(tracks, 'End X', t.endX, t0.endX);
  length(tracks, 'End Y', t.endY, t0.endY);
  length(tracks, 'Width', t.width, t0.width);
  choice(tracks, 'Layer', t.layer, t0.layer);
  if (t.mask !== t0.mask && t.mask !== 'mixed') tracks.Soldermask = t.mask === 'on';
  if (t.margin !== t0.margin && t.margin !== MIXED) {
    if (t.margin === '') tracks['Soldermask Margin Override'] = null;
    else length(tracks, 'Soldermask Margin Override', t.margin, t0.margin);
  }

  const [v, v0] = [form.via, was.via];
  length(vias, 'Position X', v.x, v0.x);
  length(vias, 'Position Y', v.y, v0.y);
  length(vias, 'Hole', v.drill, v0.drill);
  choice(vias, 'Via Type', v.type, v0.type);
  choice(vias, 'Layer Top', v.top, v0.top);
  choice(vias, 'Layer Bottom', v.bottom, v0.bottom);
  if (v.preset !== v0.preset && v.preset !== MIXED) {
    Object.assign(vias, presetProperties(v.preset));
  }
  choice(vias, 'Backdrill Mode', v.backdrill, v0.backdrill);
  const bottom = v.backdrill === 'Backdrill bottom' || v.backdrill === 'Backdrill both';
  const top = v.backdrill === 'Backdrill top' || v.backdrill === 'Backdrill both';
  if (bottom) {
    length(vias, 'Bottom Backdrill Size', v.bottomSize, v0.bottomSize);
    choice(vias, 'Bottom Backdrill Must-Cut', v.bottomLayer, v0.bottomLayer);
  }
  if (top) {
    length(vias, 'Top Backdrill Size', v.topSize, v0.topSize);
    choice(vias, 'Top Backdrill Must-Cut', v.topLayer, v0.topLayer);
  }
  for (const [side, now, before] of [
    ['Front', v.front, v0.front],
    ['Back', v.back, v0.back],
  ] as const) {
    choice(vias, `${side} Post-machining`, now.mode, before.mode);
    if (now.mode === 'Not post-machined') continue;
    length(vias, `${side} Post-machining Size`, now.size, before.size);
    if (now.mode === 'Counterbore') {
      length(vias, `${side} Post-machining Depth`, now.depth, before.depth);
    }
    if (now.mode === 'Countersink') {
      length(vias, `${side} Post-machining Angle`, now.angle, before.angle, 'angle');
    }
  }

  const stacks: { id: string; padstack: PadStack; first: boolean }[] = [];
  const drill = v.drill === MIXED ? null : number(v.drill);
  for (const id of form.vias) {
    const old = was.stacks[id];
    const mode = v.mode === MIXED ? old.mode : v.mode;
    const rings = v.rings === MIXED ? old.rings : v.rings;
    let differs = mode !== old.mode || rings !== old.rings;
    let smallest = Infinity;
    const copper_layers = modeLayers(mode, form.copperLayers).map((layer) => {
      let size = old.sizes[layer];
      const text = v.diameters[layer];
      if (changed(text, v0.diameters[layer])) {
        size = value(text) ?? size;
        differs ||= size !== old.sizes[layer];
      }
      smallest = Math.min(smallest, old.sizes[layer]);
      return { layer, shape: 'circle' as const, size_mm: { x: size, y: size } };
    });
    if (!differs) continue;
    stacks.push({
      id,
      padstack: { mode, layers: [], copper_layers, unconnected_layers: rings },
      // The new diameter has to be there before a hole that only it can take.
      first: drill !== null && drill >= smallest,
    });
  }
  if (refused !== null) return { error: `${refused} isn't a number` };

  const commands: Fields[] = [];
  const set = (ids: string[], properties: Record<string, unknown>) => {
    if (ids.length === 0 || Object.keys(properties).length === 0) return;
    // KiCad's dialog edits locked items.
    commands.push({ command: 'set_properties', ids, properties, include_locked: true });
  };
  const padstack = ({ id, padstack }: (typeof stacks)[number]) =>
    commands.push({ command: 'set_padstack', id, padstack, include_locked: true });

  stacks.filter((s) => s.first).forEach(padstack);
  set(form.tracks, tracks);
  set(form.vias, vias);
  stacks.filter((s) => !s.first).forEach(padstack);
  if (form.autoNet !== was.autoNet && form.autoNet !== 'mixed') {
    set(form.vias, { 'Automatically Update Net': form.autoNet === 'on' });
  }
  if (form.locked !== was.locked && form.locked !== 'mixed') {
    set([...form.tracks, ...form.vias], { Locked: form.locked === 'on' });
  }
  return commands;
}

/** `confirmShortingNets`' message. */
export function shortingMessage(net: string, others: string[]): string {
  return others.length === 1
    ? `Applying these changes will short net ${net || '<no net>'} with ${others[0]}.`
    : `Applying these changes will short net ${net || '<no net>'} with other nets.`;
}

/** `confirmPadChange`'s message. */
export function padChangeMessage(net: string, pads: NetChange['pads']): string {
  const name = (p: NetChange['pads'][number]) => `${p.reference} pad ${p.number}`;
  const to = net || '<no net>';
  if (pads.length === 1) return `Changing the net will also update ${name(pads[0])} to ${to}.`;
  if (pads.length === 2) {
    return `Changing the net will also update ${name(pads[0])} and ${name(pads[1])} to ${to}.`;
  }
  return `Changing the net will also update ${pads.length} connected pads to ${to}.`;
}

/** Whether the board's items are still what `was` read. */
function unchanged(viewer: ViewerLike, was: TrackViaForm, frame: EditStart['frame']): boolean {
  try {
    const now = readTrackVia(viewer, [...was.tracks, ...was.vias], frame);
    return JSON.stringify(now) === JSON.stringify(was);
  } catch {
    // One is gone.
    return false;
  }
}

/** For an OK refused because the board moved on: see `rebaseDialog`. */
export function rebaseTrackVia(
  store: BoardStore,
  was: TrackViaForm,
  edit: EditStart,
): { edit: EditStart; message: string } {
  return rebaseDialog(store, edit, unchanged(store.viewer, was, edit.frame), 'selection');
}

/** The dialog's OK. A net change that would short nets or move pads asks first: cancelling
 * closes the dialog with nothing sent. Anything else is one batch on the revision the dialog
 * opened at. */
export async function submitTrackVia(
  store: BoardStore,
  was: TrackViaForm,
  form: TrackViaForm,
  edit: EditStart,
  ask: Ask,
  stale?: () => string,
): Promise<boolean> {
  const commands = trackViaCommands(was, form);
  if (!Array.isArray(commands)) {
    store.dialogError(commands.error);
    return false;
  }
  const ids = [...form.tracks, ...form.vias];
  if (form.net !== was.net && form.net !== MIXED) {
    const change = store.viewer.net_change(JSON.stringify(ids), form.net);
    if (change.shorting.length > 0) {
      const message = shortingMessage(form.net, change.shorting);
      if (!(await ask(message, 'Apply Anyway', 'Cancel Changes'))) {
        store.closeDialog();
        return true;
      }
    }
    const pads = change.pads;
    if (
      pads.length === 0 ||
      (await ask(padChangeMessage(form.net, pads), 'Change Nets', 'Leave Nets Unchanged'))
    ) {
      commands.push({
        command: 'set_properties',
        ids: [...ids, ...change.connected, ...pads.map((p) => p.id)],
        properties: { Net: form.net },
        include_locked: true,
      });
    }
  }
  if (commands.length === 0) {
    store.closeDialog();
    return true;
  }
  const { origin, y_up } = edit.frame;
  const framed = (origin ?? 'page') === 'page' && !y_up ? {} : { frame: edit.frame };
  return store.submitDialog({ command: 'batch', commands, ...framed }, ids, edit, stale);
}
