<!-- Ported from KiCad: pcbnew/dialogs/panel_fp_lib_table.cpp and panel_fp_lib_table_base.cpp (PANEL_FP_LIB_TABLE: the global and project tabs, the grid, the row buttons, populateEnvironReadOnlyTable), common/libraries/lib_table_grid_data_model.cpp (LIB_TABLE_GRID_DATA_MODEL::GetColLabelValue, GetValue: the status column), common/dialogs/dialog_edit_library_tables.cpp @ 97647cd -->
<!-- Deliberate differences: those of lib/libtables.ts. There is no Add Existing, Reset Libraries or Migrate Libraries, a nested table can't be opened in a tab of its own, the options column is left out (a row keeps its options), and the only library formats offered are KiCad and Table, the ones read here. The path substitutions are those of both tables as they were read, and don't follow what is typed. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { get } from 'svelte/store';

  import type { LibraryList, LibraryScope, PathVariable } from '../../lib/api';
  import {
    addRow,
    editRow,
    moveRow,
    removeRow,
    tableProblem,
    tableState,
    writeTables,
    type EditTable,
    type EditTables,
  } from '../../lib/libtables';
  import type { BoardStore } from '../../lib/stores';
  import Dialog from '../Dialog.svelte';

  let { store }: { store: BoardStore } = $props();

  const TABS = [
    { id: 'global', label: 'Global Libraries' },
    { id: 'project', label: 'Project Specific Libraries' },
  ] as const;

  const key = untrack(() => get(store.dialog)?.key);
  const open = () => get(store.dialog)?.key === key;

  let tab = $state<LibraryScope>('global');
  let tables = $state.raw<EditTables>({ global: tableState([]), project: tableState([]) });
  /** Why a table couldn't be read; its tab can't be edited. */
  let unread = $state<Partial<Record<LibraryScope, string>>>({});
  let variables = $state<PathVariable[]>([]);
  let error = $state('');
  let busy = $state(true);
  /** The row the move and remove buttons act on: the last one pressed or typed in. */
  let current = $state(0);
  let body = $state<HTMLTableSectionElement>();

  const rows = $derived(tables[tab].rows);
  const locked = $derived(busy || unread[tab] !== undefined);

  onMount(async () => {
    const found = new Map<string, string>();
    for (const { id } of TABS) {
      try {
        const list = (await store.ask({ command: 'list_libraries', table: id })) as LibraryList;
        tables = { ...tables, [id]: tableState(list.libraries) };
        for (const v of list.variables ?? []) found.set(v.name, v.value);
      } catch (e) {
        unread[id] = e instanceof Error ? e.message : String(e);
      }
    }
    variables = [...found]
      .map(([name, value]) => ({ name, value }))
      .sort((a, b) => a.name.localeCompare(b.name));
    busy = false;
  });

  const change = (table: EditTable) => (tables = { ...tables, [tab]: table });

  async function add() {
    change(addRow(tables[tab]));
    current = rows.length - 1;
    await tick();
    body?.querySelector<HTMLInputElement>('tr:last-child input[aria-label="Nickname"]')?.focus();
  }

  function remove() {
    change(removeRow(tables[tab], current));
    current = Math.max(0, Math.min(current, rows.length - 1));
  }

  function move(by: number) {
    if (current + by < 0 || current + by >= rows.length) return;
    change(moveRow(tables[tab], current, by));
    current += by;
  }

  async function ok() {
    const problem = tableProblem(tables);
    if (problem) {
      tab = problem.scope;
      error = problem.message;
      return;
    }
    busy = true;
    error = '';
    const done = await writeTables(tables, (fields) => store.ask(fields), open);
    if (!open()) {
      if (done.error) store.say(done.error, true);
      return;
    }
    tables = done.tables;
    error = done.error;
    busy = false;
    if (!done.error) store.closeDialog();
  }
</script>

<Dialog
  title="Footprint Libraries"
  open
  {error}
  onok={() => void ok()}
  oncancel={() => {
    if (!busy) store.closeDialog();
  }}
  okDisabled={busy}
