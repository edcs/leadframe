// Ported from KiCad: pcbnew/dialogs/dialog_footprint_properties.cpp (DIALOG_FOOTPRINT_PROPERTIES: TransferDataToWindow, Validate, TransferDataFromWindow, OnAddField, OnDeleteField), pcbnew/pcb_fields_grid_table.cpp (PCB_FIELDS_GRID_TABLE: the columns shown, a mandatory field's name), common/template_fieldnames.cpp (GetUserFieldName), common/widgets/margin_offset_binder.cpp (MARGIN_OFFSET_BINDER: parseInput, formatValue), common/widgets/unit_binder.cpp (UNIT_BINDER::Validate), common/gr_text.cpp (ClampTextPenSize) and 3d-viewer/dialogs/panel_preview_3d_model.cpp (PANEL_PREVIEW_3D_MODEL: the model's values, the sign of a rotation, normalizeRotation) @ 97647cd
// Deliberate differences: OK sends what changed as one batch, conditional on the revision the dialog opened at; refused because the board changed elsewhere, the next OK goes on the newer revision if the footprint is as it was. A field's name can't be changed once it is added, as `set_properties` has no name. A new field's sizes are blank until typed, and are then the board's defaults. Solder mask expansion, the mask bridges box and the jumper groups are left out, as v0 can't read or set them on a footprint. Text a number field refuses stops OK, where KiCad reads what it can of it. A 3D model left without a file name is dropped.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the footprint properties dialog holds, and the commands its OK sends.
import type { FootprintModel } from './api';
import type { BoardStore, Described, EditStart, Fields, ViewerLike } from './stores';
import { formatNumber, parseValue, UNIT_OF, type ValueKind } from './units';

/** One row of the fields grid. */
export interface FieldRow {
  /** The field's item, or null for one added in the dialog. */
  id: string | null;
  name: string;
  mandatory: boolean;
  text: string;
  visible: boolean;
  width: string;
  height: string;
  thickness: string;
  layer: string;
}

export type Vector = [string, string, string];

/** One row of the 3D model list, as typed. */
export interface ModelRow {
  /** The model the row began as, whose numbers an untouched value keeps. */
  from: FootprintModel;
  filename: string;
  show: boolean;
  /** Per cent. */
  opacity: string;
  offset: Vector;
  scale: Vector;
  /** As KiCad shows it: the opposite of the board file's. */
  rotation: Vector;
}

export interface FootprintForm {
  /** The footprint. */
  id: string;
  /** The side it was on when the dialog opened. */
  openedSide: string;
  fields: FieldRow[];
  /** The items of the fields taken out. */
  removed: string[];
  /** The layers a field can be on. */
  layers: string[];
  x: string;
  y: string;
  orientation: string;
  side: string;
  height: string;
  locked: boolean;
  type: string;
  noSim: boolean;
  boardOnly: boolean;
  dnp: boolean;
  noBom: boolean;
  noPos: boolean;
  clearance: string;
  paste: string;
  /** The footprint's paste margin and ratio, which `paste` shows together. */
  pasteWas: Paste;
  zone: string;
  libraryLink: string;
  models: ModelRow[];
}

export interface Paste {
  margin: number | null;
  ratio: number | null;
}

/** `Zone Connection Style`'s values, under the names the dialog gives them. */
export const ZONE_CHOICES = [
  { value: 'Inherited', label: 'Use zone setting' },
  { value: 'Solid', label: 'Solid' },
  { value: 'Thermal reliefs', label: 'Thermal relief' },
  { value: 'None', label: 'None' },
];

export const FOOTPRINT_TYPES = ['Through hole', 'SMD', 'Unspecified'];

const TEXT_MIN_MM = 0.001;
const TEXT_MAX_MM = 250;

const valuesOf = (detail: Described) =>
  new Map((detail.properties ?? []).map((p) => [p.name, p.value]));

const number = (text: string, kind: ValueKind = 'length') => parseValue(text, kind, UNIT_OF[kind]);

