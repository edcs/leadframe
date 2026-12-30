// Ported from KiCad: pcbnew/dialogs/dialog_text_properties.cpp (DIALOG_TEXT_PROPERTIES: the titles, TransferDataToWindow, TransferDataFromWindow, onTextSize, onAutoTextThickness, onFontSelected), pcbnew/dialogs/dialog_textbox_properties.cpp (DIALOG_TEXTBOX_PROPERTIES: the same), pcbnew/dialogs/dialog_dimension_properties.cpp (DIALOG_DIMENSION_PROPERTIES: the constructor's boxes for each kind, TransferDataToWindow, updateDimensionFromDialog), common/string_utils.cpp (EscapeString and UnescapeString for CTX_QUOTED_STR), pcbnew/board_item.cpp (BOARD_ITEM::GetFPRelativePosition, SetFPRelativePosition) and common/gr_text.cpp (GetPenSizeForNormal) @ 97647cd
// Deliberate differences: OK sends what changed as one `set_properties`, conditional on the revision the dialog opened at; refused because the board changed elsewhere, the next OK goes on the newer revision if the item is as it was. A font is typed by its name. A `${REF:FIELD}` cross reference shows and is sent as the board keeps it. A text box isn't widened to fit its text, and ticking its border leaves the width as it is, where KiCad takes the layer's line width. A dimension's text position can't be typed in the manual mode, it has no preview, a radial or leader dimension and a centre mark have no arrow direction, and switching to the driven mode shows the measured value only after OK. Text a number field refuses stops OK, where KiCad reads what it can of it. A thickness too large for its text is refused once with the clamped value in the field.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the text, text box and dimension dialogs hold, and the properties their OK sends.
import { rebaseDialog } from './dialogs';
import { checkTextSize, differs } from './footprint';
import { toNm } from './frame';
import type { BoardStore, EditStart, ViewerLike } from './stores';
import { formatNumber, parseValue, UNIT_OF, type ValueKind } from './units';

type Frame = EditStart['frame'];

export type Properties = Record<string, unknown>;

export interface Problem {
  error: string;
}

/** KiCad's name for the stroke font, the one that has a pen thickness. */
export const KICAD_FONT = 'KiCad Font';

/** What all three dialogs show of a text. */
export interface TextStyle {
  font: string;
  width: string;
  height: string;
  thickness: string;
  autoThickness: boolean;
  bold: boolean;
  italic: boolean;
  mirrored: boolean;
  hAlign: string;
}

/** A footprint's place, which its texts' offsets are measured from, in page mm. */
interface Placement {
  x: number;
  y: number;
  angle: number;
  scaleX: number;
  scaleY: number;
}

export interface TextForm extends TextStyle {
  title: string;
  label: string;
  /** The footprint the text is in, as the dialog says it, or empty. */
  status: string;
  footprint: Placement | null;
  reference: boolean;
  text: string;
  locked: boolean;
  layer: string;
  layers: string[];
  knockout: boolean;
  /** Null where the dialog has no such box. */
  keepUpright: boolean | null;
  visible: boolean | null;
  vAlign: string;
  /** The position, or in a footprint the offset in the footprint's own frame. */
  x: string;
  y: string;
  orientation: string;
}

export interface TextBoxForm extends TextStyle {
  /** KiCad offers no lock for a text box in a footprint. */
  inFootprint: boolean;
  text: string;
  locked: boolean;
  layer: string;
  layers: string[];
  knockout: boolean;
  vAlign: string;
  orientation: string;
  border: boolean;
  /** Empty while there is no border. */
  borderWidth: string;
  borderStyle: string;
  borderStyles: string[];
}

export interface DimensionForm extends TextStyle {
  subtype: string;
  value: string;
  valueMode: string;
  leaderText: string;
  textFrame: string;
  prefix: string;
  suffix: string;
  units: string;
  unitsFormat: string;
  precision: string;
  suppressZeroes: boolean;
  layer: string;
  textPosition: string;
  keepAligned: boolean;
  orientation: string;
  lineThickness: string;
  arrowLength: string;
  extensionOffset: string;
  overshoot: string;
  arrowDirection: string;
  choices: Record<string, string[]>;
}

