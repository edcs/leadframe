// Ported from KiCad: pcbnew/dialogs/dialog_pad_properties.cpp (DIALOG_PAD_PROPERTIES: initValues, PadTypeSelected, updatePadLayersList, UpdateLayersDropdown, afterPadstackModeChanged, onPadShapeSelection, updateHoleControls, transferDataToPad, TransferDataFromWindow), pcbnew/pad.cpp (PTHMask, SMDMask, ConnSMDMask, UnplatedHoleMask, ApertureMask) and pcbnew/pad_utils.cpp (GetDefaultIpcRoundingRatio) @ 97647cd
// Deliberate differences: OK sends what changed as one batch, conditional on the revision the dialog opened at, and nothing for no change; refused because the board changed elsewhere, the next OK goes on the newer revision if the pad is as it was. The pad is shown as it lies on the board, where KiCad mirrors a pad of a flipped footprint to the front and gives its orientation in the footprint. Teardrops, backdrills, post-machining, the pad to die delay, the shape a custom pad takes in zones and a custom shape's primitives are left out. Text a number field refuses stops OK, where KiCad reads what it can of it. A trapezoid delta larger than the pad isn't clamped; the pad check refuses it. KiCad's warnings on OK aren't shown.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the pad properties dialog holds, and the commands its OK sends.
import type { PadStack, PadStackLayer, PadStackMode } from './api';
import { rebaseDialog } from './dialogs';
import { formatPaste, parsePaste, PASTE_REFUSED, type Paste } from './footprint';
import type { BoardStore, Described, EditStart, Fields, ViewerLike } from './stores';
import { formatNumber, parseValue, UNIT_OF, type ValueKind } from './units';

export const PAD_TYPE_CHOICES = [
  { value: 'pth', label: 'Through-hole', property: 'Through-hole' },
  { value: 'smd', label: 'SMD', property: 'SMD' },
  { value: 'conn', label: 'Edge Connector', property: 'Edge connector' },
  { value: 'npth', label: 'NPTH, Mechanical', property: 'NPTH, mechanical' },
  { value: 'aperture', label: 'SMD Aperture', property: 'SMD' },
  { value: 'copper', label: 'Copper Only', property: 'Non-component' },
] as const;

export type PadType = (typeof PAD_TYPE_CHOICES)[number]['value'];

export const SHAPE_CHOICES = [
  { value: 'circle', label: 'Circular' },
  { value: 'oval', label: 'Oval' },
  { value: 'rectangle', label: 'Rectangular' },
  { value: 'trapezoid', label: 'Trapezoidal' },
  { value: 'roundrect', label: 'Rounded rectangle' },
  { value: 'chamfered', label: 'Chamfered rectangle' },
  { value: 'mixed', label: 'Chamfered with other corners rounded' },
  { value: 'custom_circle', label: 'Custom (circular base)' },
  { value: 'custom_rect', label: 'Custom (rectangular base)' },
] as const;

export type ShapeChoice = (typeof SHAPE_CHOICES)[number]['value'];

export const FAB_CHOICES = [
  { value: 'None', label: 'None' },
  { value: 'BGA pad', label: 'BGA pad' },
  { value: 'Fiducial, local to footprint', label: 'Fiducial, local to footprint' },
  { value: 'Fiducial, global to board', label: 'Fiducial, global to board' },
  { value: 'Test point pad', label: 'Test point pad' },
  { value: 'Heatsink pad', label: 'Heatsink pad' },
  { value: 'Mechanical pad', label: 'Mechanical' },
  { value: 'Castellated pad', label: 'Castellated pad (TH only)' },
  { value: 'Press-fit pad', label: 'Press-fit (round TH only)' },
];

export const PAD_ZONE_CHOICES = [
  { value: 'Inherited', label: 'From parent footprint' },
  { value: 'Solid', label: 'Solid' },
  { value: 'Thermal reliefs', label: 'Thermal relief' },
  { value: 'None', label: 'None' },
];

export const SIM_CHOICES = ['None', 'Source', 'Sink'];

/** The layers the dialog has a box for, in its order. */
export const TECH_LAYERS = [
  'F.Adhes',
  'B.Adhes',
  'F.Paste',
  'B.Paste',
  'F.SilkS',
  'B.SilkS',
  'F.Mask',
  'B.Mask',
  'Dwgs.User',
  'Eco1.User',
  'Eco2.User',
];

