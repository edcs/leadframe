// Ported from KiCad: pcbnew/dialogs/panel_fp_lib_table.cpp (PANEL_FP_LIB_TABLE::TransferDataFromWindow, PANEL_FP_LIB_TABLE::appendRowHandler), common/lib_table_grid_tricks.cpp (LIB_TABLE_GRID_TRICKS::VerifyTable, AppendRowHandler, DeleteRowHandler, MoveUpHandler, MoveDownHandler) @ 97647cd
// Deliberate differences: KiCad saves each changed table whole. Here OK sends one `set_library_table` for each changed row, the global table first: the removals, then the rows in the panel's order, a row moved only when the others can't stay where they are. A nickname that one row gives up to another is changed to a passing one first. A command that is refused stops the rest, and what was written stays written.
// SPDX-License-Identifier: GPL-3.0-or-later
// The footprint library tables as the editor holds them, and the commands its OK sends.
import type { LibraryRow, LibraryScope } from './api';
import type { Fields } from './stores';

/** A row as a table holds it. */
export interface TableValues {
  name: string;
  uri: string;
  type: string;
  description: string;
  enabled: boolean;
}

export interface EditRow extends TableValues {
  /** Tells a row from the others, whatever it is renamed to. */
  key: number;
  /** Why the library the file names doesn't load. */
  error?: string;
}

export interface EditTable {
  /** As the panel shows them. */
  rows: EditRow[];
  /** As the file holds them. */
  base: EditRow[];
}

export type EditTables = Record<LibraryScope, EditTable>;

const SCOPES: LibraryScope[] = ['global', 'project'];
/** The characters KiCad trims from a nickname and a path (`wxString::Trim`). */
const trim = (text: string) => text.replace(/^[ \t\n\r\v\f]+|[ \t\n\r\v\f]+$/g, '');

let keys = 0;

export function tableState(rows: LibraryRow[]): EditTable {
  const held = rows.map((r) => ({
    key: ++keys,
    name: r.name,
    uri: r.uri,
    type: r.type,
    description: r.description,
    enabled: r.enabled,
    error: r.error ?? undefined,
  }));
  return { rows: held, base: held };
}

/** "Add empty row to table": a new row of KiCad's own type, at the end. */
export function addRow(table: EditTable): EditTable {
  const row = { key: ++keys, name: '', uri: '', type: 'KiCad', description: '', enabled: true };
  return { ...table, rows: [...table.rows, row] };
}

export function editRow(table: EditTable, index: number, values: Partial<TableValues>): EditTable {
  const rows = table.rows.map((row, i) => (i === index ? { ...row, ...values } : row));
  return { ...table, rows };
}

export function removeRow(table: EditTable, index: number): EditTable {
  return { ...table, rows: table.rows.filter((_, i) => i !== index) };
}

export function moveRow(table: EditTable, index: number, by: number): EditTable {
  const to = index + by;
  if (to < 0 || to >= table.rows.length) return table;
  const rows = [...table.rows];
  [rows[index], rows[to]] = [rows[to], rows[index]];
  return { ...table, rows };
}

/** The rows OK saves: KiCad drops a row with no library path without a word. */
const saved = (table: EditTable) => table.rows.filter((r) => trim(r.uri) !== '');

/** What KiCad's checks refuse, with the table it is in, or null. */
export function tableProblem(
  tables: EditTables,
): { scope: LibraryScope; message: string } | null {
  for (const scope of SCOPES) {
    const names = saved(tables[scope]).map((r) => trim(r.name));
    for (const name of names) {
      if (name === '') return { scope, message: 'Library must have a nickname.' };
      // `LIB_ID::FindIllegalLibraryNameChar`.
      const illegal = [...name].find((c) => c < ' ' || c === '\\' || c === ':');
      if (illegal) {
        return { scope, message: `Illegal character '${illegal}' in nickname '${name}'.` };
      }
    }
    const twice = names.find((name, i) => names.indexOf(name) !== i);
    if (twice !== undefined) {
      const message = `Multiple libraries cannot share the same nickname ('${twice}').`;
      return { scope, message };
    }
  }
  return null;
}

/** One command, and the table's file once it has run. */
interface Step {
  scope: LibraryScope;
  key: number;
  label: string;
  fields: Fields;
  base: EditRow[];
}

/** The keys of the rows that can stay where they are: the most that already are in the
 * panel's order (a longest increasing subsequence). */
function unmoved(rows: EditRow[], file: EditRow[]): Set<number> {
  const at = rows
    .map((r) => ({ key: r.key, at: file.findIndex((b) => b.key === r.key) }))
    .filter((r) => r.at >= 0);
  /** `ends[n]` is the row that ends the best run of length n + 1. */
  const ends: number[] = [];
  const before: number[] = [];
  at.forEach((row, i) => {
    let n = ends.findIndex((end) => at[end].at > row.at);
    if (n < 0) n = ends.length;
    before[i] = n > 0 ? ends[n - 1] : -1;
    ends[n] = i;
  });
  const keep = new Set<number>();
  for (let i = ends.at(-1) ?? -1; i >= 0; i = before[i]) keep.add(at[i].key);
  return keep;
}

