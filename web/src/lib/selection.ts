// Ported from KiCad: common/tool/selection_tool.cpp (setModifiersState), pcbnew/tools/pcb_selection_tool.cpp (selectPoint and SelectMultiple: what each modifier does to the selection; DragSelectionArea: a box drawn right to left crosses) @ 97647cd
// Deliberate differences: Ctrl+click always toggles, KiCad's default, as the preference that makes it highlight a net isn't offered. Alt, which asks with the menu without narrowing, isn't ported. The properties rows, the pick list's names and its keys are Leadframe's own.
// SPDX-License-Identifier: GPL-3.0-or-later
// The selection: what the modifiers do to it, and what it shows: an item's properties as rows,
// the names in the pick list, and the keys the pick list takes.
import type { Geometry, ItemDetail, Property } from './api';
import type { FootprintInfo, ViewerLike } from './stores';

/** Why a move or a turn of a locked item does nothing, as KiCad's info bar puts it. */
export const LOCKED = 'Selection contains locked items.';

/** An item under the pointer, as the viewer's `hits` and `selection_candidates` list it. */
export interface HitSummary {
  id: string;
  kind: string;
  label: string;
  /** For a group a click selects, the item under the click it stands for. */
  from?: string;
  /** A zone hit on its fill alone: a drag from there draws a box. */
  fill?: boolean;
}

/** What a click or a box does to the selection. */
export type SelectMode = 'replace' | 'add' | 'remove' | 'toggle';

/** KiCad's modifiers: Shift adds, Ctrl+Shift removes and Ctrl toggles; on a Mac, Cmd is
 * Ctrl. */
export function selectMode(
  e: { shiftKey: boolean; ctrlKey: boolean; metaKey: boolean },
  mac: boolean,
): SelectMode {
  const ctrl = mac ? e.metaKey : e.ctrlKey;
  if (e.shiftKey) return ctrl ? 'remove' : 'add';
  return ctrl ? 'toggle' : 'replace';
}

export function isMac(): boolean {
  return typeof navigator !== 'undefined' && /Mac|iP(hone|ad|od)/.test(navigator.platform);
}

/** The selection after `ids` are clicked or boxed with a mode, in the order items were
 * selected. */
export function applySelection(current: string[], ids: string[], mode: SelectMode): string[] {
  const given = new Set(ids);
  if (mode === 'replace') return [...given];
  if (mode === 'remove') return current.filter((id) => !given.has(id));
  const had = new Set(current);
  const added = [...given].filter((id) => !had.has(id));
  const kept = mode === 'toggle' ? current.filter((id) => !given.has(id)) : current;
  return [...kept, ...added];
}

/** Whether a box drawn from one screen point to another takes what it crosses (right to
 * left) rather than only what it encloses (left to right). */
export function isCrossing(from: { x: number; y: number }, to: { x: number; y: number }): boolean {
  return to.x < from.x;
}

/** What a click selects: one item, or several to choose from, and what the narrowing set
 * aside (KiCad's Show More Choices). */
export interface Candidates {
  items: HitSummary[];
  more: HitSummary[];
}

/** One row of the Properties panel. */
export interface PropertyRow {
  name: string;
  value: string;
}

/** The most entries the pick list shows, as KiCad's menu does. */
export const PICK_LIMIT = 100;

const KIND_NAMES: Record<string, string> = {
  footprint: 'Footprint',
  pad: 'Pad',
  track: 'Track',
  arc: 'Arc track',
  via: 'Via',
  zone: 'Zone',
  shape: 'Shape',
  text: 'Text',
  field: 'Field',
  text_box: 'Text box',
  table: 'Table',
  dimension: 'Dimension',
  target: 'Target',
  group: 'Group',
  generator: 'Generator',
  barcode: 'Barcode',
  reference_image: 'Reference image',
  constraint: 'Constraint',
  point: 'Point',
  drill_map: 'Drill map',
  drill_chart: 'Drill chart',
};