const number = (text: string, kind: ValueKind = 'length') => parseValue(text, kind, UNIT_OF[kind]);
const show = (v: number) => formatNumber(toNm(v) + 0, 'length');

/** (-180, 180], as `EDA_ANGLE::Normalize180` has it. */
function shownAngle(value: string): string {
  const turned = Number(value) % 360;
  const angle = turned <= -180 ? turned + 360 : turned > 180 ? turned - 360 : turned;
  return formatNumber(angle + 0, 'angle');
}

/** The pen KiCad gives a text of this width when the thickness is automatic. */
export function autoPen(width: string): string {
  const value = number(width);
  return value === null ? '' : show(value / 8);
}

/** `UnescapeString` of a quoted string. A brace after `$`, `~`, `^` or `_` is markup. */
const unescapeQuoted = (text: string) => text.replace(/(?<![$~^_])\{dblquote\}/g, '"');
const escapeQuoted = (text: string) => text.replaceAll('"', '{dblquote}');

/** An item's values and its properties' choices, by name. */
function itemOf(viewer: ViewerLike, id: string, frame: Frame) {
  const detail = viewer.describe(id, JSON.stringify(frame));
  const values = new Map((detail.properties ?? []).map((p) => [p.name, p.value]));
  const list = viewer.describe_properties(id, '');
  return {
    detail,
    subtype: list.subtype ?? '',
    text: (name: string) => values.get(name) ?? '',
    on: (name: string) => values.get(name) === 'true',
    choices: (name: string) => list.properties.find((p) => p.name === name)?.choices ?? [],
  };
}

type Item = ReturnType<typeof itemOf>;

function styleOf(item: Item): TextStyle {
  const autoThickness = item.on('Auto Thickness');
  return {
    font: item.text('Font'),
    width: item.text('Width'),
    height: item.text('Height'),
    thickness: autoThickness ? autoPen(item.text('Width')) : item.text('Thickness'),
    autoThickness,
    bold: item.on('Bold'),
    italic: item.on('Italic'),
    mirrored: item.on('Mirrored'),
    hAlign: item.text('Horizontal Justification'),
  };
}

// Footprint offsets.

const turn = (degrees: number) => {
  const a = (degrees * Math.PI) / 180;
  return [Math.cos(a), Math.sin(a)];
};

/** A board point in the footprint's own frame, and back. */
function toFootprint(p: Placement, x: number, y: number): [number, number] {
  const [cos, sin] = turn(p.angle);
  const [dx, dy] = [x - p.x, y - p.y];
  return [(dx * cos - dy * sin) / p.scaleX, (dy * cos + dx * sin) / p.scaleY];
}

function fromFootprint(p: Placement, x: number, y: number): [number, number] {
  const [cos, sin] = turn(p.angle);
  const [sx, sy] = [x * p.scaleX, y * p.scaleY];
  return [p.x + sx * cos + sy * sin, p.y + sy * cos - sx * sin];
}