/** The trapezoid axes, by the side of the delta each one sets. */
export const TRAP_AXES = [
  { value: 'x', label: 'Horizontal' },
  { value: 'y', label: 'Vertical' },
] as const;

export const MODE_CHOICES: { value: PadStackMode; label: string }[] = [
  { value: 'normal', label: 'Normal' },
  { value: 'front_inner_back', label: 'Front/Inner/Back' },
  { value: 'custom', label: 'Custom' },
];

const LAYER_MODES = [
  'All copper layers',
  'Front, back and connected layers',
  'Connected layers only',
];

/** `DEFAULT_PAD_DRILL_DIAMETER_MM`: 30 mils. */
const DEFAULT_DRILL = '0.762';

export interface Corners {
  top_left: boolean;
  top_right: boolean;
  bottom_left: boolean;
  bottom_right: boolean;
}

/** One copper layer's shape, as typed. */
export interface ShapeForm {
  choice: ShapeChoice;
  width: string;
  height: string;
  /** The axis the trapezoid's delta changes. */
  trapAxis: 'x' | 'y';
  trapDelta: string;
  /** Per cent of the shorter side. */
  corner: string;
  chamfer: string;
  corners: Corners;
  offset: boolean;
  offsetX: string;
  offsetY: string;
}

export interface PadForm {
  id: string;
  /** The footprint the pad is in, as the dialog's first line says. */
  status: string;
  /** The board's copper layers, front to back. */
  copperLayers: string[];
  /** The board's name for each layer, by its canonical name. */
  layerNames: Record<string, string>;
  type: PadType;
  number: string;
  net: string;
  x: string;
  y: string;
  orientation: string;
  mode: PadStackMode;
  editLayer: string;
  shapes: Record<string, ShapeForm>;
  holeShape: 'Round' | 'Oblong';
  holeX: string;
  holeY: string;
  /** Which of the copper layer choices the type has. */
  copper: number;
  /** `Copper Layers` as the board has it. */
  layerMode: string;
  tech: string[];
  fab: string;
  sim: string;
  padToDie: string;
  clearance: string;
  maskMargin: string;
  paste: string;
  pasteWas: Paste;
  zone: string;
  spokeWidth: string;
  spokeAngle: string;
  gap: string;
}

type Problem = { error: string };

const number = (text: string, kind: ValueKind = 'length') => parseValue(text, kind, UNIT_OF[kind]);

const shown = (value: number) => formatNumber(value, 'length');

const percent = (ratio: number | null | undefined) =>
  String(Math.round((ratio ?? 0) * 1e6) / 1e4);

const valuesOf = (detail: Described) =>
  new Map((detail.properties ?? []).map((p) => [p.name, p.value]));

export const isCopper = (layer: string) => layer.endsWith('.Cu');

/** Whether the type's pads have a hole. */
export const hasHole = (type: PadType) => type === 'pth' || type === 'npth';

/** Whether the type's pads have a number and a net. */
export const hasConnection = (type: PadType) => type !== 'npth' && type !== 'aperture';

/** The copper layer choices `UpdateLayersDropdown` lists for a type. */
export function copperChoices(form: PadForm): string[] {
  const { type, copperLayers } = form;
  const name = (layer: string) => form.layerNames[layer] ?? layer;
  const [front, back] = [name('F.Cu'), name('B.Cu')];
  switch (type) {
    case 'pth':
      return [
        'All copper layers',
        `${front}, ${back} and connected layers`,
        'Connected layers only',
        'None',
      ];
    case 'npth':
      return [`${front} and ${back}`, front, back, 'None'];
    case 'smd':
    case 'conn':
      return [front, back];
    case 'aperture':
      return ['None'];
    case 'copper':
      return copperLayers.map(name);
  }
}

/** The layers the edit-layer list offers, with their names. */
export function editLayers(form: PadForm): { value: string; label: string }[] {
  const named = (value: string) => ({ value, label: form.layerNames[value] ?? value });
  if (form.mode === 'normal') return [named('F.Cu')];
  if (form.mode === 'front_inner_back') {
    return [named('F.Cu'), { value: 'In1.Cu', label: 'Inner Layers' }, named('B.Cu')];
  }
  return form.copperLayers.map(named);
}

