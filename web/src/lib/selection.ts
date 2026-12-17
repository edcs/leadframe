// SPDX-License-Identifier: GPL-3.0-or-later
// What the selection shows: an item's properties as rows, the names in the pick list, and the
// keys the pick list takes.
import type { Geometry, ItemDetail, Property } from './api';
import type { FootprintInfo, ViewerLike } from './stores';

/** An item under the pointer, as the viewer's `hits` and `selection_candidates` list it. */
export interface HitSummary {
  id: string;
  kind: string;
  label: string;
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

/** How long a track is along its centre line, in mm: a segment's or an arc's. */
export function trackLength(geometry: Geometry | null | undefined): number | null {
  if (!geometry) return null;
  if (geometry.type === 'segment') {
    return Math.hypot(geometry.end.x - geometry.start.x, geometry.end.y - geometry.start.y);
  }
  if (geometry.type === 'arc') {
    const { center: c, start: s, mid: m, end: e, radius_mm: r } = geometry;
    const angle = (p: { x: number; y: number }) => Math.atan2(p.y - c.y, p.x - c.x);
    const turn = (a: number) => ((a % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI);
    const a0 = angle(s);
    // The sweep from start to end that passes through the middle point.
    const toMid = turn(angle(m) - a0);
    const toEnd = turn(angle(e) - a0);
    const sweep = toMid <= toEnd ? toEnd : 2 * Math.PI - toEnd;
    return r * (sweep === 0 ? 2 * Math.PI : sweep);
  }
  return null;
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
  const length =
    detail.kind === 'track' || detail.kind === 'arc' ? trackLength(detail.geometry) : null;
  for (const p of detail.properties ?? []) {
    let value = formatProperty(p);
    if (preview && detail.kind === 'footprint') {
      if (p.name === 'Position X') value = mm(preview.x);
      if (p.name === 'Position Y') value = mm(preview.y);
    }
    rows.push({ name: p.name, value });
    if (p.name === 'Width' && length !== null) rows.push({ name: 'Length', value: mm(length) });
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
 * footprint that owns a pad, a field or a drawing, as KiCad promotes a pad to its footprint.
 * Null for an item no footprint owns. */
export function footprintOf(viewer: ViewerLike, id: string): string | null {
  const footprints = viewer.footprints();
  if (footprints.some((f) => f.id === id)) return id;
  let owner: string | null | undefined;
  try {
    owner = viewer.describe(id, '').owner;
  } catch {
    return null;
  }
  return owner && footprints.some((f) => f.id === owner) ? owner : null;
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