/** The text as the board has it, its position and angle in the frame. */
export function readText(viewer: ViewerLike, id: string, frame: Frame): TextForm {
  const item = itemOf(viewer, id, frame);
  const owner = item.detail.owner;
  const field = item.detail.kind === 'field';

  let title = 'Text Properties';
  let label = 'Text:';
  let status = '';
  let footprint: Placement | null = null;
  let reference = false;
  let [x, y] = [item.text('Position X'), item.text('Position Y')];
  if (owner) {
    const parent = itemOf(viewer, owner, { origin: 'page', y_up: false });
    footprint = {
      x: Number(parent.text('Position X')),
      y: Number(parent.text('Position Y')),
      angle: Number(parent.text('Orientation')),
      scaleX: Number(parent.text('Scale X') || 1),
      scaleY: Number(parent.text('Scale Y') || 1),
    };
    const side =
      parent.text('Layer') === 'B.Cu' ? 'back side (mirrored)' : 'front side';
    status = `Footprint ${parent.text('Reference')} (${parent.text('Value')}), ${side}, rotated ${footprint.angle.toFixed(1)} deg`;
    title = 'Footprint Text Properties';
    if (field) {
      const name = parent.detail.fields?.find((f) => f.id === id)?.name;
      reference = name === 'Reference';
      const which = reference ? 'Reference' : name === 'Value' ? 'Value' : 'Field';
      title = `Footprint ${which} Properties`;
      if (which !== 'Field') label = `${which}:`;
    }
    const board = itemOf(viewer, id, { origin: 'page', y_up: false });
    const [ox, oy] = toFootprint(
      footprint,
      Number(board.text('Position X')),
      Number(board.text('Position Y')),
    );
    [x, y] = [show(ox), show(frame.y_up ? -oy : oy)];
  }

  return {
    ...styleOf(item),
    title,
    label,
    status,
    footprint,
    reference,
    text: unescapeQuoted(item.text('Text')),
    locked: item.on('Locked'),
    layer: item.text('Layer'),
    layers: item.choices('Layer'),
    knockout: item.on('Knockout'),
    keepUpright: owner ? item.on('Keep Upright') : null,
    visible: field ? item.on('Visible') : null,
    vAlign: item.text('Vertical Justification'),
    x,
    y,
    orientation: shownAngle(item.text('Orientation')),
  };
}

export function readTextBox(viewer: ViewerLike, id: string, frame: Frame): TextBoxForm {
  const item = itemOf(viewer, id, frame);
  const border = item.on('Border');
  return {
    ...styleOf(item),
    inFootprint: !!item.detail.owner,
    text: unescapeQuoted(item.text('Text')),
    locked: item.on('Locked'),
    layer: item.text('Layer'),
    layers: item.choices('Layer'),
    knockout: item.on('Knockout'),
    vAlign: item.text('Vertical Justification'),
    orientation: shownAngle(item.text('Orientation')),
    border,
    borderWidth: border ? item.text('Border Width') : '',
    borderStyle: item.text('Border Style'),
    borderStyles: item.choices('Border Style'),
  };
}

const DIMENSION_CHOICES = [
  'Layer',
  'Value Mode',
  'Units',
  'Units Format',
  'Precision',
  'Arrow Direction',
  'Text Position',
  'Text Frame',
];

export function readDimension(viewer: ViewerLike, id: string, frame: Frame): DimensionForm {
  const item = itemOf(viewer, id, frame);
  return {
    ...styleOf(item),
    subtype: item.subtype,
    value: item.text('Value'),
    valueMode: item.text('Value Mode'),
    leaderText: item.text('Text'),
    textFrame: item.text('Text Frame'),
    prefix: item.text('Prefix'),
    suffix: item.text('Suffix'),
    units: item.text('Units'),
    unitsFormat: item.text('Units Format'),
    precision: item.text('Precision'),
    suppressZeroes: item.on('Suppress Trailing Zeroes'),
    layer: item.text('Layer'),
    textPosition: item.text('Text Position'),
    keepAligned: item.on('Keep Aligned with Dimension'),
    orientation: shownAngle(item.text('Orientation')),
    lineThickness: item.text('Line Thickness'),
    arrowLength: item.text('Arrow Length'),
    extensionOffset: item.text('Extension Line Offset'),
    overshoot: item.text('Extension Line Overshoot'),
    arrowDirection: item.text('Arrow Direction'),
    choices: Object.fromEntries(DIMENSION_CHOICES.map((name) => [name, item.choices(name)])),
  };
}

/** The parts of KiCad's dimension dialog that a kind of dimension has. */
export function dimensionShows(subtype: string) {
  const leader = subtype === 'leader';
  const center = subtype === 'center';
  const aligned = subtype === 'aligned' || subtype === 'orthogonal';
  return {
    /** The Dimension Format box, with the value, its mode and its units. */
    format: aligned || subtype === 'radial',
    /** The Leader Format box. */
    leader,
    /** The box with a centre mark's layer alone. */
    center,
    /** The Dimension Text box. */
    text: !center,
    arrowLength: !center,
    extensionOffset: !center,
    overshoot: aligned,
    arrowDirection: aligned,
  };
}

