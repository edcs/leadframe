// Ported from KiCad: pcbnew/dialogs/dialog_move_exact.cpp (DIALOG_MOVE_EXACT: GetTranslationInIU, ToPolarDeg, OnPolarChanged, TransferDataFromWindow, OnTextChanged, buildRotationAnchorMenu), pcbnew/dialogs/dialog_position_relative.cpp (DIALOG_POSITION_RELATIVE: getTranslationInIU, OnPolarChanged, OnClear, getAnchorPos), pcbnew/pcb_origin_transforms.cpp (PCB_ORIGIN_TRANSFORMS::FromDisplay: the sense of a typed angle), common/widgets/unit_binder.cpp (UNIT_BINDER::GetDoubleValue and GetAngleValue: where an angle is flipped), pcbnew/tools/edit_tool.cpp (EDIT_TOOL::MoveExact), pcbnew/tools/position_relative_tool.cpp (POSITION_RELATIVE_TOOL::PositionRelative: the anchor) and common/dialog_shim.cpp (DIALOG_SHIM::SaveControlState: the values kept; OnCharHook: Ctrl+Enter is OK) @ 97647cd
// Deliberate differences: a polar switch is refused while a field's value is, where KiCad reads such a field as a number. An expression typed in a field is kept for the next opening as its result, where KiCad keeps the expression. The status bar's Y up stands for KiCad's inverted Y axis. Move Exactly's check of the board's area reads where the items are, not the box around them, and runs on the delta, where KiCad reads the two fields even in polar mode. A turn is applied by `rotate_items`, about the middle the server finds. The picked reference item is kept by its ID, so its position is read when OK is pressed. Reset does nothing when an item has no position, as a group has none.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the dialogs hold, and the commands their OK sends.
import { get } from 'svelte/store';

import { toNm, type Point } from './frame';
import type { BoardStore, EditStart, Fields, ViewerLike } from './stores';
import type {
  CleanupOptions,
  ExchangeMemory,
  TextEditForm,
  TrackEditForm,
  UnusedPadsForm,
} from './tools';
import { formatNumber, parseValue, UNIT_OF } from './units';

/** Two fields that are X and Y, or distance and angle, as typed. */
export interface PolarPair {
  x: string;
  y: string;
  polar: boolean;
  /** The values at the last switch, which a switch back without typing brings back, and the
   * sense of Y they were worked out in. */
  state: { x: number; y: number; r: number; a: number; yUp: boolean };
}

/** What a turn goes about: the item's anchor or the selection's centre (`own`), the local
 * origin, or the drill/place origin. */
export type RotationAnchor = 'own' | 'user' | 'aux';

export interface MoveExactForm extends PolarPair {
  rotate: string;
  anchor: RotationAnchor;
}

export type Reference =
  | { type: 'grid' }
  | { type: 'local' }
  | { type: 'item'; id: string; title: string }
  | { type: 'point'; x: number; y: number };

export interface PositionForm extends PolarPair {
  reference: Reference;
  /** The board the reference belongs to, as `DialogMemory.boards` counts them. */
  board: number;
}

/** The values the dialogs keep for the session. */
export interface DialogMemory {
  /** How many boards have been opened. */
  boards: number;
  /** KiCad keeps Move Exactly's values apart for one item and for several. */
  moveExact: { one?: MoveExactForm; several?: MoveExactForm };
  positionRelative?: PositionForm;
  /** The footprint properties dialog's page, which KiCad opens again where it was left. */
  footprintPage: number;
  /** Paste Special's "Clear net assignments", kept until the page reloads; KiCad's
   * `DIALOG_SHIM` keeps it in its settings across runs. */
  pasteClearNets: boolean;
  /** The page Board Setup was closed on, which it opens on again, as KiCad's paged dialogs do. */
  setupPage?: string;
  /** The `Library:Name` last chosen in the footprint chooser, which it opens on, as KiCad's
   * opens on the latest of its history. */
  lastFootprint?: string;
  /** The board-wide tools' dialogs, see `tools.ts`. */
  exchange?: ExchangeMemory;
  trackEdit?: TrackEditForm;
  textEdit?: TextEditForm;
  cleanup?: Omit<CleanupOptions, 'ignore_zone_fills'>;
  unusedPads?: UnusedPadsForm;
}