/** `GetDefaultIpcRoundingRatio`: a quarter of the shorter side, at most 0.25 mm. */
function ipcPercent(shape: ShapeForm): string {
  const side = Math.min(number(shape.width) ?? 0, number(shape.height) ?? 0);
  return side > 0 ? percent(Math.min(0.25, side * 0.25) / side) : '25';
}

function shapeForm(entry: PadStackLayer): ShapeForm {
  const choice: ShapeChoice =
    entry.shape === 'custom'
      ? entry.custom_anchor_shape === 'rectangle'
        ? 'custom_rect'
        : 'custom_circle'
      : entry.shape === 'chamfered_rect'
        ? (entry.corner_rounding_ratio ?? 0) > 0
          ? 'mixed'
          : 'chamfered'
        : entry.shape;
  const delta = entry.trapezoid_delta_mm ?? { x: 0, y: 0 };
  const offset = entry.offset_mm ?? { x: 0, y: 0 };
  const corners = entry.chamfered_corners;
  return {
    choice,
    width: shown(entry.size_mm.x),
    height: shown(entry.size_mm.y),
    trapAxis: delta.x !== 0 ? 'x' : 'y',
    trapDelta: shown(delta.x !== 0 ? delta.x : delta.y),
    corner: percent(entry.corner_rounding_ratio),
    chamfer: percent(entry.chamfer_ratio),
    corners: {
      top_left: !!corners?.top_left,
      top_right: !!corners?.top_right,
      bottom_left: !!corners?.bottom_left,
      bottom_right: !!corners?.bottom_right,
    },
    offset: offset.x !== 0 || offset.y !== 0,
    offsetX: shown(offset.x),
    offsetY: shown(offset.y),
  };
}

const copyShape = (shape: ShapeForm): ShapeForm => ({ ...shape, corners: { ...shape.corners } });

/** A shape for every layer the form's mode edits: one it lacks starts as the front's, an inner
 * layer's as the inner layers'. */
function fillShapes(form: PadForm): void {
  for (const { value } of editLayers(form)) {
    if (form.shapes[value]) continue;
    const inner = value !== 'F.Cu' && value !== 'B.Cu';
    form.shapes[value] = copyShape((inner && form.shapes['In1.Cu']) || form.shapes['F.Cu']);
  }
}

/** The padstack mode was chosen. */
export function setMode(form: PadForm, mode: PadStackMode): void {
  form.mode = mode;
  fillShapes(form);
  if (!editLayers(form).some((l) => l.value === form.editLayer)) {
    form.editLayer = mode === 'front_inner_back' ? 'In1.Cu' : 'F.Cu';
  }
}

/** The pad shape of the edit layer was chosen: what KiCad fills in for it. */
export function setShape(form: PadForm, choice: ShapeChoice): void {
  const shape = form.shapes[form.editLayer];
  const was = shape.choice;
  shape.choice = choice;
  const zero = (text: string) => (number(text) ?? 0) === 0;
  const none = !Object.values(shape.corners).some(Boolean);
  if (choice === 'roundrect' && zero(shape.corner)) shape.corner = ipcPercent(shape);
  if (choice === 'chamfered') {
    if (zero(shape.chamfer)) shape.chamfer = '20';
    if (none) shape.corners.top_left = true;
  }
  if (choice === 'mixed' && zero(shape.corner) && zero(shape.chamfer)) {
    shape.corner = ipcPercent(shape);
    shape.chamfer = '20';
  }
  if (choice === 'circle' || choice === 'custom_circle') shape.height = shape.width;
  if (choice === 'circle') shape.offset = false;
  const angle = number(form.spokeAngle, 'angle');
  if (choice === 'circle' && was !== 'circle' && angle === 90) form.spokeAngle = '45';
  if (choice !== 'circle' && was === 'circle' && angle === 45) form.spokeAngle = '90';
}

/** The layers `updatePadLayersList` gives a type: its copper choice and the boxes ticked. */
function layerDefaults(type: PadType): { copper: number; tech: string[] } {
  const tech = {
    pth: ['F.Mask', 'B.Mask'],
    smd: ['F.Paste', 'F.Mask'],
    conn: ['F.Mask'],
    npth: ['F.Mask', 'B.Mask'],
    aperture: ['F.Paste'],
    copper: [],
  }[type];
  return { copper: 0, tech: [...tech] };
}

