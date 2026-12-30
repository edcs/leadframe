// Ported from KiCad: pcbnew/dialogs/panel_zone_properties.cpp (PANEL_ZONE_PROPERTIES: TransferZoneSettingsToWindow, AcceptOptions), pcbnew/dialogs/dialog_copper_zones.cpp, pcbnew/dialogs/dialog_non_copper_zones_properties.cpp (TransferDataToWindow, TransferDataFromWindow and the hatch defaults), pcbnew/dialogs/dialog_rule_area_properties.cpp (TransferDataToWindow, TransferDataFromWindow), pcbnew/edit_zone_helpers.cpp (PCB_EDIT_FRAME::Edit_Zone_Params) and pcbnew/board.cpp (BOARD::GetUniqueZoneName) @ 97647cd
// Deliberate differences: OK sends the settings that changed as one command, conditional on the revision the dialog opened at, and nothing for no change, a rule area aside, whose priority the server sets to 0 as KiCad's OK does. The server checks the limits, so a refused value keeps the dialog open with its message. The source of a placement area is typed, where KiCad lists the board's sheet names, component classes and groups. A copper zone dialog edits one zone, with no list of the board's zones, no priority order and no fill preview. A copper thieving zone has no dialog, as in KiCad.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the three zone dialogs hold, and the command their OK sends.
import type { ZoneSettings } from './api';
import { rebaseDialog } from './dialogs';
import type { BoardStore, EditStart, ViewerLike } from './stores';
import { parseValue, UNIT_OF, type ValueKind } from './units';

export type ZoneKind = 'copper' | 'graphic' | 'rule';

export const ZONE_DIALOGS: Record<ZoneKind, string> = {
  copper: 'copperZoneProperties',
  graphic: 'nonCopperZoneProperties',
  rule: 'ruleAreaProperties',
};

/** `Edit_Zone_Params`' status line for a thieving zone. */
export const THIEVING = 'Edit copper-thieving parameters in the Properties panel.';

export function zoneKind(settings: ZoneSettings): ZoneKind {
  if (settings.keep_out) return 'rule';
  return settings.net === undefined || settings.net === null ? 'graphic' : 'copper';
}

export const OUTLINE_CHOICES = [
  { value: 'line', label: 'Line' },
  { value: 'hatched', label: 'Hatched' },
  { value: 'fully_hatched', label: 'Fully hatched' },
];

export const SMOOTHING_CHOICES = [
  { value: 'none', label: 'None' },
  { value: 'chamfer', label: 'Chamfer' },
  { value: 'fillet', label: 'Fillet' },
];

export const CONNECTION_CHOICES = [
  { value: 'solid', label: 'Solid' },
  { value: 'thermal_reliefs', label: 'Thermal reliefs' },
  { value: 'thermal_reliefs_pth', label: 'Reliefs for PTH' },
  { value: 'none', label: 'None' },
];

export const ISLAND_CHOICES = [
  { value: 'always', label: 'Always' },
  { value: 'never', label: 'Never' },
  { value: 'below_area_limit', label: 'Below area limit' },
];

export const KEEP_OUTS = [
  ['tracks', 'Keep out tracks'],
  ['vias', 'Keep out vias'],
  ['pads', 'Keep out pads'],
  ['zone_fills', 'Keep out zone fills'],
  ['footprints', 'Keep out footprints'],
] as const;

export const PLACEMENT_CHOICES = [
  { value: 'sheet_name', label: 'Place items from sheet:' },
  { value: 'component_class', label: 'Place items matching component class:' },
  { value: 'group', label: 'Place items in group:' },
  { value: 'design_block', label: 'Place items in design block:' },
] as const;

export interface ZoneForm {
  id: string;
  kind: ZoneKind;
  /** The layers the dialog has boxes for, with the board's names for them. */
  choices: { value: string; label: string }[];
  layers: string[];
  name: string;
  locked: boolean;
  outline: string;
  pitch: string;
  smoothing: string;
  radius: string;
  minWidth: string;
  hatched: boolean;
  orientation: string;
  hatchWidth: string;
  hatchGap: string;
  level: string;
  amount: string;
  net: string;
  clearance: string;
  connection: string;
  thermalGap: string;
  spokeWidth: string;
  islands: string;
  area: string;
  offsets: { layer: string; x: string; y: string }[];
  keepOut: Record<(typeof KEEP_OUTS)[number][0], boolean>;
  placement: { enabled: boolean; type: string; source: string };
}