export interface Problem {
  error: string;
}

const ZERO_STATE = { x: 0, y: 0, r: 0, a: 0, yUp: false };

export function moveExactForm(store: BoardStore, several: boolean): MoveExactForm {
  const kept = store.dialogMemory.moveExact[several ? 'several' : 'one'];
  const fresh: MoveExactForm = {
    x: '0',
    y: '0',
    rotate: '0',
    polar: false,
    anchor: 'own',
    state: ZERO_STATE,
  };
  return kept ? { ...kept, state: ZERO_STATE } : fresh;
}

export function rememberMoveExact(store: BoardStore, several: boolean, form: MoveExactForm): void {
  store.dialogMemory.moveExact[several ? 'several' : 'one'] = { ...form };
}

export function positionForm(store: BoardStore): PositionForm {
  const { boards: board, positionRelative: kept } = store.dialogMemory;
  const fresh: PositionForm = {
    x: '0',
    y: '0',
    polar: true,
    reference: { type: 'grid' },
    state: ZERO_STATE,
    board,
  };
  if (!kept) return fresh;
  // KiCad destroys the dialog with its board, and the reference goes with it.
  return kept.board === board ? { ...kept } : { ...kept, reference: fresh.reference, board };
}

export function rememberPosition(store: BoardStore, form: PositionForm): void {
  store.dialogMemory.positionRelative = { ...form };
}

/** A field's number, or null for text the field refuses. */
const number = (text: string, kind: 'length' | 'angle' = 'length') =>
  parseValue(text, kind, UNIT_OF[kind]);

/** To the nanometre, with no negative zero. */
const round = (v: number) => toNm(v) + 0;
const show = (v: number) => formatNumber(v, 'length');
const showAngle = (v: number) => formatNumber(v, 'angle');

/** Distance and angle of a delta in the frame's sense of Y. Angles turn counter-clockwise on
 * screen whichever way Y points, as KiCad's do. */
function toPolar(x: number, y: number, yUp: boolean): [number, number] {
  const r = Math.hypot(x, y);
  return [r, r === 0 ? 0 : (Math.atan2(yUp ? y : -y, x) * 180) / Math.PI];
}

function fromPolar(r: number, angle: number, yUp: boolean): [number, number] {
  const a = (angle * Math.PI) / 180;
  const up = r * Math.sin(a);
  return [r * Math.cos(a), yUp ? up : -up];
}

/** The "Use polar coordinates" box was switched. A refused field refuses the switch, so that
 * its text stays as typed under its own label. */
export function togglePolar<T extends PolarPair>(form: T, yUp: boolean): T | Problem {
  const x = number(form.x);
  const y = number(form.y, form.polar ? 'angle' : 'length');
  if (x === null || y === null) return notANumber(x === null ? form.x : form.y);
  const s = { ...form.state };
  const polar = !form.polar;
  const flipped = yUp !== s.yUp;
  s.yUp = yUp;
  if (polar) {
    if (flipped || x !== s.x || y !== s.y) {
      const [r, a] = toPolar(x, y, yUp);
      Object.assign(s, { x, y, r: round(r), a: Number(showAngle(a)) });
    }
    return { ...form, polar, state: s, x: show(s.r), y: showAngle(s.a) };
  }
  if (flipped || x !== s.r || y !== s.a) {
    const [dx, dy] = fromPolar(x, y, yUp);
    Object.assign(s, { r: x, a: y, x: round(dx), y: round(dy) });
  }
  return { ...form, polar, state: s, x: show(s.x), y: show(s.y) };
}

