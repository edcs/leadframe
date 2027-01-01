// Ported from KiCad: pcbnew/dialogs/dialog_exchange_footprints.cpp and dialog_exchange_footprints_base.cpp (DIALOG_EXCHANGE_FOOTPRINTS: the match choices, the reset options and their defaults, isMatch, processFootprint's messages, confirmPadChanges and formatPadChanges), pcbnew/tools/global_edit_tool.cpp (GLOBAL_EDIT_TOOL::ExchangeFootprints: the mode and the footprint of each action), pcbnew/dialogs/dialog_global_edit_tracks_and_vias.cpp and dialog_global_edit_tracks_and_vias_base.cpp (DIALOG_GLOBAL_EDIT_TRACKS_AND_VIAS: the scope, the filters and the action), pcbnew/dialogs/dialog_global_edit_text_and_graphics.cpp and dialog_global_edit_text_and_graphics_base.cpp (DIALOG_GLOBAL_EDIT_TEXT_AND_GRAPHICS), pcbnew/dialogs/dialog_cleanup_tracks_and_vias.cpp and dialog_cleanup_tracks_and_vias_base.cpp (DIALOG_CLEANUP_TRACKS_AND_VIAS), pcbnew/dialogs/dialog_unused_pad_layers.cpp (DIALOG_UNUSED_PAD_LAYERS::updatePadsAndVias) and common/dialog_shim.cpp (DIALOG_SHIM::SaveControlState: the boxes kept for the next opening) @ 97647cd
// Deliberate differences: what a dialog keeps lasts until the page reloads. The global edits and Remove Unused Pads send `include_locked`, which is KiCad's result. A footprint's line for no change has one colon, where KiCad writes two. The cleanup dialog has none of the net, net class, layer and selected-items filters, and in place of "Refill zones" a box cleans up against the stored fills.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the board-wide tools' dialogs hold, and the commands their buttons send.
import { get, writable, type Writable } from 'svelte/store';

import type { CleanupItem, ExchangedFootprint, PadChanges } from './api';
import type { BoardStore, Fields } from './stores';
import type { Tri } from './trackvia';
import { parseValue, UNIT_OF } from './units';

/** KiCad's `INDETERMINATE_ACTION`: a value the action leaves as it is. */
export const LEAVE = '-- leave unchanged --';

export interface Problem {
  error: string;
}

/** A length field's millimetres, or why it is refused. */
function length(text: string): number | Problem {
  const value = parseValue(text, 'length', UNIT_OF.length);
  return value === null ? { error: `“${text}” is not a number.` } : value;
}

// Exchange footprints.

export type ExchangeMode = 'update' | 'change';
export type MatchMode = 'all' | 'selected' | 'reference' | 'value' | 'lib_id';

/** The dialog's reset options, by the command's names, in the dialog's order. */
export const EXCHANGE_OPTIONS = [
  'remove_extra_text',
  'reset_text_layers',
  'reset_text_effects',
  'reset_text_positions',
  'reset_text_content',
  'reset_fabrication_attributes',
  'reset_clearance_overrides',
  'reset_3d_models',
  'reset_transform',
  'match_pad_positions',
] as const;

export type ExchangeOption = (typeof EXCHANGE_OPTIONS)[number];
export type ExchangeOptions = Record<ExchangeOption, boolean>;

export interface ExchangeForm {
  mode: ExchangeMode;
  match: MatchMode;
  /** The footprints "selected" means: those selected when the dialog opened. */
  ids: string[];
  /** Whether it was opened on the selection, which keeps its own match mode. */
  selected: boolean;
  reference: string;
  value: string;
  libId: string;
  newLibId: string;
  options: ExchangeOptions;
}

export interface ExchangeMemory {
  match: Partial<Record<string, MatchMode>>;
  options: Partial<Record<ExchangeMode, ExchangeOptions>>;
  reference: string;
  value: string;
  libId: string;
  newLibId: string;
}

/** The boxes as KiCad's constructor sets them for each mode. */
export function exchangeDefaults(mode: ExchangeMode): ExchangeOptions {
  const change = mode === 'change';
  return {
    remove_extra_text: false,
    reset_text_layers: change,
    reset_text_effects: change,
    reset_text_positions: change,
    reset_text_content: change,
    reset_fabrication_attributes: change,
    reset_clearance_overrides: true,
    reset_3d_models: true,
    reset_transform: change,
    match_pad_positions: true,
  };
}