const number = (text: string, kind: ValueKind = 'length') => parseValue(text, kind, UNIT_OF[kind]);
const text = (value: number | null | undefined) => (value == null ? '' : String(value));

export function readZone(viewer: ViewerLike, id: string, frame: EditStart['frame']): ZoneForm {
  const s = viewer.describe(id, JSON.stringify(frame)).zone_settings;
  if (!s) throw new Error(`${id} has no zone settings`);
  const kind = zoneKind(s);
  const layers = s.layers ?? [];
  const choices = viewer
    .layers()
    .map((l) => ({ value: l.canonical, label: l.name }))
    .filter((l) => kind === 'rule' || l.value.endsWith('.Cu') === (kind === 'copper'));
  return {
    id,
    kind,
    choices,
    layers: [...layers],
    name: s.name ?? '',
    locked: s.locked ?? false,
    outline: s.outline_display ?? 'hatched',
    pitch: text(s.hatch_pitch_mm),
    smoothing: s.corner_smoothing ?? 'none',
    radius: text(s.corner_radius_mm),
    minWidth: text(s.min_width_mm),
    hatched: s.fill_mode === 'hatch',
    orientation: text(s.hatch_orientation_deg),
    hatchWidth: text(s.hatch_width_mm),
    hatchGap: text(s.hatch_gap_mm),
    level: text(s.hatch_smoothing_level),
    amount: text(s.hatch_smoothing_amount),
    net: s.net ?? '',
    clearance: text(s.clearance_mm),
    connection: s.pad_connection ?? 'thermal_reliefs',
    thermalGap: text(s.thermal_gap_mm),
    spokeWidth: text(s.spoke_width_mm),
    islands: s.island_removal ?? 'always',
    area: text(s.min_island_area_mm2),
    offsets: layers
      .filter((l) => l.endsWith('.Cu'))
      .map((layer) => {
        const o = s.hatch_offsets?.find((h) => h.layer === layer);
        return { layer, x: text(o?.x_mm ?? 0), y: text(o?.y_mm ?? 0) };
      }),
    keepOut: {
      tracks: false,
      vias: false,
      pads: false,
      zone_fills: false,
      footprints: false,
      ...s.keep_out,
    },
    placement: {
      enabled: s.placement?.enabled ?? false,
      type: s.placement?.source_type ?? 'sheet_name',
      source: s.placement?.source ?? '',
    },
  };
}

/** `DIALOG_NON_COPPER_ZONES_EDITOR`: a zone just hatched gets a size that can be. */
export function setHatched(form: ZoneForm, hatched: boolean): void {
  form.hatched = hatched;
  if (!hatched) return;
  const min = number(form.minWidth) ?? 0;
  const at = (value: string, times: number, least: number) =>
    (number(value) ?? 0) > 0 ? value : String(Math.max(min * times, least));
  form.hatchWidth = at(form.hatchWidth, 4, 1);
  form.hatchGap = at(form.hatchGap, 6, 1.5);
}

/** `MakeUniqueZoneName` against the board's other zones. */
function uniqueName(viewer: ViewerLike, id: string, name: string): string {
  if (name === '') return name;
  const found = viewer.find(JSON.stringify({ kinds: ['zone'] }), '{}');
  const used = new Set(
    found.items
      .filter((z) => z.id !== id)
      .map((z) => viewer.describe(z.id, '').properties?.find((p) => p.name === 'Name')?.value),
  );
  if (!used.has(name)) return name;
  const root = name.replace(/_\d+$/, '');
  let i = 1;
  while (used.has(`${root}_${i}`)) i++;
  return `${root}_${i}`;
}

type Problem = { error: string };

