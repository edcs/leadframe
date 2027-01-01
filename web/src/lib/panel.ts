// Ported from KiCad: common/widgets/properties_panel.cpp (PROPERTIES_PANEL::rebuildProperties: only the properties every selected item has and shows, grouped; extractValueAndWritability: a property is dropped where the items' choices differ, read-only where one item's is, and unspecified where the values differ), and pcbnew/widgets/pcb_properties_panel.cpp (PCB_PROPERTIES_PANEL::valueChanged: with free pads off, the default, a pad's Position X or Y moves its footprint, one selected pad after another) @ 97647cd
// Deliberate differences: groups and properties are in the order of the item selected first, where KiCad takes the type with the lowest type hash. A property whose type differs between the items is dropped, lengths and coordinates aside. A footprint's user fields show as KiCad's dynamic properties do; its custom properties, category buttons (add a field or a custom property) and empty Custom Properties group aren't ported, nor is the leaving out of a via stitch's read-only vias. A track on its own gets its Segment Length after its width, which is Leadframe's own, as is Fill Out of Date, the read-only row zones get while their fills are all out of date.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the Properties panel shows of the selected items.
import type { PropertyInfo, PropertyList } from './api';
import { trackLength } from './selection';
import type { Described, Fields } from './stores';
import { parseValue, UNIT_OF, type ValueKind } from './units';

export interface PanelItem {
  detail: Described;
  props: PropertyList;
}

export interface PanelRow {
  name: string;
  /** `describe_properties`'s type. */
  type: string;
  unit?: string;
  choices: string[];
  readOnly: boolean;
  /** The value every item shares, as `get_item` writes it; undefined when it is mixed, or an
   * override that isn't set. */
  value: string | undefined;
  /** The items' values differ. */
  mixed: boolean;
}

export interface PanelGroup {
  name: string;
  rows: PanelRow[];
}

const inMm = (type: string) => type === 'length' || type === 'coord';

const sameList = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);

const sameKind = (a: PropertyInfo, b: PropertyInfo) =>
  (a.type === b.type || (inMm(a.type) && inMm(b.type))) && sameList(a.choices, b.choices);

/** An item's values and property descriptions, by name. */
interface Read {
  values: Map<string, string>;
  infos: Map<string, PropertyInfo>;
}

/** The row of a property of the first item, or null where not every item has it. */
function rowOf(first: PropertyInfo, items: Read[]): PanelRow | null {
  let value: string | undefined;
  let mixed = false;
  let readOnly = false;
  for (const [i, item] of items.entries()) {
    const info = item.infos.get(first.name);
    // A user field and another item's property of its name aren't one: `set_properties` would
    // skip the field.
    if (!info || info.shown === false || !info.dynamic !== !first.dynamic || !sameKind(first, info)) return null;
    readOnly ||= info.read_only;
    const own = item.values.get(first.name);
    if (i === 0) value = own;
    else mixed ||= own !== value;
  }
  return {
    name: first.name,
    type: first.type,
    unit: first.unit ?? undefined,
    choices: first.choices,
    readOnly,
    value: mixed ? undefined : value,
    mixed,
  };
}

/** The properties every item has, grouped and ordered as KiCad's panel has them. */
export function panelRows(items: PanelItem[]): PanelGroup[] {
  if (items.length === 0) return [];
  const read = items.map(({ detail, props }) => ({
    values: new Map((detail.properties ?? []).map((p) => [p.name, p.value])),
    infos: new Map(props.properties.map((p) => [p.name, p])),
  }));
  const length = items.length === 1 ? trackLength(items[0].detail.geometry) : null;
  const groups = new Map<string, PanelRow[]>();
  for (const info of items[0].props.properties) {
    const row = rowOf(info, read);
    if (!row) continue;
    let rows = groups.get(info.group);
    if (!rows) groups.set(info.group, (rows = []));
    rows.push(row);
    if (info.name === 'Width' && length !== null) {
      rows.push({
        name: 'Segment Length',
        type: 'length',
        unit: 'mm',
        choices: [],
        readOnly: true,
        value: String(Number(length.toFixed(4))),
        mixed: false,
      });
    }
  }
  const out = [...groups].map(([name, rows]) => ({ name, rows }));
  if (items.every(({ detail }) => detail.fill_stale === true)) {
    out.at(-1)?.rows.push({
      name: 'Fill Out of Date',
      type: 'string',
      choices: [],
      readOnly: true,
      value: 'Yes',
      mixed: false,
    });
  }
  return out;
}