/** A kind as people read it: `pad` is `Pad`, `drill_map` is `Drill map`. */
export function kindName(kind: string): string {
  if (KIND_NAMES[kind]) return KIND_NAMES[kind];
  const words = kind.replace(/_/g, ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** A pick list entry: the kind, then the label when it says more than the kind. */
export function hitTitle(hit: HitSummary): string {
  const kind = kindName(hit.kind);
  return hit.label && hit.label !== hit.kind ? `${kind} ${hit.label}` : kind;
}

function property(detail: ItemDetail, name: string): string | undefined {
  return detail.properties?.find((p) => p.name === name)?.value;
}

/** The Properties panel's heading for an item: its kind, and its reference, pad name, net or
 * text where it has one. */
export function itemTitle(detail: ItemDetail, footprints: FootprintInfo[]): string {
  const kind = kindName(detail.kind);
  let name: string | undefined;
  if (detail.kind === 'footprint') {
    name = property(detail, 'Reference');
  } else if (detail.kind === 'pad') {
    const owner = footprints.find((f) => f.id === detail.owner)?.reference ?? '';
    const number = property(detail, 'Pad Number');
    name = number ? `${owner}.${number}` : owner;
  } else if (detail.kind === 'text' || detail.kind === 'field') {
    name = property(detail, 'Text');
  } else {
    name = property(detail, 'Net') || undefined;
  }
  return name ? `${kind} ${name}` : kind;
}

/** A property's value with its unit. */
export function formatProperty(p: Property): string {
  if (!p.unit) return p.value;
  if (p.unit === 'deg') return `${p.value}°`;
  return `${p.value} ${p.unit}`;
}

/** A track's length, KiCad's Segment Length, as `get_item`'s geometry carries it for a track
 * or an arc track; null for anything else. */
export function trackLength(geometry: Geometry | null | undefined): number | null {
  if (geometry?.type === 'segment' || geometry?.type === 'arc') return geometry.length_mm ?? null;
  return null;
}

/** What the Properties panel says of several selected items: how many, and the length of
 * their tracks and arcs to two decimals when they have some. */
export function selectionNote(summary: { count: number; length: number }): string {
  const count = `${summary.count} items selected`;
  return summary.length > 0 ? `${count}, length ${summary.length.toFixed(2)} mm` : count;
}

/** The status bar's note of `n` zone fills that are out of date. */
export function staleFillsStatus(n: number): string {
  return n === 1 ? '1 zone fill is out of date' : `${n} zone fills are out of date`;
}

/** Millimetres as the properties give them: up to four decimals, no trailing zeros. */
function mm(v: number): string {
  return `${Number(v.toFixed(4))} mm`;
}

/**
 * The Properties panel's rows for an item: every property `get_item` gives, in KiCad's order,
 * with a track's length after its width. `preview` is where a dragged footprint is drawn, in
 * page mm; it stands in for the footprint's position until the move lands.
 */
export function propertyRows(
  detail: ItemDetail,
  preview: { x: number; y: number } | null = null,
): PropertyRow[] {
  const rows: PropertyRow[] = [];
  const length = trackLength(detail.geometry);
  for (const p of detail.properties ?? []) {
    let value = formatProperty(p);
    if (preview && detail.kind === 'footprint') {
      if (p.name === 'Position X') value = mm(preview.x);
      if (p.name === 'Position Y') value = mm(preview.y);
    }
    rows.push({ name: p.name, value });
    if (p.name === 'Width' && length !== null) rows.push({ name: 'Segment Length', value: mm(length) });
  }
  return rows;
}

/** A pick list entry's second line, as KiCad's menu adds the layer and a track's length:
 * where the item is, so entries with the same name tell apart. */
export function choiceNote(detail: ItemDetail): string {
  const layer = property(detail, 'Layer');
  if (detail.kind === 'track' || detail.kind === 'arc') {
    const length = trackLength(detail.geometry);
    return [layer, length === null ? '' : `length ${mm(length)}`].filter(Boolean).join(', ');
  }
  if (detail.kind === 'via') {
    const top = property(detail, 'Layer Top');
    const bottom = property(detail, 'Layer Bottom');
    return top && bottom ? `${top} to ${bottom}` : '';
  }
  if (detail.kind === 'footprint') {
    return [property(detail, 'Value'), layer].filter(Boolean).join(', ');
  }
  return layer ?? '';
}

/** The footprint a drag or a rotation of this item applies to: a footprint itself, or the
 * footprint that owns a pad, as KiCad promotes a pad to its footprint. Null for anything else,
 * a footprint's field or drawing included: the command takes it as it is. */
export function footprintOf(viewer: ViewerLike, id: string): string | null {
  const footprints = viewer.footprints();
  if (footprints.some((f) => f.id === id)) return id;
  let detail: { kind: string; owner?: string | null };
  try {
    detail = viewer.describe(id, '');
  } catch {
    return null;
  }
  const { kind, owner } = detail;
  return kind === 'pad' && owner && footprints.some((f) => f.id === owner) ? owner : null;
}

export type MenuAction =
  | { kind: 'move'; index: number }
  | { kind: 'choose'; index: number }
  | { kind: 'close' };

/** What a key does in the pick list of `count` entries with `index` the current one: the
 * arrows move (and wrap), Home and End jump, Enter or Space chooses, 1 to 9 choose that entry
 * (KiCad's accelerators), and Esc closes it. */
export function menuKey(key: string, index: number, count: number): MenuAction | null {
  if (count === 0) return key === 'Escape' ? { kind: 'close' } : null;
  switch (key) {
    case 'ArrowDown':
      return { kind: 'move', index: (index + 1) % count };
    case 'ArrowUp':
      return { kind: 'move', index: (index - 1 + count) % count };
    case 'Home':
      return { kind: 'move', index: 0 };
    case 'End':
      return { kind: 'move', index: count - 1 };
    case 'Enter':
    case ' ':
      return { kind: 'choose', index };
    case 'Escape':
      return { kind: 'close' };
  }
  if (/^[1-9]$/.test(key)) {
    const n = Number(key) - 1;
    return n < count ? { kind: 'choose', index: n } : null;
  }
  return null;
}