function steps(scope: LibraryScope, table: EditTable): Step[] {
  const rows = saved(table);
  const out: Step[] = [];
  let file = table.base;
  const global = scope === 'global' ? { global: true } : {};
  const push = (key: number, name: string, fields: object, next: EditRow[]) => {
    file = next;
    const label = `${scope} “${name}”`;
    const command = { command: 'set_library_table' as const, ...fields, ...global };
    out.push({ scope, key, label, fields: command, base: next });
  };
  const change = (row: EditRow, to: EditRow, fields: object) =>
    file.map((b) => (b.key === row.key ? to : b));

  for (const gone of table.base.filter((b) => !rows.some((r) => r.key === b.key))) {
    const next = file.filter((b) => b.key !== gone.key);
    push(gone.key, gone.name, { action: 'remove', name: gone.name }, next);
  }

  // The nicknames one row takes from another are freed first.
  for (const held of file) {
    const row = rows.find((r) => r.key === held.key)!;
    const renamed = trim(row.name) !== trim(held.name);
    const wanted = rows.some((r) => r.key !== held.key && trim(r.name) === trim(held.name));
    if (!renamed || !wanted) continue;
    let name = trim(row.name);
    // Its own new nickname is another row's for now, as in a swap: it passes through a third.
    if (file.some((b) => b.key !== held.key && trim(b.name) === name)) {
      name = `${held.name}~`;
      while ([...rows, ...file].some((r) => trim(r.name) === name)) name += '~';
    }
    const to = { ...held, name };
    const fields = { action: 'change', name: held.name, row: { name } };
    push(held.key, row.name, fields, change(held, to, fields));
  }

  const stay = unmoved(rows, file);
  rows.forEach((row, i) => {
    const held = file.find((b) => b.key === row.key);
    const others = file.filter((b) => b.key !== row.key);
    // Right after the row before it in the panel, which is in its place by now.
    const position = i === 0 ? 0 : others.findIndex((b) => b.key === rows[i - 1].key) + 1;
    const to = { ...row, name: trim(row.name), uri: trim(row.uri) };
    const next = [...others.slice(0, position), to, ...others.slice(position)];
    const values = {
      uri: to.uri,
      type: to.type,
      description: to.description,
      enabled: to.enabled,
    };
    if (!held) {
      const at = position === others.length ? {} : { position };
      push(row.key, to.name, { action: 'add', name: to.name, row: values, ...at }, next);
      return;
    }
    const changed: Partial<TableValues> = {};
    if (to.name !== trim(held.name)) changed.name = to.name;
    if (to.uri !== trim(held.uri)) changed.uri = to.uri;
    if (to.type !== held.type) changed.type = to.type;
    if (to.description !== held.description) changed.description = to.description;
    if (to.enabled !== held.enabled) changed.enabled = to.enabled;
    const moved = !stay.has(row.key);
    const fields = {
      action: 'change',
      name: held.name,
      ...(Object.keys(changed).length > 0 ? { row: changed } : {}),
      ...(moved ? { position } : {}),
    };
    if (moved) push(row.key, to.name, fields, next);
    else if ('row' in fields) push(row.key, to.name, fields, change(held, to, fields));
  });
  return out;
}

export interface Written {
  /** The tables, with their files as they are now: OK again writes only the rest. */
  tables: EditTables;
  /** Which rows were written and which weren't, when a command was refused; else empty. */
  error: string;
}

/** OK: sends the commands of the rows that changed, one at a time, and stops at the first
 * refused, or once `still` says the editor is gone. */
export async function writeTables(
  tables: EditTables,
  send: (fields: Fields) => Promise<unknown>,
  still: () => boolean = () => true,
): Promise<Written> {
  const all = SCOPES.flatMap((scope) => steps(scope, tables[scope]));
  const done = { ...tables };
  for (const [i, step] of all.entries()) {
    try {
      if (!still()) throw new Error('the editor was closed');
      await send(step.fields);
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      const rest = all.slice(i);
      const unfinished = new Set(rest.map((s) => s.key));
      const written = all.slice(0, i).filter((s) => !unfinished.has(s.key));
      const [first, ...others] = [...new Map(rest.map((s) => [s.key, s.label])).values()];
      const list = [...new Set(written.map((s) => s.label))].join(', ') || 'none';
      const refused = [`${first} (${why})`, ...others].join(', ');
      // A row with a command run and another left is on disk as neither it was nor it will be.
      const partly = new Map(
        all
          .slice(0, i)
          .filter((s) => unfinished.has(s.key))
          .map((s) => {
            const now = done[s.scope].base.find((b) => b.key === s.key)?.name;
            return [s.key, `${s.label} is now “${now}”`];
          }),
      );
      const between = partly.size ? ` Partly written: ${[...partly.values()].join(', ')}.` : '';
      return { tables: done, error: `Written: ${list}.${between} Not written: ${refused}.` };
    }
    done[step.scope] = { ...done[step.scope], base: step.base };
  }
  return { tables: done, error: '' };
}