const SUFFIX: Record<string, string> = { mm: ' mm', deg: '°', mm2: ' mm²' };

/** A value with its unit, as the panel shows it. */
export function shownValue(value: string, unit: string | undefined): string {
  return value + (unit ? (SUFFIX[unit] ?? ` ${unit}`) : '');
}

/** What a field shows for values that differ: KiCad's `INDETERMINATE_STATE`. */
export const MIXED = '-- mixed values --';

const VALUE_KINDS: Record<string, ValueKind> = {
  length: 'length',
  coord: 'length',
  angle: 'angle',
  area: 'area',
  int: 'number',
  float: 'number',
  ratio: 'number',
};

/** Whether what a field would send is what the board shows: the same text, or for a number the
 * same value. */
export function sameAsShown(text: string, shown: string, type: string): boolean {
  if (shown === MIXED) return false;
  const kind = VALUE_KINDS[type];
  if (!kind || text.trim() === '' || shown === '') return text === shown;
  return parseValue(text, kind, UNIT_OF[kind]) === parseValue(shown, kind, UNIT_OF[kind]);
}

/** Whether a committed text needn't be sent: the placeholder for mixed values, which says
 * nothing, or the board's value. While an earlier value is on its way the board's is about to
 * change, so no value is taken as the same. */
export function nothingToSend(text: string, shown: string, type: string, pending: boolean): boolean {
  return text === MIXED || (!pending && sameAsShown(text, shown, type));
}

/** A selected item as a change of position needs it: where it is, and its footprint when it is
 * a part of one. */
export interface Placed {
  id: string;
  footprint: string | null;
  pad: boolean;
  x: number;
  y: number;
}

/** The commands that set `name` to `value` on the items, in their order: a footprint's pad
 * moves the footprint by what takes the pad there, after the moves before it; any other item is
 * set itself. */
export function positionCommands(items: Placed[], name: 'Position X' | 'Position Y', value: number): Fields[] {
  const axis = name === 'Position X' ? 'x' : 'y';
  /** How far each footprint has moved so far. */
  const moved = new Map<string, number>();
  const commands: Fields[] = [];
  for (const item of items) {
    const last = commands.at(-1);
    if (item.pad && item.footprint !== null) {
      const before = moved.get(item.footprint) ?? 0;
      // Whole nanometres, as the positions are.
      const delta = Number((value - item[axis] - before).toFixed(6));
      if (delta === 0) continue;
      moved.set(item.footprint, before + delta);
      const same = last?.command === 'move_items' && (last.ids as string[])[0] === item.footprint;
      const by = Number((delta + (same ? (last[axis === 'x' ? 'dx' : 'dy'] as number) : 0)).toFixed(6));
      const move: Fields = {
        command: 'move_items',
        ids: [item.footprint],
        dx: axis === 'x' ? by : 0,
        dy: axis === 'y' ? by : 0,
      };
      if (same) commands[commands.length - 1] = move;
      else commands.push(move);
    } else {
      // A footprint set here carries its pads.
      moved.set(item.id, value - item[axis]);
      if (last?.command === 'set_properties') (last.ids as string[]).push(item.id);
      else commands.push({ command: 'set_properties', ids: [item.id], properties: { [name]: value } });
    }
  }
  return commands;
}