/** The footprint as the board has it, positions and angles in the frame. */
export function readFootprint(
  viewer: ViewerLike,
  id: string,
  frame: EditStart['frame'],
): FootprintForm {
  const detail = viewer.describe(id, JSON.stringify(frame));
  const values = valuesOf(detail);
  const text = (name: string) => values.get(name) ?? '';
  const on = (name: string) => text(name) === 'true';
  const optional = (name: string) => (values.has(name) ? Number(values.get(name)) : null);

  let layers: string[] = [];
  const fields = [...(detail.fields ?? [])]
    .sort((a, b) => Number(b.mandatory) - Number(a.mandatory))
    .map(({ id, name, mandatory }): FieldRow => {
      const field = valuesOf(viewer.describe(id, ''));
      const of = (property: string) => field.get(property) ?? '';
      if (layers.length === 0) {
        const info = viewer.describe_properties(id, '').properties.find((p) => p.name === 'Layer');
        layers = info?.choices ?? [];
      }
      return {
        id,
        name,
        mandatory,
        text: of('Text'),
        visible: of('Visible') === 'true',
        width: of('Width'),
        height: of('Height'),
        // An automatic thickness is none, where the property is the pen it draws with.
        thickness: of('Auto Thickness') === 'true' ? '0' : of('Thickness'),
        layer: of('Layer'),
      };
    });

  const pasteWas: Paste = {
    margin: optional('Solderpaste Margin Override'),
    ratio: optional('Solderpaste Margin Ratio Override'),
  };
  return {
    id,
    openedSide: text('Layer'),
    fields,
    removed: [],
    layers,
    x: text('Position X'),
    y: text('Position Y'),
    orientation: text('Orientation'),
    side: text('Layer'),
    height: Number(text('Height')) === 0 ? '' : text('Height'),
    locked: on('Locked'),
    type: text('Footprint Type'),
    noSim: on('Exclude From Simulation'),
    boardOnly: on('Not in Schematic'),
    dnp: on('Do not Populate'),
    noBom: on('Exclude From Bill of Materials'),
    noPos: on('Exclude From Position Files'),
    clearance: text('Clearance Override'),
    paste: formatPaste(pasteWas),
    pasteWas,
    zone: text('Zone Connection Style'),
    libraryLink: text('Library Link'),
    models: (detail.models ?? []).map(modelRow),
  };
}

// The fields grid.

/** KiCad's Add Field: a hidden field on the fabrication layer of the footprint's side. */
export function addField(form: FootprintForm): void {
  form.fields.push({
    id: null,
    name: `Field${form.fields.length}`,
    mandatory: false,
    text: '',
    visible: false,
    width: '',
    height: '',
    thickness: '',
    layer: fabLayer(form),
  });
}

/** The layer a new field starts on: the side as opened, as a flip made with the same OK
 * comes after the field is added. */
const fabLayer = (form: FootprintForm) => (form.openedSide === 'B.Cu' ? 'B.Fab' : 'F.Fab');

/** Takes a row out of the grid, or says why it can't be. */
export function deleteField(form: FootprintForm, row: number): string {
  const field = form.fields[row];
  if (!field) return '';
  if (field.mandatory) {
    const count = form.fields.filter((f) => f.mandatory).length;
    return `The first ${count} fields are mandatory.`;
  }
  if (field.id !== null) form.removed.push(field.id);
  form.fields.splice(row, 1);
  return '';
}

// The solder paste clearance: a distance, a percentage, or both.

const PASTE_REFUSED =
  'Solder paste clearance could not be parsed as a distance and/or percentage offset.';

/** The margin in mm and the ratio a text gives, or null for text that gives neither. */
export function parsePaste(text: string): Paste | null {
  const input = text.trim();
  const out: Paste = { margin: null, ratio: null };
  if (input === '') return out;
  // A sign after a term is an operator between two terms.
  let normal = '';
  let operator = true;
  for (const ch of input) {
    const sign = ch === '+' || ch === '-';
    normal += sign && !operator ? ` ${ch} ` : ch;
    operator = sign;
  }
  let sign = 1;
  for (const term of normal.split(' ').filter((t) => t !== '')) {
    if (term === '+' || term === '-') {
      sign = term === '+' ? 1 : -1;
      continue;
    }
    if (term.endsWith('%')) {
      const part = term.slice(0, -1).trim();
      if (part === '' || !Number.isFinite(Number(part))) return null;
      out.ratio = (out.ratio ?? 0) + (sign * Number(part)) / 100;
    } else {
      const value = number(term);
      if (value === null) return null;
      out.margin = (out.margin ?? 0) + sign * value;
    }
    sign = 1;
  }
  return out.margin === null && out.ratio === null ? null : out;
}