// OK.

/** Collects the properties that differ, and the first text a field refuses. */
function changes<F extends object>(was: F, form: F) {
  const properties: Properties = {};
  let refused: string | null = null;
  const parsed = (text: string, kind: ValueKind) => {
    const value = number(text, kind);
    if (value === null) refused ??= text;
    return value;
  };
  return {
    properties,
    parsed,
    /** A choice, a box or a text. */
    set(name: string, key: keyof F) {
      if (form[key] !== was[key]) properties[name] = form[key];
    },
    /** A length or an angle, by its value. */
    measure(name: string, key: keyof F, kind: ValueKind = 'length') {
      const [now, before] = [form[key] as string, was[key] as string];
      if (differs(now, before, kind)) properties[name] = parsed(now, kind);
    },
    done(): Properties | Problem {
      return refused === null ? properties : { error: `“${refused}” is not a number.` };
    },
  };
}

type Changes<F extends object> = ReturnType<typeof changes<F>>;

function styleChanges<F extends TextStyle>(c: Changes<F>, was: F, form: F) {
  c.set('Font', 'font' as keyof F);
  // An outline font has no pen.
  if (form.font === KICAD_FONT) {
    if (form.autoThickness !== was.autoThickness) {
      c.properties['Auto Thickness'] = form.autoThickness;
      if (!form.autoThickness) c.properties.Thickness = c.parsed(form.thickness, 'length');
    } else if (!form.autoThickness) c.measure('Thickness', 'thickness' as keyof F);
  }
  c.measure('Width', 'width' as keyof F);
  c.measure('Height', 'height' as keyof F);
  c.set('Bold', 'bold' as keyof F);
  c.set('Italic', 'italic' as keyof F);
  c.set('Mirrored', 'mirrored' as keyof F);
  c.set('Horizontal Justification', 'hAlign' as keyof F);
}

/** KiCad's `Validate` of the size, and its clamp of the pen, which goes into the form. */
function checkStyle(form: TextStyle): Problem | null {
  const pen = form.font === KICAD_FONT && !form.autoThickness;
  const size = { width: form.width, height: form.height, thickness: pen ? form.thickness : '' };
  const error = checkTextSize(size);
  if (!error) return null;
  form.width = size.width;
  form.height = size.height;
  if (pen) form.thickness = size.thickness;
  return { error };
}

export function textProperties(
  viewer: ViewerLike,
  was: TextForm,
  form: TextForm,
  frame: Frame,
): Properties | Problem {
  const problem = checkStyle(form);
  if (problem) return problem;
  const c = changes(was, form);
  // KiCad leaves an emptied text as it was. Only its box of several lines escapes quotes.
  if (form.text !== was.text && form.text !== '') {
    c.properties.Text = form.footprint ? form.text : escapeQuoted(form.text);
  }
  c.set('Locked', 'locked');
  c.set('Layer', 'layer');
  c.set('Knockout', 'knockout');
  c.set('Keep Upright', 'keepUpright');
  c.set('Visible', 'visible');
  styleChanges(c, was, form);
  c.set('Vertical Justification', 'vAlign');
  c.measure('Orientation', 'orientation', 'angle');
  if (differs(form.x, was.x) || differs(form.y, was.y)) {
    const [x, y] = [c.parsed(form.x, 'length'), c.parsed(form.y, 'length')];
    if (x !== null && y !== null) {
      if (!form.footprint) {
        if (differs(form.x, was.x)) c.properties['Position X'] = x;
        if (differs(form.y, was.y)) c.properties['Position Y'] = y;
      } else {
        // Both, as a turned footprint's offset moves the text along both board axes.
        const [bx, by] = fromFootprint(form.footprint, x, frame.y_up ? -y : y);
        const at = viewer.to_frame(bx, by, JSON.stringify(frame));
        c.properties['Position X'] = toNm(at.x) + 0;
        c.properties['Position Y'] = toNm(at.y) + 0;
      }
    }
  }
  return c.done();
}