const matchKey = (mode: ExchangeMode, selected: boolean) => `${mode} ${selected}`;

/** The dialog as it opens on `ids`, the selected footprints. */
export function exchangeForm(
  store: BoardStore,
  mode: ExchangeMode,
  ids: string[],
  selected: boolean,
): ExchangeForm {
  const kept = store.dialogMemory.exchange;
  const current = store.viewer.footprints().find((f) => f.id === ids[0]);
  let libId = kept?.libId ?? '';
  if (current) {
    const properties = store.viewer.describe(current.id, '').properties ?? [];
    libId = properties.find((p) => p.name === 'Library Link')?.value ?? '';
  }
  // KiCad's starting choices: by reference to change the board's, else all or the selection.
  let match =
    kept?.match[matchKey(mode, selected)] ??
    (selected ? 'selected' : mode === 'change' ? 'reference' : 'all');
  if (match === 'selected' && ids.length === 0) match = mode === 'change' ? 'reference' : 'all';
  return {
    mode,
    match,
    ids: [...ids],
    selected,
    reference: current?.reference ?? kept?.reference ?? '',
    value: current?.value ?? kept?.value ?? '',
    libId,
    newLibId: kept?.newLibId ?? '',
    options: { ...(kept?.options[mode] ?? exchangeDefaults(mode)) },
  };
}

export function rememberExchange(store: BoardStore, form: ExchangeForm): void {
  const kept = store.dialogMemory.exchange;
  store.dialogMemory.exchange = {
    match: { ...kept?.match, [matchKey(form.mode, form.selected)]: form.match },
    options: { ...kept?.options, [form.mode]: { ...form.options } },
    reference: form.reference,
    value: form.value,
    libId: form.libId,
    newLibId: form.newLibId,
  };
}

/** What Update or Change sends. */
export function exchangeFields(form: ExchangeForm): Fields {
  const match = {
    all: { all: true },
    selected: { ids: [...form.ids] },
    reference: { reference: form.reference },
    value: { value: form.value },
    lib_id: { lib_id: form.libId },
  }[form.match];
  return {
    command: 'exchange_footprints',
    mode: form.mode,
    match,
    ...(form.mode === 'change' ? { new_lib_id: form.newLibId.trim() } : {}),
    ...form.options,
  };
}

/** `formatPadChanges`. */
function padChanges(p: PadChanges): string {
  return `${p.moved} moved, ${p.added} added, ${p.removed} removed`;
}

/** `confirmPadChanges`' question before an update, from a dry run of it: the message when
 * the update would move, add or remove pads, else null. */
export async function exchangePadQuestion(store: BoardStore, form: ExchangeForm): Promise<string | null> {
  if (form.mode !== 'update') return null;
  const result = await store.ask({ ...exchangeFields(form), dry_run: true });
  const total: PadChanges = { moved: 0, added: 0, removed: 0 };
  let changed = 0;
  for (const f of (result.footprints ?? []) as ExchangedFootprint[]) {
    const pads = f.pads;
    if (!pads || pads.moved + pads.added + pads.removed === 0) continue;
    total.moved += pads.moved;
    total.added += pads.added;
    total.removed += pads.removed;
    changed++;
  }
  if (changed === 0) return null;
  return `Updating changes the pads of ${changed} footprint(s) (${padChanges(total)}).`;
}

/** The exchange dialog's OK: in update mode, a dry run first, and KiCad's question through
 * `ask` when it says pads would change; then `submit`. Sends nothing when the dialog was
 * closed, or another opened, while the dry run or the question waited. A dry run the server
 * refuses asks nothing: the update itself then says why. */
export async function exchangeWithQuestion(
  store: BoardStore,
  form: ExchangeForm,
  ask: (question: string) => Promise<boolean>,
  submit: () => Promise<void>,
): Promise<void> {
  const key = get(store.dialog)?.key;
  const still = () => key !== undefined && get(store.dialog)?.key === key;
  const question = await exchangePadQuestion(store, form).catch(() => null);
  if (!still()) return;
  if (question !== null && (!(await ask(question)) || !still())) return;
  await submit();
}