/** The pad type was chosen. `was` is the pad as the dialog opened on it. */
export function setType(form: PadForm, type: PadType, was: PadForm): void {
  form.type = type;
  Object.assign(form, layerDefaults(type));
  if (!hasHole(type)) {
    form.holeX = '0';
    form.holeY = '0';
  } else if ((number(form.holeX) ?? 0) === 0) {
    const had = (number(was.holeX) ?? 0) > 0;
    form.holeX = had ? was.holeX : DEFAULT_DRILL;
    form.holeY = had ? was.holeY : DEFAULT_DRILL;
  }
  if (!hasConnection(type)) {
    form.number = '';
    form.net = '';
    form.padToDie = '';
  } else if (form.number === '') {
    form.number = was.number;
    form.net = was.net;
  }
  // Only a through-hole pad shows the padstack controls: the mode is kept, on the front layer.
  if (type !== 'pth') form.editLayer = 'F.Cu';
}

/** The pad as the board has it, positions and angles in the frame. */
export function readPad(viewer: ViewerLike, id: string, frame: EditStart['frame']): PadForm {
  const detail = viewer.describe(id, JSON.stringify(frame));
  const stack = detail.padstack;
  if (!stack) throw new Error(`${id} is not a pad`);
  const values = valuesOf(detail);
  const text = (name: string) => values.get(name) ?? '';
  const optional = (name: string) => (values.has(name) ? Number(values.get(name)) : null);

  const boardLayers = viewer.layers();
  const layerNames = Object.fromEntries(boardLayers.map((l) => [l.canonical, l.name]));
  const copperLayers = boardLayers.map((l) => l.canonical).filter(isCopper);
  const layers = stack.layers;
  const all = layers.includes('*.Cu');
  const on = (name: string) => layers.includes(name) || (all && copperLayers.includes(name));
  const anyCopper = all || layers.some(isCopper);

  const property = text('Pad Type');
  const type: PadType =
    property === 'SMD' && !anyCopper
      ? 'aperture'
      : (PAD_TYPE_CHOICES.find((c) => c.property === property)?.value ?? 'pth');
  const layerMode = text('Copper Layers') || LAYER_MODES[0];
  let copper = 0;
  if (type === 'pth') {
    copper = !anyCopper ? 3 : Math.max(0, LAYER_MODES.indexOf(layerMode));
  } else if (type === 'smd' || type === 'conn') {
    copper = !anyCopper || on('F.Cu') ? 0 : 1;
  } else if (type === 'npth') {
    copper = on('F.Cu') && on('B.Cu') ? 0 : on('F.Cu') ? 1 : on('B.Cu') ? 2 : 3;
  } else if (type === 'copper') {
    copper = Math.max(0, copperLayers.findIndex(on));
  }

  const shapes: Record<string, ShapeForm> = {};
  for (const entry of stack.copper_layers) shapes[entry.layer] = shapeForm(entry);

  let status = '';
  if (detail.owner) {
    const parent = valuesOf(viewer.describe(detail.owner, ''));
    const side = parent.get('Layer') === 'B.Cu' ? 'back side' : 'front side';
    const turn = Number(parent.get('Orientation') ?? 0).toFixed(1);
    status = `Footprint ${parent.get('Reference') ?? ''} (${parent.get('Value') ?? ''}), ${side}, rotated ${turn} deg`;
  }

  const pasteWas: Paste = {
    margin: optional('Solderpaste Margin Override'),
    ratio: optional('Solderpaste Margin Ratio Override'),
  };
  const toDie = Number(text('Pad To Die Length') || 0);
  const form: PadForm = {
    id,
    status,
    copperLayers,
    layerNames,
    type,
    number: text('Pad Number'),
    net: text('Net'),
    x: text('Position X'),
    y: text('Position Y'),
    orientation: text('Orientation'),
    mode: stack.mode,
    editLayer: 'F.Cu',
    shapes,
    holeShape: text('Hole Shape') === 'Oblong' ? 'Oblong' : 'Round',
    holeX: text('Hole Size X') || '0',
    holeY: text('Hole Size Y') || text('Hole Size X') || '0',
    copper,
    layerMode,
    tech: TECH_LAYERS.filter((name) => layers.includes(name)),
    fab: text('Fabrication Property'),
    sim: text('Simulation Electrical Type'),
    padToDie: toDie === 0 ? '' : text('Pad To Die Length'),
    clearance: text('Clearance Override'),
    maskMargin: text('Soldermask Margin Override'),
    paste: formatPaste(pasteWas),
    pasteWas,
    zone: text('Zone Connection Style'),
    spokeWidth: text('Thermal Relief Spoke Width'),
    spokeAngle: text('Thermal Relief Spoke Angle'),
    gap: text('Thermal Relief Gap'),
  };
  fillShapes(form);
  return form;
}