export function textBoxProperties(was: TextBoxForm, form: TextBoxForm): Properties | Problem {
  const problem = checkStyle(form);
  if (problem) return problem;
  const c = changes(was, form);
  if (form.text !== was.text) c.properties.Text = escapeQuoted(form.text);
  c.set('Locked', 'locked');
  c.set('Layer', 'layer');
  c.set('Knockout', 'knockout');
  styleChanges(c, was, form);
  c.set('Vertical Justification', 'vAlign');
  c.measure('Orientation', 'orientation', 'angle');
  c.set('Border', 'border');
  c.set('Border Style', 'borderStyle');
  if (form.borderWidth !== '') c.measure('Border Width', 'borderWidth');
  return c.done();
}

export function dimensionProperties(
  was: DimensionForm,
  form: DimensionForm,
): Properties | Problem {
  const c = changes(was, form);
  const shows = dimensionShows(form.subtype);
  c.set('Layer', 'layer');
  if (shows.format) {
    c.set('Value Mode', 'valueMode');
    // The arbitrary mode takes what the field holds, the measured value included.
    const switched = form.valueMode !== was.valueMode && form.valueMode === 'Arbitrary';
    if (form.valueMode !== 'Driven' && (switched || form.value !== was.value)) {
      c.properties.Value = form.value;
    }
    c.set('Prefix', 'prefix');
    c.set('Suffix', 'suffix');
    c.set('Units', 'units');
    c.set('Units Format', 'unitsFormat');
    c.set('Precision', 'precision');
    c.set('Suppress Trailing Zeroes', 'suppressZeroes');
  }
  if (shows.leader) {
    c.set('Text', 'leaderText');
    c.set('Text Frame', 'textFrame');
  }
  if (shows.text) {
    styleChanges(c, was, form);
    if (!shows.leader) c.set('Text Position', 'textPosition');
    c.set('Keep Aligned with Dimension', 'keepAligned');
    if (!form.keepAligned) c.measure('Orientation', 'orientation', 'angle');
  }
  c.measure('Line Thickness', 'lineThickness');
  if (shows.arrowLength) c.measure('Arrow Length', 'arrowLength');
  if (shows.extensionOffset) c.measure('Extension Line Offset', 'extensionOffset');
  if (shows.overshoot) c.measure('Extension Line Overshoot', 'overshoot');
  if (shows.arrowDirection) c.set('Arrow Direction', 'arrowDirection');
  return c.done();
}

/** One opening of a dialog on one item: what the board had then, and its OK. */
export class ItemEdit<F> {
  private edit: EditStart;
  readonly was: F;

  constructor(
    private store: BoardStore,
    private id: string,
    private noun: string,
    private read: (frame: Frame) => F,
  ) {
    this.edit = store.startEdit();
    this.was = read(this.edit.frame);
  }

  /** The frame the dialog's values are in. */
  get frame(): Frame {
    return this.edit.frame;
  }

  /** The item now, for the dialog to hold what is typed. */
  form(): F {
    return this.read(this.edit.frame);
  }

  /** The dialog's OK. Nothing changed closes it; anything else is one `set_properties`. */
  async submit(properties: Properties | Problem): Promise<boolean> {
    if ('error' in properties) {
      this.store.dialogError(properties.error as string);
      return false;
    }
    if (Object.keys(properties).length === 0) {
      this.store.closeDialog();
      return true;
    }
    const { origin, y_up } = this.edit.frame;
    const framed = (origin ?? 'page') === 'page' && !y_up ? {} : { frame: this.edit.frame };
    const fields = {
      command: 'set_properties' as const,
      ids: [this.id],
      properties,
      // KiCad's dialog edits a locked item.
      include_locked: true,
      ...framed,
    };
    return this.store.submitDialog(fields, [this.id], this.edit, () => this.rebase());
  }

  private rebase(): string {
    let same = false;
    try {
      same = JSON.stringify(this.form()) === JSON.stringify(this.was);
    } catch {
      // It is gone.
    }
    const next = rebaseDialog(this.store, this.edit, same, this.noun);
    this.edit = next.edit;
    return next.message;
  }

  end(): void {
    this.store.endEdit(this.edit);
  }
}