export function formatPaste({ margin, ratio }: Paste): string {
  let out = margin !== null && margin !== 0 ? formatNumber(margin, 'length') : '';
  if (ratio !== null && Math.abs(ratio) > 1e-9) {
    const percent = Number((ratio * 100).toPrecision(4));
    if (out === '') out = `${percent}%`;
    else out += percent >= 0 ? ` + ${percent}%` : ` - ${-percent}%`;
  } else if (margin === 0) {
    out = '0';
  }
  return out;
}

// The 3D models.

/** A value as the 3D model page shows it. */
const shown = (v: number) => formatNumber(v + 0, 'number');

const vector = (v: number[]): Vector => [shown(v[0]), shown(v[1]), shown(v[2])];

function modelRow(model: FootprintModel): ModelRow {
  const full = {
    filename: model.filename,
    show: model.show ?? true,
    opacity: model.opacity ?? 1,
    offset: model.offset ?? [0, 0, 0],
    scale: model.scale ?? [1, 1, 1],
    rotation: model.rotation ?? [0, 0, 0],
  } as Required<FootprintModel>;
  return {
    from: full,
    filename: full.filename,
    show: full.show,
    opacity: shown(full.opacity * 100),
    offset: vector(full.offset),
    scale: vector(full.scale),
    rotation: vector(full.rotation.map((v) => -v)),
  };
}

export function addModel(form: FootprintForm): void {
  form.models.push(modelRow({ filename: '' }));
}

export function removeModel(form: FootprintForm, row: number): void {
  form.models.splice(row, 1);
}

/** (-180, 180], as `EDA_ANGLE::Normalize180` has it. */
function normalize180(angle: number): number {
  const turned = angle % 360;
  return turned <= -180 ? turned + 360 : turned > 180 ? turned - 360 : turned;
}

interface Problem {
  error: string;
}

const notANumber = (text: string): Problem => ({ error: `“${text}” is not a number.` });

/** The list `set_footprint_models` takes. */
export function modelsOf(form: FootprintForm): FootprintModel[] | Problem {
  const out: FootprintModel[] = [];
  let refused: string | null = null;
  const read = (
    text: string,
    was: number,
    shownAs: string,
    give: (v: number) => number,
    kind: ValueKind = 'number',
  ) => {
    if (text === shownAs) return was;
    const value = number(text, kind);
    if (value === null) refused ??= text;
    return give(value ?? 0) + 0;
  };
  for (const row of form.models) {
    if (row.filename === '') continue;
    const from = row.from as Required<FootprintModel>;
    const before = modelRow(from);
    const triple = (
      key: 'offset' | 'scale' | 'rotation',
      kind: ValueKind,
      give: (v: number) => number = (v) => v,
    ) =>
      [0, 1, 2].map((i) => read(row[key][i], from[key][i], before[key][i], give, kind)) as [
        number,
        number,
        number,
      ];
    out.push({
      filename: row.filename,
      show: row.show,
      opacity: read(row.opacity, from.opacity, before.opacity, (v) =>
        Math.min(Math.max(v / 100, 0), 1),
      ),
      offset: triple('offset', 'length'),
      scale: triple('scale', 'number'),
      rotation: triple('rotation', 'angle', (v) => -normalize180(v)),
    });
  }
  return refused === null ? out : notANumber(refused);
}

// OK.

/** Whether two texts of a field say different things. */
function differs(a: string, b: string, kind: ValueKind = 'length'): boolean {
  if (a === b) return false;
  if (a.trim() === '' || b.trim() === '') return true;
  const value = number(a, kind);
  return value === null || value !== number(b, kind);
}