/** The layer set the form's type, copper choice and boxes make. */
function layerSet(form: PadForm): string[] {
  const copper: Record<PadType, string[]> = {
    pth: form.copper === 3 ? [] : ['*.Cu'],
    npth: [['F.Cu', 'B.Cu'], ['F.Cu'], ['B.Cu'], []][form.copper] ?? [],
    smd: [form.copper === 1 ? 'B.Cu' : 'F.Cu'],
    conn: [form.copper === 1 ? 'B.Cu' : 'F.Cu'],
    aperture: [],
    copper: [form.copperLayers[form.copper] ?? 'F.Cu'],
  };
  const tech = TECH_LAYERS.filter((name) => form.tech.includes(name));
  return [...copper[form.type], ...tech];
}

/** One layer's shape as `set_padstack` takes it; the text of a refused number instead. */
function layerEntry(layer: string, shape: ShapeForm): PadStackLayer | string {
  let refused: string | null = null;
  const value = (text: string) => {
    const parsed = number(text);
    if (parsed === null) refused ??= text;
    return parsed ?? 0;
  };
  const { choice } = shape;
  const custom = choice === 'custom_circle' || choice === 'custom_rect';
  const width = value(shape.width);
  const round = choice === 'circle' || choice === 'custom_circle';
  const offset =
    shape.offset && choice !== 'circle'
      ? { x: value(shape.offsetX), y: value(shape.offsetY) }
      : { x: 0, y: 0 };
  const delta = choice === 'trapezoid' ? value(shape.trapDelta) : 0;
  const chamfers = choice === 'chamfered' || choice === 'mixed';
  const entry: PadStackLayer = {
    layer,
    shape: custom ? 'custom' : chamfers ? 'chamfered_rect' : choice,
    size_mm: { x: width, y: round ? width : value(shape.height) },
    offset_mm: offset,
    trapezoid_delta_mm: shape.trapAxis === 'x' ? { x: delta, y: 0 } : { x: 0, y: delta },
    chamfered_corners: chamfers
      ? { ...shape.corners }
      : { top_left: false, top_right: false, bottom_left: false, bottom_right: false },
    custom_anchor_shape: choice === 'custom_rect' ? 'rectangle' : 'circle',
  };
  if (choice === 'roundrect' || choice === 'mixed') {
    entry.corner_rounding_ratio = value(shape.corner) / 100;
  }
  if (choice === 'chamfered') entry.corner_rounding_ratio = 0;
  if (chamfers) entry.chamfer_ratio = value(shape.chamfer) / 100;
  return refused ?? entry;
}

const notANumber = (text: string): Problem => ({ error: `'${text}' is not a number.` });

/** The padstack the form says. */
export function padStack(form: PadForm): PadStack | Problem {
  const copper_layers: PadStackLayer[] = [];
  for (const { value } of editLayers(form)) {
    const entry = layerEntry(value, form.shapes[value]);
    if (typeof entry === 'string') return notANumber(entry);
    copper_layers.push(entry);
  }
  return { mode: form.mode, layers: layerSet(form), copper_layers };
}

const differs = (a: string, b: string, kind: ValueKind = 'length') =>
  a !== b && (number(a, kind) === null || number(a, kind) !== number(b, kind));

/** `Copper Layers` for the form: only a through-hole pad drops unconnected ones. */
const layerModeOf = (form: PadForm) =>
  form.type === 'pth' && form.copper < 3 ? LAYER_MODES[form.copper] : LAYER_MODES[0];

/** The commands that make the board's pad, `was`, what the form says; none when it says
 * nothing new. */
