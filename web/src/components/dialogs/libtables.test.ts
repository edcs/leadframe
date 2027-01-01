// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';

import type { LibraryRow } from '../../lib/api';
import {
  addRow,
  editRow,
  moveRow,
  removeRow,
  tableProblem,
  tableState,
  writeTables,
  type EditTables,
} from '../../lib/libtables';
import type { Fields } from '../../lib/stores';

const row = (name: string, scope: 'global' | 'project' = 'global'): LibraryRow => ({
  name,
  scope,
  type: 'KiCad',
  uri: `/libs/${name}.pretty`,
  description: '',
  enabled: true,
  hidden: false,
  loads: true,
});

const tables = (global: string[], project: string[] = []): EditTables => ({
  global: tableState(global.map((n) => row(n))),
  project: tableState(project.map((n) => row(n, 'project'))),
});

/** A send that records what it is given, and refuses the command numbered `refuse`, and as the
 * server does a change that gives neither `row` nor `position`. */
function sender(refuse = -1) {
  const sent: Fields[] = [];
  const send = async (fields: Fields) => {
    if (sent.length === refuse) throw new Error('Library table is read-only');
    if (fields.action === 'change' && !fields.row && fields.position === undefined) {
      throw new Error('change needs `row` or `position`');
    }
    sent.push(fields);
  };
  return { sent, send };
}

describe('the library table editor', () => {
  it('added_moved_and_removed_rows_send_their_commands_in_order', async () => {
    let t = tables(['A', 'B', 'C'], ['P']);
    t.global = removeRow(t.global, 0);
    t.global = moveRow(t.global, 1, -1);
    t.project = addRow(t.project);
    t.project = editRow(t.project, 1, { name: ' Mine ', uri: '${KIPRJMOD}/mine.pretty' });
    const { sent, send } = sender();
    const done = await writeTables(t, send);
    expect(done.error).toBe('');
    expect(sent).toEqual([
      { command: 'set_library_table', action: 'remove', name: 'A', global: true },
      { command: 'set_library_table', action: 'change', name: 'C', position: 0, global: true },
      {
        command: 'set_library_table',
        action: 'add',
        name: 'Mine',
        row: { uri: '${KIPRJMOD}/mine.pretty', type: 'KiCad', description: '', enabled: true },
      },
    ]);
    // Nothing is left to write.
    const again = sender();
    await writeTables(done.tables, again.send);
    expect(again.sent).toEqual([]);
  });

  it('only_the_fields_edited_are_sent_and_a_moved_row_goes_in_one_command', async () => {
    let t = tables(['A', 'B', 'C', 'D']);
    for (let i = 0; i < 3; i++) t.global = moveRow(t.global, i, 1);
    t.global = editRow(t.global, 0, { enabled: false });
    const { sent, send } = sender();
    await writeTables(t, send);
    expect(sent).toEqual([
      {
        command: 'set_library_table',
        action: 'change',
        name: 'B',
        row: { enabled: false },
        global: true,
      },
      { command: 'set_library_table', action: 'change', name: 'A', position: 3, global: true },
    ]);
  });

  it('two_rows_can_swap_their_nicknames', async () => {
    let t = tables(['A', 'B']);
    t.global = editRow(t.global, 0, { name: 'B' });
    t.global = editRow(t.global, 1, { name: 'A' });
    const { sent, send } = sender();
    await writeTables(t, send);
    expect(sent.map((f) => [f.name, (f.row as { name: string }).name])).toEqual([
      ['A', 'A~'],
      ['B', 'A'],
      ['A~', 'B'],
    ]);
  });

  it('a_partial_failure_says_which_rows_were_written', async () => {
    let t = tables(['A', 'B'], []);
    t.global = editRow(t.global, 0, { description: 'first' });
    t.global = editRow(t.global, 1, { description: 'second' });
    t.project = addRow(t.project);
    t.project = editRow(t.project, 0, { name: 'Mine', uri: '/mine.pretty' });
    const { sent, send } = sender(1);
    const done = await writeTables(t, send);
    expect(sent).toHaveLength(1);
    expect(done.error).toBe(
      'Written: global “A”. Not written: global “B” (Library table is read-only), ' +
        'project “Mine”.',
    );
    // OK again sends only the rest.
    const again = sender();
    await writeTables(done.tables, again.send);
    expect(again.sent.map((f) => f.name)).toEqual(['B', 'Mine']);
  });

  it('a_row_left_under_its_passing_nickname_is_partly_written', async () => {
    let t = tables(['A', 'B']);
    t.global = editRow(t.global, 0, { name: 'B' });
    t.global = editRow(t.global, 1, { name: 'A' });
    const done = await writeTables(t, sender(2).send);
    expect(done.error).toBe(
      'Written: global “A”. Partly written: global “B” is now “A~”. ' +
        'Not written: global “B” (Library table is read-only).',
    );
  });

  it('checks_the_tables_as_kicad_does_and_drops_rows_with_no_path', async () => {
    let t = tables(['A']);
    t.project = addRow(t.project);
    // KiCad deletes a row with no path without a word.
    expect(tableProblem(t)).toBeNull();
    const { sent, send } = sender();
    await writeTables(t, send);
    expect(sent).toEqual([]);

    t.project = editRow(t.project, 0, { uri: '/x.pretty' });
    expect(tableProblem(t)).toEqual({ scope: 'project', message: 'Library must have a nickname.' });
    t.project = editRow(t.project, 0, { name: 'a:b' });
    expect(tableProblem(t)?.message).toBe("Illegal character ':' in nickname 'a:b'.");
    t.project = editRow(t.project, 0, { name: 'A' });
    expect(tableProblem(t)).toBeNull();
    t.global = addRow(t.global);
    t.global = editRow(t.global, 1, { name: 'A ', uri: '/y.pretty' });
    expect(tableProblem(t)).toEqual({
      scope: 'global',
      message: "Multiple libraries cannot share the same nickname ('A').",
    });
  });
});