/** The delta the two fields give, in the frame's sense of Y. */
export function delta(form: PolarPair, yUp: boolean): { dx: number; dy: number } | Problem {
  const x = number(form.x);
  const y = number(form.y, form.polar ? 'angle' : 'length');
  if (x === null || y === null) return notANumber(x === null ? form.x : form.y);
  const [dx, dy] = form.polar ? fromPolar(x, y, yUp) : [x, y];
  return { dx: round(dx), dy: round(dy) };
}

function notANumber(text: string): Problem {
  return { error: `“${text}” is not a number.` };
}

/** The frame a command needs, left out when it is the page's own. */
function framed(origin: 'page' | 'aux' | [number, number], yUp: boolean): Partial<Fields> {
  return origin === 'page' && !yUp ? {} : { frame: { origin, y_up: yUp } };
}

const originOf = (local: Point | null): 'page' | [number, number] =>
  local ? [local.x, local.y] : 'page';

/** What Move Exactly's OK sends: the move, or the move and the turn as one change. */
export function moveExactFields(
  form: MoveExactForm,
  ids: string[],
  local: Point | null,
  yUp: boolean,
): Fields | Problem {
  const moved = delta(form, yUp);
  if ('error' in moved) return moved;
  const angle = number(form.rotate, 'angle');
  if (angle === null) return notANumber(form.rotate);
  const move: Fields = { command: 'move_items', ids, ...moved };
  if (angle === 0) return { ...move, ...framed('page', yUp) };
  const origin = form.anchor === 'user' ? originOf(local) : form.anchor === 'aux' ? 'aux' : 'page';
  const about =
    form.anchor !== 'own' ? { x: 0, y: 0 } : ids.length === 1 ? 'anchor' : undefined;
  return {
    command: 'batch',
    commands: [move, { command: 'rotate_items', ids, angle, about }],
    ...framed(origin, yUp),
  };
}

/** What Position Relative's OK sends. */
export function positionFields(
  form: PositionForm,
  ids: string[],
  local: Point | null,
  yUp: boolean,
): Fields | Problem {
  const offset = delta(form, yUp);
  if ('error' in offset) return offset;
  const at = form.reference;
  const reference = at.type === 'grid' ? 'grid_origin' : at.type === 'item' ? at.id : 'origin';
  const origin =
    at.type === 'local' ? originOf(local) : at.type === 'point' ? originOf(at) : 'page';
  return { command: 'position_relative', ids, reference, ...offset, ...framed(origin, yUp) };
}

/** Where an item is, in page mm, or null for one with no position. */
function positionOf(viewer: ViewerLike, id: string): Point | null {
  let properties;
  try {
    properties = viewer.describe(id, '').properties ?? [];
  } catch {
    return null;
  }
  const value = (name: string) => properties.find((p) => p.name === name)?.value;
  for (const kind of ['Position', 'Start', 'Center']) {
    const x = value(`${kind} X`);
    const y = value(`${kind} Y`);
    if (x !== undefined && y !== undefined) return { x: Number(x), y: Number(y) };
  }
  return null;
}

/** KiCad's limit for a move: the board's coordinate range over √2, in mm. */
const MAX_MM = (2147483647 * Math.SQRT1_2) / 1e6;

/** Whether Move Exactly would put the items outside the largest board area. */
export function isOffBoard(
  viewer: ViewerLike,
  ids: string[],
  form: PolarPair,
  yUp: boolean,
): boolean {
  const moved = delta(form, yUp);
  if ('error' in moved) return false;
  const dy = yUp ? -moved.dy : moved.dy;
  return ids.some((id) => {
    const at = positionOf(viewer, id);
    return at !== null && (Math.abs(at.x + moved.dx) > MAX_MM || Math.abs(at.y + dy) > MAX_MM);
  });
}

/** The position KiCad moves to the reference: the top-left footprint's, else the top-left
 * pad's, else the top-left item's. */
