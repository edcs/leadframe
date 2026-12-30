// Ported from KiCad: common/widgets/properties_panel.cpp (PROPERTIES_PANEL::rebuildProperties: only the properties every selected item has and shows, grouped; extractValueAndWritability: a property is dropped where the items' choices differ, read-only where one item's is, and unspecified where the values differ) @ 97647cd
// Deliberate differences: groups and properties are in the order of the item selected first, where KiCad takes the type with the lowest type hash. A property whose type differs between the items is dropped, lengths and coordinates aside. KiCad's category buttons (add a field or a custom property), its dynamic properties and the empty Custom Properties group aren't ported, nor is the leaving out of a via stitch's read-only vias. A track on its own gets its Segment Length after its width, which is Leadframe's own.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the Properties panel shows of the selected items.
import type { PropertyInfo, PropertyList } from './api';
import { trackLength } from './selection';
import type { Described } from './stores';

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
    if (!info || info.shown === false || !sameKind(first, info)) return null;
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
  return [...groups].map(([name, rows]) => ({ name, rows }));
}

const SUFFIX: Record<string, string> = { mm: ' mm', deg: '°', mm2: ' mm²' };

/** A value with its unit, as the panel shows it. */
export function shownValue(value: string, unit: string | undefined): string {
  return value + (unit ? (SUFFIX[unit] ?? ` ${unit}`) : '');
}

/** What a field shows for values that differ: KiCad's `INDETERMINATE_STATE`. */
export const MIXED = '-- mixed values --';