export function padCommands(was: PadForm, form: PadForm): Fields[] | Problem {
  const { id } = was;
  const properties: Record<string, unknown> = {};
  let refused: string | null = null;
  const value = (text: string, kind: ValueKind = 'length') => {
    const parsed = number(text, kind);
    if (parsed === null) refused ??= text;
    return parsed;
  };
  const length = (name: string, text: string, before: string) => {
    if (differs(text, before)) properties[name] = value(text);
  };
  const optional = (name: string, text: string, before: string) => {
    if (differs(text, before)) properties[name] = text === '' ? null : value(text);
  };

  const typeProperty = (type: PadType) => PAD_TYPE_CHOICES.find((c) => c.value === type)!.property;
  const retyped = typeProperty(form.type) !== typeProperty(was.type);
  if (retyped) properties['Pad Type'] = typeProperty(form.type);
  if (form.number !== was.number) properties['Pad Number'] = form.number;
  if (form.net !== was.net) properties.Net = form.net;
  length('Position X', form.x, was.x);
  length('Position Y', form.y, was.y);
  if (differs(form.orientation, was.orientation, 'angle')) {
    properties.Orientation = value(form.orientation, 'angle');
  }
  if (hasHole(form.type)) {
    const oblong = form.holeShape === 'Oblong';
    // A pad just given its hole has none of these yet.
    const drilled = retyped && !hasHole(was.type);
    if (drilled || form.holeShape !== was.holeShape) properties['Hole Shape'] = form.holeShape;
    if (drilled || differs(form.holeX, was.holeX)) properties['Hole Size X'] = value(form.holeX);
    if (oblong && (drilled || was.holeShape !== 'Oblong' || differs(form.holeY, was.holeY))) {
      properties['Hole Size Y'] = value(form.holeY);
    }
  }
  const mode = layerModeOf(form);
  if (mode !== (retyped ? was.layerMode : layerModeOf(was))) properties['Copper Layers'] = mode;
  if (form.fab !== was.fab) properties['Fabrication Property'] = form.fab;
  if (form.sim !== was.sim) properties['Simulation Electrical Type'] = form.sim;
  if (hasConnection(form.type) && differs(form.padToDie, was.padToDie)) {
    properties['Pad To Die Length'] = form.padToDie === '' ? 0 : value(form.padToDie);
  }
  optional('Clearance Override', form.clearance, was.clearance);
  optional('Soldermask Margin Override', form.maskMargin, was.maskMargin);
  const paste = parsePaste(form.paste);
  if (paste === null) return { error: PASTE_REFUSED };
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
  optional('Thermal Relief Spoke Width', form.spokeWidth, was.spokeWidth);
  if (differs(form.spokeAngle, was.spokeAngle, 'angle')) {
    properties['Thermal Relief Spoke Angle'] = value(form.spokeAngle, 'angle');
  }
  optional('Thermal Relief Gap', form.gap, was.gap);
  if (refused !== null) return notANumber(refused);

  const stack = padStack(form);
  if ('error' in stack) return stack;
  const old = padStack(was);

  const commands: Fields[] = [];
  // First, so that the shapes are set on a pad of the new type.
  if (Object.keys(properties).length > 0) {
    commands.push({
      command: 'set_properties',
      ids: [id],
      properties,
      // KiCad's dialog edits a locked pad.
      include_locked: true,
    });
  }
  // A new type gives the pad its own layers, which the form's replace.
  if (retyped || JSON.stringify(stack) !== JSON.stringify(old)) {
    commands.push({ command: 'set_padstack', id, padstack: stack, include_locked: true });
  }
  return commands;
}

/** Whether the board's pad is still what `was` read. */
function unchanged(viewer: ViewerLike, was: PadForm, frame: EditStart['frame']): boolean {
  try {
    return JSON.stringify(readPad(viewer, was.id, frame)) === JSON.stringify(was);
  } catch {
    // It is gone.
    return false;
  }
}

/** For an OK refused because the board moved on: see `rebaseDialog`. */
export function rebasePad(
  store: BoardStore,
  was: PadForm,
  edit: EditStart,
): { edit: EditStart; message: string } {
  return rebaseDialog(store, edit, unchanged(store.viewer, was, edit.frame), 'pad');
}

/** The dialog's OK. Nothing changed closes it; anything else is one batch on the revision
 * the dialog opened at. */
export async function submitPad(
  store: BoardStore,
  was: PadForm,
  form: PadForm,
  edit: EditStart,
  stale?: () => string,
): Promise<boolean> {
  const commands = padCommands(was, form);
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
  return store.submitDialog({ command: 'batch', commands, ...framed }, [was.id], edit, stale);
}