function selectionAnchor(viewer: ViewerLike, ids: string[]): Point | null {
  const kind = (id: string) => {
    try {
      return viewer.describe(id, '').kind;
    } catch {
      return null;
    }
  };
  const footprints = ids.filter((id) => kind(id) === 'footprint');
  const pads = ids.filter((id) => kind(id) === 'pad');
  const among = footprints.length > 0 ? footprints : pads.length > 0 ? pads : ids;
  let best: Point | null = null;
  for (const id of among) {
    const at = positionOf(viewer, id);
    if (at === null) return null;
    if (best === null || at.x < best.x || (at.x === best.x && at.y < best.y)) best = at;
  }
  return best;
}

/** The reference's point, in page mm. */
function referencePoint(store: BoardStore, reference: Reference): Point | null {
  switch (reference.type) {
    case 'grid': {
      // The page's corner seen from the grid origin.
      const corner = store.viewer.to_frame(0, 0, JSON.stringify({ origin: 'grid', y_up: false }));
      return { x: -corner.x, y: -corner.y };
    }
    case 'local':
      return get(store.localOrigin) ?? { x: 0, y: 0 };
    case 'item':
      return positionOf(store.viewer, reference.id);
    case 'point':
      return reference;
  }
}

/** Position Relative's Reset: one field takes the selection's offset from the reference now,
 * so OK would leave it where it is. Null when there is no position to read. */
export function resetOffset(
  store: BoardStore,
  ids: string[],
  form: PositionForm,
  field: 'x' | 'y',
  yUp: boolean,
): PositionForm | null {
  const anchor = selectionAnchor(store.viewer, ids);
  const from = referencePoint(store, form.reference);
  if (!anchor || !from) return null;
  const x = anchor.x - from.x;
  const y = (anchor.y - from.y) * (yUp ? -1 : 1);
  const [r, a] = form.polar ? toPolar(x, y, yUp) : [x, y];
  const text = field === 'x' ? show(r) : form.polar ? showAngle(a) : show(a);
  return { ...form, [field]: text };
}

/** For an OK refused because the board moved on: the edit the next one goes on, and what to
 * say. An item as the dialog read it moves the edit to the newest revision, in the frame the
 * values were typed in; a changed one keeps the edit, so OK stays refused. */
export function rebaseDialog(
  store: BoardStore,
  edit: EditStart,
  unchanged: boolean,
  noun: string,
): { edit: EditStart; message: string } {
  if (!unchanged) {
    const message = `The ${noun} changed while you were editing. Cancel and open it again.`;
    return { edit, message };
  }
  const next = { ...store.startEdit(), frame: edit.frame };
  store.endEdit(edit);
  const message =
    'The board changed elsewhere while you were editing. Your values are kept: press OK again to apply them.';
  return { edit: next, message };
}

export interface FrameKeys {
  onok: () => void;
  oncancel: () => void;
}

/** The dialog frame's keys: Esc is Cancel and Enter is OK. In a box of several lines Enter and
 * Shift+Enter break the line, and Ctrl or Cmd with Enter is OK. Every key stays in the dialog. */
export function dialogKey(
  e: {
    key: string;
    ctrlKey: boolean;
    metaKey: boolean;
    target: unknown;
    isComposing?: boolean;
    preventDefault(): void;
    stopPropagation(): void;
  },
  { onok, oncancel }: FrameKeys,
): void {
  e.stopPropagation();
  if (e.isComposing) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    oncancel();
    return;
  }
  // The browser's Save page dialog never helps.
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') e.preventDefault();
  if (e.key !== 'Enter') return;
  const tag = (e.target as { tagName?: string } | null)?.tagName;
  // A button takes its own Enter.
  if (tag === 'BUTTON' || (tag === 'TEXTAREA' && !e.ctrlKey && !e.metaKey)) return;
  e.preventDefault();
  onok();
}