/** KiCad's `Validate` of one row: why it can't be, with the value it offers in its place. */
function checkField(field: FieldRow): string {
  if (field.id === null && field.name.trim() === '') return 'Fields must have a name.';
  for (const [key, what] of [
    ['width', 'width'],
    ['height', 'height'],
  ] as const) {
    if (field[key] === '' && field.id === null) continue;
    const value = number(field[key]);
    if (value === null) return notANumber(field[key]).error;
    if (value < TEXT_MIN_MM) {
      field[key] = String(TEXT_MIN_MM);
      return `Text ${what} must be at least ${TEXT_MIN_MM} mm.`;
    }
    if (value > TEXT_MAX_MM) {
      field[key] = String(TEXT_MAX_MM);
      return `Text ${what} must be at most ${TEXT_MAX_MM} mm.`;
    }
  }
  if (field.thickness === '') return '';
  const thickness = number(field.thickness);
  if (thickness === null) return notANumber(field.thickness).error;
  const [width, height] = [field.width, field.height].map((t) => (t === '' ? null : number(t)));
  if (width === null || height === null) return '';
  // In whole nanometres, as KiCad clamps.
  const most = Math.round(Math.min(width, height) * 1e6 * 0.25) / 1e6;
  if (thickness <= most) return '';
  field.thickness = formatNumber(most, 'length');
  return `Text thickness is too large for the text size.\nIt will be clamped at ${field.thickness} mm.`;
}

/** The row's properties that differ from what it had, or from nothing for a new row. */
function fieldProperties(field: FieldRow, was: FieldRow | undefined): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (was ? field.text !== was.text : true) out.Text = field.text;
  if (was ? differs(field.thickness, was.thickness) : field.thickness !== '') {
    out.Thickness = number(field.thickness);
  }
  if (field.visible !== (was?.visible ?? false)) out.Visible = field.visible;
  if (was ? differs(field.width, was.width) : field.width !== '') out.Width = number(field.width);
  if (was ? differs(field.height, was.height) : field.height !== '') {
    out.Height = number(field.height);
  }
  return out;
}

const BOOLS = [
  ['locked', 'Locked'],
  ['boardOnly', 'Not in Schematic'],
  ['noPos', 'Exclude From Position Files'],
  ['noBom', 'Exclude From Bill of Materials'],
  ['noSim', 'Exclude From Simulation'],
  ['dnp', 'Do not Populate'],
] as const;

/** The commands that make the board's footprint, `was`, what the form says; none when it
 * says nothing new. A value too large or small is corrected in the form and refused. */