/** The extended message under that question. */
export const PAD_CHANGES_DETAIL = 'Tracks and vias may no longer connect to the changed pads.';

export interface ReportLine {
  text: string;
  severity: 'error' | 'warning' | 'info' | 'action';
}

/** The message panel's lines, as `processFootprint` writes them. */
export function exchangeReport(mode: ExchangeMode, done: ExchangedFootprint[]): ReportLine[] {
  return done.map((f) => {
    const what =
      mode === 'update'
        ? `Updated footprint ${f.reference} (${f.from})`
        : `Changed footprint ${f.reference} from '${f.from}' to '${f.to}'`;
    if (f.status === 'not_found') {
      return { text: `${what}: *** library footprint not found ***`, severity: 'error' };
    }
    if (mode === 'update' && f.status === 'unchanged') {
      const why = f.shifted ? '(shifted/rotated to match pad positions)' : '(no changes)';
      return { text: `${what}: ${why}`, severity: 'info' };
    }
    const pads = f.pads;
    if (pads && pads.moved + pads.added + pads.removed > 0) {
      return { text: `${what}: pads changed (${padChanges(pads)})`, severity: 'warning' };
    }
    return { text: `${what}: OK`, severity: 'action' };
  });
}

// The global edits.

/** The filter rows the two global edits share. */
export interface SharedFilter {
  layerOn: boolean;
  layer: string;
  selectedOnly: boolean;
}

export interface TrackEditForm extends SharedFilter {
  tracks: boolean;
  through: boolean;
  micro: boolean;
  blind: boolean;
  buried: boolean;
  netOn: boolean;
  net: string;
  classOn: boolean;
  netClass: string;
  widthOn: boolean;
  width: string;
  viaOn: boolean;
  viaSize: string;
  action: 'values' | 'net_class';
  newLayer: string;
  /** Indices into the board's predefined sizes, or `LEAVE`. */
  newWidth: string;
  newVia: string;
}

/** Board Setup's predefined sizes. */
export interface Sizes {
  tracks: { width: number }[];
  vias: { diameter: number; hole: number }[];
}

/** The dialog as it opens: the boxes and filters kept, the new values left unchanged. */
export function trackEditForm(store: BoardStore): TrackEditForm {
  const kept = store.dialogMemory.trackEdit;
  const highlighted = get(store.highlight)?.net;
  const options = store.viewer.view_options();
  return {
    tracks: true,
    through: true,
    micro: true,
    blind: true,
    buried: true,
    netOn: false,
    netClass: 'Default',
    classOn: false,
    layerOn: false,
    widthOn: false,
    width: '0',
    viaOn: false,
    viaSize: '0',
    selectedOnly: false,
    action: 'values',
    ...kept,
    net: highlighted ?? kept?.net ?? '',
    layer: kept?.layer ?? (options.active_layer?.endsWith('.Cu') ? options.active_layer : 'F.Cu'),
    newLayer: LEAVE,
    newWidth: LEAVE,
    newVia: LEAVE,
  };
}

/** What Apply and Close sends. */
export function trackEditFields(
  form: TrackEditForm,
  selection: string[],
  sizes: Sizes,
): Fields | Problem {
  const filter: Record<string, unknown> = {
    tracks: form.tracks,
    through_vias: form.through,
    microvias: form.micro,
    blind_vias: form.blind,
    buried_vias: form.buried,
  };
  if (form.netOn) filter.net = form.net;
  if (form.classOn) filter.net_class = form.netClass;
  if (form.layerOn) filter.layer = form.layer;
  for (const [on, text, name] of [
    [form.widthOn, form.width, 'track_width'],
    [form.viaOn, form.viaSize, 'via_diameter'],
  ] as const) {
    if (!on) continue;
    const value = length(text);
    if (typeof value !== 'number') return value;
    filter[name] = value;
  }
  if (form.selectedOnly) filter.selected_items = [...selection];

  let set: unknown = 'net_class';
  if (form.action === 'values') {
    const width = form.newWidth === LEAVE ? undefined : sizes.tracks[Number(form.newWidth)];
    const via = form.newVia === LEAVE ? undefined : sizes.vias[Number(form.newVia)];
    set = {
      ...(form.newLayer === LEAVE ? {} : { layer: form.newLayer }),
      ...(width ? { track_width: width.width } : {}),
      ...(via ? { via_size: via.diameter, via_drill: via.hole } : {}),
    };
  }
  return { command: 'edit_tracks_and_vias', filter, set, include_locked: true };
}