>
  <div role="tablist" aria-label="Library tables">
    {#each TABS as t (t.id)}
      <button
        type="button"
        role="tab"
        aria-selected={tab === t.id}
        onclick={() => ((tab = t.id), (current = 0))}
      >
        {t.label}
      </button>
    {/each}
  </div>

  {#if unread[tab]}<p class="unread" role="alert">{unread[tab]}</p>{/if}
  <div class="grid">
    <table aria-label="Libraries">
      <thead>
        <tr>
          <th><span class="sr-only">Status</span></th>
          <th>Enable</th>
          <th>Nickname</th>
          <th>Library Path</th>
          <th>Library Format</th>
          <th>Description</th>
        </tr>
      </thead>
      <tbody bind:this={body}>
        {#each rows as row, i (row.key)}
          {@const edit = (values: Parameters<typeof editRow>[2]) =>
            change(editRow(tables[tab], i, values))}
          <tr
            class:current={current === i}
            onfocusin={() => (current = i)}
            onpointerdown={() => (current = i)}
          >
            <td>
              {#if row.error}
                <span class="warn" role="img" aria-label={row.error} title={row.error}>!</span>
              {/if}
            </td>
            <td>
              <input
                type="checkbox"
                aria-label="Enable"
                checked={row.enabled}
                disabled={busy}
                onchange={(e) => edit({ enabled: e.currentTarget.checked })}
              />
            </td>
            <td>
              <input
                aria-label="Nickname"
                value={row.name}
                disabled={busy}
                spellcheck="false"
                oninput={(e) => edit({ name: e.currentTarget.value })}
              />
            </td>
            <td>
              <input
                class="path mono"
                aria-label="Library Path"
                value={row.uri}
                disabled={busy}
                spellcheck="false"
                oninput={(e) => edit({ uri: e.currentTarget.value })}
              />
            </td>
            <td>
              <select
                aria-label="Library Format"
                value={row.type}
                disabled={busy}
                onchange={(e) => edit({ type: e.currentTarget.value })}
              >
                {#each ['KiCad', 'Table'] as type (type)}<option>{type}</option>{/each}
                {#if row.type !== 'KiCad' && row.type !== 'Table'}<option>{row.type}</option>{/if}
              </select>
            </td>
            <td>
              <input
                aria-label="Description"
                value={row.description}
                disabled={busy}
                oninput={(e) => edit({ description: e.currentTarget.value })}
              />
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  <div class="buttons">
    <button type="button" disabled={locked} onclick={() => void add()}>Add empty row to table</button>
    <button type="button" disabled={locked || current <= 0} onclick={() => move(-1)}>Move up</button>
    <button type="button" disabled={locked || current >= rows.length - 1} onclick={() => move(1)}>
      Move down
    </button>
    <button type="button" disabled={locked || rows.length === 0} onclick={remove}>
      Remove library from table
    </button>
  </div>

  <h3>Available path substitutions:</h3>
  <div class="variables">
    <table aria-label="Path substitutions">
      <tbody>
        {#each variables as v (v.name)}
          <tr>
            <td class="mono">{`\${${v.name}}`}</td>
            <td class="mono">{v.value}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</Dialog>

<style>
  [role='tablist'] {
    display: flex;
    gap: var(--sp-2);
    border-bottom: 1px solid var(--line);
  }
  [role='tab'] {
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--text-dim);
    font-weight: 600;
    box-shadow: inset 0 -2px transparent;
  }
  [role='tab'][aria-selected='true'] {
    color: var(--text);
    box-shadow: inset 0 -2px var(--accent);
  }
  .grid {
    width: min(820px, 80vw);
    height: min(300px, 40vh);
    overflow: auto;
    border-bottom: 1px solid var(--line);
  }
  table {
    border-collapse: collapse;
  }
  .grid table {
    width: 100%;
  }
  th {
    position: sticky;
    top: 0;
    padding: var(--sp-2);
    text-align: left;
    font-weight: 600;
    color: var(--text-dim);
    background: var(--bg-panel);
  }
  td {
    padding: 1px var(--sp-2);
  }
  tr.current {
    background: var(--accent-soft);
  }
  .grid input:not([type='checkbox']) {
    width: 100%;
    min-width: 90px;
  }
  .grid input.path {
    min-width: 260px;
  }
  .warn {
    display: inline-block;
    width: 1.2em;
    text-align: center;
    font-weight: 700;
    color: var(--danger);
  }
  .unread {
    color: var(--danger);
  }
  .buttons {
    display: flex;
    gap: var(--sp-3);
    padding: var(--sp-3) 0;
  }
  h3 {
    margin: var(--sp-3) 0;
    font-size: var(--text-sm);
    font-weight: 600;
  }
  .variables {
    max-width: min(820px, 80vw);
    max-height: 110px;
    overflow: auto;
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
</style>