/** The settings the form changes, or why it can't be sent; none of them is null. */
export function zoneChanges(
  viewer: ViewerLike,
  was: ZoneForm,
  form: ZoneForm,
): ZoneSettings | Problem {
  const out: ZoneSettings = {};
  let refused: string | null = null;
  const value = (t: string, kind: ValueKind = 'length') => {
    const parsed = number(t, kind);
    if (parsed === null) refused ??= t;
    return parsed ?? 0;
  };
  const length = (t: string, before: string, kind: ValueKind = 'length') =>
    t === before || (number(t, kind) !== null && number(t, kind) === number(before, kind))
      ? undefined
      : value(t, kind);
  const set = <K extends keyof ZoneSettings>(key: K, v: ZoneSettings[K] | undefined) => {
    if (v !== undefined) out[key] = v;
  };
  const pick = <T>(v: string, before: string) => (v === before ? undefined : (v as T));

  if (form.layers.length === 0) return { error: 'No layer selected.' };
  if ([...form.layers].sort().join() !== [...was.layers].sort().join()) out.layers = form.layers;
  if (form.name !== was.name) out.name = uniqueName(viewer, form.id, form.name);
  if (form.locked !== was.locked) out.locked = form.locked;
  set('outline_display', pick(form.outline, was.outline));
  set('hatch_pitch_mm', length(form.pitch, was.pitch));
  set('corner_smoothing', pick(form.smoothing, was.smoothing));
  if (form.smoothing !== 'none') set('corner_radius_mm', length(form.radius, was.radius));
  // With no smoothing there is no radius; a rule area has neither.
  else if (was.radius !== '' && number(was.radius) !== 0) out.corner_radius_mm = 0;
  set('min_width_mm', length(form.minWidth, was.minWidth));
  if (form.hatched !== was.hatched) out.fill_mode = form.hatched ? 'hatch' : 'solid';
  if (form.hatched) {
    const angle = length(form.orientation, was.orientation, 'angle');
    // `Normalize180`.
    if (angle !== undefined) out.hatch_orientation_deg = angle - 360 * Math.ceil((angle - 180) / 360);
    set('hatch_width_mm', length(form.hatchWidth, was.hatchWidth));
    set('hatch_gap_mm', length(form.hatchGap, was.hatchGap));
    if (form.level !== was.level) out.hatch_smoothing_level = Math.trunc(value(form.level, 'number'));
    set('hatch_smoothing_amount', length(form.amount, was.amount, 'number'));
    if (JSON.stringify(form.offsets) !== JSON.stringify(was.offsets)) {
      out.hatch_offsets = form.offsets
        .filter((o) => form.layers.includes(o.layer))
        .map((o) => ({ layer: o.layer, x_mm: value(o.x), y_mm: value(o.y) }))
        .filter((o) => o.x_mm !== 0 || o.y_mm !== 0);
    }
  }
  set('net', pick(form.net, was.net));
  set('clearance_mm', length(form.clearance, was.clearance));
  set('pad_connection', pick(form.connection, was.connection));
  set('thermal_gap_mm', length(form.thermalGap, was.thermalGap));
  set('spoke_width_mm', length(form.spokeWidth, was.spokeWidth));
  // With no net there is nothing for an island to be cut off from.
  const islands = form.choices.length && form.net === '' && out.net !== undefined ? 'never' : form.islands;
  set('island_removal', pick(islands, was.islands));
  if (islands === 'below_area_limit') set('min_island_area_mm2', length(form.area, was.area, 'area'));
  if (JSON.stringify(form.keepOut) !== JSON.stringify(was.keepOut)) out.keep_out = form.keepOut;
  if (JSON.stringify(form.placement) !== JSON.stringify(was.placement)) {
    out.placement = {
      enabled: form.placement.enabled,
      source_type: form.placement.type as NonNullable<ZoneSettings['placement']>['source_type'],
      source: form.placement.source,
    };
  }
  return refused === null ? out : { error: `${refused} isn't a number` };
}

function unchanged(viewer: ViewerLike, was: ZoneForm, frame: EditStart['frame']): boolean {
  try {
    return JSON.stringify(readZone(viewer, was.id, frame)) === JSON.stringify(was);
  } catch {
    // It is gone.
    return false;
  }
}

/** For an OK refused because the board moved on: see `rebaseDialog`. */
export function rebaseZone(
  store: BoardStore,
  was: ZoneForm,
  edit: EditStart,
): { edit: EditStart; message: string } {
  return rebaseDialog(store, edit, unchanged(store.viewer, was, edit.frame), 'zone');
}

/** The dialog's OK. */
export async function submitZone(
  store: BoardStore,
  was: ZoneForm,
  form: ZoneForm,
  edit: EditStart,
  stale?: () => string,
): Promise<boolean> {
  const settings = zoneChanges(store.viewer, was, form);
  if ('error' in settings) {
    store.dialogError(settings.error as string);
    return false;
  }
  // A rule area's command goes even with nothing changed, as KiCad's OK sets its priority to 0.
  if (Object.keys(settings).length === 0 && was.kind !== 'rule') {
    store.closeDialog();
    return true;
  }
  return store.submitDialog(
    { command: 'set_zone_settings', id: was.id, settings, include_locked: true },
    [was.id],
    edit,
    stale,
  );
}