/** The scope's boxes, by the filter's names. */
export const GRAPHIC_SCOPE = [
  ['references', 'Reference designators'],
  ['values', 'Values'],
  ['other_footprint_fields', 'Other footprint fields'],
  ['footprint_graphics', 'Footprint graphic items'],
  ['footprint_text', 'Footprint text items'],
  ['footprint_dimensions', 'Footprint dimensions'],
  ['board_graphics', 'PCB graphic items'],
  ['board_text', 'PCB text items'],
  ['board_dimensions', 'PCB dimensions'],
] as const;

export type GraphicScope = (typeof GRAPHIC_SCOPE)[number][0];

export interface TextEditForm extends SharedFilter {
  scope: Record<GraphicScope, boolean>;
  referenceOn: boolean;
  reference: string;
  footprintOn: boolean;
  footprint: string;
  action: 'values' | 'layer_defaults';
  newLayer: string;
  lineWidth: string;
  textWidth: string;
  textHeight: string;
  thickness: string;
  autoThickness: boolean;
  font: string;
  visible: Tri;
  bold: Tri;
  italic: Tri;
  keepUpright: Tri;
  center: boolean;
}

export function textEditForm(store: BoardStore): TextEditForm {
  const kept = store.dialogMemory.textEdit;
  return {
    referenceOn: false,
    reference: '',
    footprintOn: false,
    footprint: '',
    layerOn: false,
    layer: 'F.SilkS',
    selectedOnly: false,
    action: 'values',
    ...kept,
    scope: Object.fromEntries(
      GRAPHIC_SCOPE.map(([key]) => [key, kept?.scope[key] ?? false]),
    ) as TextEditForm['scope'],
    newLayer: LEAVE,
    lineWidth: LEAVE,
    textWidth: LEAVE,
    textHeight: LEAVE,
    thickness: LEAVE,
    autoThickness: false,
    font: LEAVE,
    visible: 'mixed',
    bold: 'mixed',
    italic: 'mixed',
    keepUpright: 'mixed',
    center: false,
  };
}

export function textEditFields(form: TextEditForm, selection: string[]): Fields | Problem {
  const filter: Record<string, unknown> = { ...form.scope };
  if (form.layerOn) filter.layer = form.layer;
  if (form.referenceOn && form.reference !== '') filter.reference = form.reference;
  if (form.footprintOn && form.footprint !== '') filter.footprint = form.footprint;
  if (form.selectedOnly) filter.selected_items = [...selection];
  if (form.action === 'layer_defaults') {
    return { command: 'edit_text_and_graphics', filter, set: 'layer_defaults', include_locked: true };
  }

  const set: Record<string, unknown> = {};
  if (form.newLayer !== LEAVE) set.layer = form.newLayer;
  const lengths: [string, string][] = [
    ['line_width', form.lineWidth],
    ['text_width', form.textWidth],
    ['text_height', form.textHeight],
    ['text_thickness', form.autoThickness ? LEAVE : form.thickness],
  ];
  for (const [name, text] of lengths) {
    if (text === LEAVE || text.trim() === '') continue;
    const value = length(text);
    if (typeof value !== 'number') return value;
    set[name] = value;
  }
  if (form.autoThickness) set.auto_thickness = true;
  if (form.font !== LEAVE && form.font !== '') set.font = form.font;
  const boxes: [string, Tri][] = [
    ['visible', form.visible],
    ['bold', form.bold],
    ['italic', form.italic],
    ['keep_upright', form.keepUpright],
  ];
  for (const [name, state] of boxes) if (state !== 'mixed') set[name] = state === 'on';
  if (form.center) set.center_on_footprint = true;
  return { command: 'edit_text_and_graphics', filter, set, include_locked: true };
}

/** What to say for the items a global edit left alone, or null for none. */
export function skippedNotice(result: Record<string, unknown>): string | null {
  const skipped = (result.skipped ?? []) as (string | { reason: string })[];
  if (skipped.length === 0) return null;
  const first = skipped.find((s) => typeof s !== 'string') as { reason: string } | undefined;
  return `Some items were left unchanged${first ? `: ${first.reason}` : ''}.`;
}