export function footprintCommands(was: FootprintForm, form: FootprintForm): Fields[] | Problem {
  const { id } = was;
  for (const field of form.fields) {
    const error = checkField(field);
    if (error) return { error };
  }

  const properties: Record<string, unknown> = {};
  let refused: string | null = null;
  const length = (text: string, kind: ValueKind = 'length') => {
    const value = number(text, kind);
    if (value === null) refused ??= text;
    return value;
  };

  if (form.clearance !== '' && (number(form.clearance) ?? 0) < 0) {
    return { error: 'Pad clearance must be at least 0 mm.' };
  }
  const paste = parsePaste(form.paste);
  if (paste === null) return { error: PASTE_REFUSED };

  if (differs(form.x, was.x)) properties['Position X'] = length(form.x);
  if (differs(form.y, was.y)) properties['Position Y'] = length(form.y);
  for (const [key, name] of BOOLS) if (form[key] !== was[key]) properties[name] = form[key];
  if (differs(form.orientation, was.orientation, 'angle')) {
    properties.Orientation = length(form.orientation, 'angle');
  }
  if (differs(form.height, was.height)) properties.Height = length(form.height);
  if (form.type !== was.type) properties['Footprint Type'] = form.type;
  if (differs(form.clearance, was.clearance)) {
    properties['Clearance Override'] = form.clearance === '' ? null : length(form.clearance);
  }
  const before = parsePaste(was.paste);
  if (paste.margin !== before?.margin || paste.ratio !== before?.ratio) {
    if (paste.margin !== was.pasteWas.margin) {
      properties['Solderpaste Margin Override'] = paste.margin;
    }
    if (paste.ratio !== was.pasteWas.ratio) {
      properties['Solderpaste Margin Ratio Override'] = paste.ratio;
    }
  }
  if (form.zone !== was.zone) properties['Zone Connection Style'] = form.zone;
  if (refused !== null) return notANumber(refused);

  const models = modelsOf(form);
  if ('error' in models) return models;

  const set = (ids: string[], properties: Record<string, unknown>): Fields => ({
    command: 'set_properties',
    ids,
    properties,
    // KiCad's dialog edits a locked footprint.
    include_locked: true,
  });
  const commands: Fields[] = [];
  if (Object.keys(properties).length > 0) commands.push(set([id], properties));

  const rows = new Map(was.fields.map((f) => [f.id, f]));
  const added: Record<string, unknown>[] = [];
  for (const field of form.fields) {
    const old = field.id === null ? undefined : rows.get(field.id);
    const changed = fieldProperties(field, old);
    const layer = old?.layer ?? fabLayer(form);
    if (field.layer !== layer) changed.Layer = field.layer;
    if (field.id === null) {
      added.push({ kind: 'field', parent: id, properties: { Name: field.name, ...changed } });
    } else if (Object.keys(changed).length > 0) {
      commands.push(set([field.id], changed));
    }
  }
  // First, so that a new field can take a removed one's name.
  if (form.removed.length > 0) {
    commands.push({
      command: 'delete_items',
      ids: [...form.removed],
      include_locked: true,
      remove_fields: true,
    });
  }
  if (added.length > 0) commands.push({ command: 'add_items', items: added });
  // KiCad flips the footprint, its fields with it, after the grid's values are in.
  if (form.side !== was.side) commands.push(set([id], { Layer: form.side }));
  if (JSON.stringify(models) !== JSON.stringify(modelsOf(was))) {
    commands.push({ command: 'set_footprint_models', id, models });
  }
  return commands;
}

/** Whether the board's footprint, its fields and its models are still what `was` read. */
function unchanged(viewer: ViewerLike, was: FootprintForm, frame: EditStart['frame']): boolean {
  try {
    return JSON.stringify(readFootprint(viewer, was.id, frame)) === JSON.stringify(was);
  } catch {
    // It is gone.
    return false;
  }
}

/** For an OK refused because the board moved on: the edit the next one goes on, and what to
 * say. A footprint as the dialog read it moves the edit to the newest revision, in the frame
 * the values were typed in; a changed one keeps the edit, so OK stays refused. */
export function rebaseFootprint(
  store: BoardStore,
  was: FootprintForm,
  edit: EditStart,
): { edit: EditStart; message: string } {
  if (!unchanged(store.viewer, was, edit.frame)) {
    const message = 'The footprint changed while you were editing. Cancel and open it again.';
    return { edit, message };
  }
  const next = { ...store.startEdit(), frame: edit.frame };
  store.endEdit(edit);
  const message =
    'The board changed elsewhere while you were editing. Your values are kept: press OK again to apply them.';
  return { edit: next, message };
}

/** The dialog's OK. Nothing changed closes it; anything else is one batch on the revision
 * the dialog opened at. */
export async function submitFootprint(
  store: BoardStore,
  was: FootprintForm,
  form: FootprintForm,
  edit: EditStart,
  stale?: () => string,
): Promise<boolean> {
  const commands = footprintCommands(was, form);
  if (!Array.isArray(commands)) {
    store.dialogError(commands.error);
    return false;
  }
  if (commands.length === 0) {
    store.closeDialog();
    return true;
  }
  const { origin, y_up } = edit.frame;
  const framed = (origin ?? 'page') === 'page' && !y_up ? {} : { frame: edit.frame };
  const ids = [was.id, ...was.fields.flatMap((f) => (f.id === null ? [] : [f.id]))];
  return store.submitDialog({ command: 'batch', commands, ...framed }, ids, edit, stale);
}