// Cleanup tracks and vias.

export const CLEANUP_OPTIONS = [
  [
    'delete_shorts',
    'Delete tracks connecting different nets',
    'remove track segments connecting nodes belonging to different nets (short circuit)',
  ],
  [
    'delete_redundant_vias',
    'Delete redundant vias',
    'remove vias on through hole pads and superimposed vias',
  ],
  ['delete_dangling_vias', 'Delete vias connected on only one layer', undefined],
  ['merge_segments', 'Merge co-linear tracks', 'merge aligned track segments, and remove null segments'],
  ['delete_dangling', 'Delete tracks unconnected at one end', 'delete tracks having at least one dangling end'],
  [
    'delete_tracks_in_pads',
    'Delete tracks fully inside pads',
    'Delete tracks that have both start and end positions inside of a pad',
  ],
  ['ignore_zone_fills', 'Clean up against the stored zone fills', 'Zones can’t be refilled here'],
] as const;

export type CleanupOptions = Record<(typeof CLEANUP_OPTIONS)[number][0], boolean>;

export function cleanupOptions(store: BoardStore): CleanupOptions {
  return {
    delete_shorts: true,
    delete_redundant_vias: true,
    delete_dangling_vias: true,
    merge_segments: true,
    delete_dangling: true,
    delete_tracks_in_pads: false,
    ...store.dialogMemory.cleanup,
    // Never kept: the server's refusal of stale fills is skipped only when asked each time.
    ignore_zone_fills: false,
  };
}

export function rememberCleanup(store: BoardStore, options: CleanupOptions): void {
  const { ignore_zone_fills: _, ...kept } = options;
  store.dialogMemory.cleanup = kept;
}

export function cleanupFields(options: CleanupOptions, dryRun = false): Fields {
  return { command: 'cleanup_tracks_and_vias', ...options, ...(dryRun ? { dry_run: true } : {}) };
}

export interface CleanupList {
  /** A dry run is on its way. */
  busy: boolean;
  /** Whether the list is what the options would do, so that OK applies them. */
  built: boolean;
  items: CleanupItem[];
  /** Why the last dry run was refused, or empty. */
  error: string;
}

const NOTHING_BUILT: CleanupList = { busy: false, built: false, items: [], error: '' };

/** The dialog's "Changes to be applied": empty until Build Changes makes a dry run of the
 * options, and again after a change to them. */
export class CleanupPreview {
  readonly list: Writable<CleanupList> = writable(NOTHING_BUILT);
  private asked = 0;

  constructor(private readonly store: BoardStore) {}

  /** Empties the list, as ticking a box does. */
  clear(): void {
    this.asked++;
    this.list.set(NOTHING_BUILT);
  }

  /** Build Changes: fills the list for these options. An answer a later change or press
   * overtook is dropped. */
  async run(options: CleanupOptions): Promise<void> {
    const mine = ++this.asked;
    this.list.set({ ...NOTHING_BUILT, busy: true });
    let next: CleanupList;
    try {
      const result = await this.store.ask(cleanupFields(options, true));
      next = { ...NOTHING_BUILT, built: true, items: (result.items ?? []) as CleanupItem[] };
    } catch (e) {
      next = { ...NOTHING_BUILT, error: e instanceof Error ? e.message : String(e) };
    }
    if (mine === this.asked) this.list.set(next);
  }
}

// Remove unused pads.

export interface UnusedPadsForm {
  vias: boolean;
  pads: boolean;
  selectedOnly: boolean;
  keepOutside: boolean;
}

export function unusedPadsForm(store: BoardStore): UnusedPadsForm {
  return {
    vias: false,
    pads: false,
    selectedOnly: false,
    ...store.dialogMemory.unusedPads,
    // KiCad's constructor ticks it on each opening.
    keepOutside: true,
  };
}

/** What Remove Unused Layers, or Restore All Layers, sends. */
export function unusedPadsFields(
  form: UnusedPadsForm,
  selection: string[],
  restore: boolean,
): Fields {
  return {
    command: 'remove_unused_pads',
    ...(form.selectedOnly ? { ids: [...selection] } : {}),
    vias: form.vias,
    pads: form.pads,
    mode: restore ? 'restore' : form.keepOutside ? 'keep_start_end' : 'remove_all',
    include_locked: true,
  };
}
