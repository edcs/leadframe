<!-- Ported from KiCad: common/widgets/wx_grid.cpp (WX_GRID: OnAddRow, OnDeleteRows, OnMoveRowUp, OnMoveRowDown), common/grid_tricks.cpp (GRID_TRICKS: Enter, Tab and Delete) @ 97647cd -->
<!-- Deliberate differences: a cell is a box of its own, which holds everything selected when it is reached, so typing replaces it and Delete clears it, and Enter on the last row adds a row at once, where KiCad's first Enter ends a cell's edit. Tab keeps the browser's order: it passes over greyed cells and goes on to the next row. One row is deleted at a time, the one last in. There is no copy and paste of blocks of cells, no context menu, and columns aren't hidden or sized. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts" module>
  import type { Row } from './grid';

  export interface Column {
    key: string;
    label: string;
    kind: 'text' | 'length' | 'check' | 'select' | 'colour';
    tip?: string;
    /** A select's choices. */
    choices?: readonly string[] | ((row: Row) => readonly string[]);
    /** What a select shows for a choice, where that isn't the choice itself. */
    text?: (choice: string) => string;
    /** A length that can be left empty. */
    nullable?: (row: Row, index: number) => boolean;
    disabled?: (row: Row, index: number) => boolean;
    /** What a text cell keeps of what is typed. */
    filter?: (text: string) => string;
  }

  let serial = 0;
</script>

<script lang="ts">
  import { tick, untrack } from 'svelte';

  import { movedRow, nextRow, sortedRows, withoutRow, withRow } from './grid';
  import Value from './Value.svelte';
  import './setup.css';

  let {
    name,
    columns,
    rows,
    onchange,
    onproblem,
    rowLabels,
    add,
    remove,
    move,
    sort,
    enterAdds = false,
    oncommit,
    oncursor,
    onheader,
  }: {
    /** The table's name, which also sets its boxes' problems apart. */
    name: string;
    columns: Column[];
    rows: Row[];
    onchange: (rows: Row[]) => void;
    onproblem: (box: string, message: string | null) => void;
    /** The names of a grid whose rows are fixed. */
    rowLabels?: string[];
    add?: { label: string; row: () => Row; at?: 'start' | 'end' };
    /** `remove` takes the row out itself when it has more to change than the rows. */
    remove?: { label: string; remove?: (index: number) => boolean };
    move?: { can: (index: number, delta: -1 | 1) => boolean };
    sort?: { label: string; keys: string[] };
    /** Enter on the last row adds one, as in the grids KiCad gives an add handler. */
    enterAdds?: boolean;
    /** A text cell was left with another text than it was reached with. */
    oncommit?: (id: number, index: number, key: string, before: string) => void;
    /** The row the focus is in. */
    oncursor?: (index: number) => void;
    onheader?: (key: string) => void;
  } = $props();

  let table: HTMLTableElement;
  let cursor = $state<number | null>(null);
  /** A number for each row, which stays with it as rows come, go and move. */
  let ids = $state.raw<number[]>(untrack(() => rows.map(() => ++serial)));
  const items = $derived(rows.map((row, i) => ({ row, id: ids[i] ?? -i - 1 })));
  const at = $derived(cursor !== null && cursor < rows.length ? cursor : null);

  function set(index: number, key: string, value: unknown) {
    onchange(rows.map((row, i) => (i === index ? { ...row, [key]: value } : row)));
  }

  const inputAt = (row: number, col: number) =>
    table.querySelector<HTMLElement>(`[data-row="${row}"][data-col="${col}"] :is(input, select)`);

  function point(index: number) {
    cursor = index;
    oncursor?.(index);
  }

  async function addRow() {
    const start = add!.at === 'start';
    const index = start ? 0 : rows.length;
    ids = withRow(ids, ++serial, add!.at);
    onchange(withRow(rows, add!.row(), add!.at));
    await tick();
    point(index);
    inputAt(index, 0)?.focus();
  }

  function removeRow() {
    const index = at!;
    const kept = withoutRow(ids, index);
    if (remove!.remove) {
      // A row that stays keeps its number, and so what is typed in it.
      if (!remove!.remove(index)) return;
    } else onchange(withoutRow(rows, index));
    ids = kept;
    cursor = null;
  }

  function moveRow(delta: -1 | 1) {
    const index = at!;
    ids = movedRow(ids, index, delta);
    onchange(movedRow(rows, index, delta));
    point(index + delta);
  }

  function sortRows() {
    cursor = null;
    ids = rows.map(() => ++serial);
    onchange(sortedRows(rows, sort!.keys));
  }

  const spot = (target: EventTarget | null) => {
    const td = (target as Element).closest<HTMLElement>('td[data-row]');
    return td ? { row: Number(td.dataset.row), col: Number(td.dataset.col) } : null;
  };

  /** The text a cell was reached with. */
  let before = '';
  /** A click that reaches a cell leaves all of it selected. */
  let reaching = false;

  function focusin(e: FocusEvent) {
    const cell = spot(e.target);
    if (!cell) return;
    point(cell.row);
    const input = e.target;
    if (input instanceof HTMLInputElement && input.type === 'text') {
      before = input.value;
      input.select();
    }
  }

  function keys(e: KeyboardEvent) {
    const cell = spot(e.target);
    if (!cell || e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === 'Enter') {
      // Enter is the grid's, and not the dialog's OK.
      e.preventDefault();
      e.stopPropagation();
      const to = nextRow(cell.row, rows.length);
      if (to !== null) inputAt(to, cell.col)?.focus();
      else if (enterAdds && !e.shiftKey) void addRow();
    } else if (e.key === 'Delete' && !(e.target as HTMLInputElement).disabled) {
      // A text box holds its text selected, so the key clears it by itself.
      const { kind, key } = columns[cell.col];
      if (kind === 'check') set(cell.row, key, false);
      else if (kind === 'select') set(cell.row, key, '');
    }
  }

  /** A select's choices, and the value it holds when that isn't one, such as an emptied cell. */
  function choicesOf(column: Column, row: Row): readonly string[] {
    const choices = typeof column.choices === 'function' ? column.choices(row) : column.choices!;
    return choices.includes(row[column.key]) ? choices : [...choices, row[column.key]];
  }

  function typed(index: number, column: Column, input: HTMLInputElement) {
    if (column.filter) {
      const kept = column.filter(input.value);
      if (kept !== input.value) input.value = kept;
    }
    set(index, column.key, input.value);
  }

  const labelOf = (column: Column, index: number) =>
    rowLabels ? `${rowLabels[index]} ${column.label}` : `${column.label} ${index + 1}`;
</script>

<div class="grid">
  <!-- The keys and the focus are the boxes' own, caught once for all of them. -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <table
    bind:this={table}
    aria-label={name}
    onfocusin={focusin}
    onkeydown={keys}
    onmousedown={(e) => (reaching = e.target !== document.activeElement)}
    onmouseup={(e) => {
      if (reaching && e.target instanceof HTMLInputElement && e.target.type === 'text')
        e.preventDefault();
    }}
  >
    <thead>
      <tr>
        {#if rowLabels}<th></th>{/if}
        {#each columns as column (column.key)}
          <th title={column.tip}>
            {#if onheader}
              <button type="button" class="quiet" onclick={() => onheader(column.key)}>
                {column.label}
              </button>
            {:else}
              {column.label}
            {/if}
          </th>
        {/each}
      </tr>
    </thead>
    <tbody>
      {#each items as { row, id }, i (id)}
        <tr aria-selected={at === i}>
          {#if rowLabels}<th scope="row">{rowLabels[i]}</th>{/if}
          {#each columns as column, col (column.key)}
            {@const label = labelOf(column, i)}
            {@const disabled = column.disabled?.(row, i) ?? false}
            <td data-row={i} data-col={col}>
              {#if column.kind === 'check'}
                <input
                  type="checkbox"
                  aria-label={label}
                  {disabled}
                  checked={row[column.key] ?? false}
                  onchange={(e) => set(i, column.key, e.currentTarget.checked)}
                />
              {:else if column.kind === 'select'}
                <select
                  aria-label={label}
                  {disabled}
                  value={row[column.key]}
                  onchange={(e) => set(i, column.key, e.currentTarget.value)}
                >
                  {#each choicesOf(column, row) as choice (choice)}
                    <option value={choice}>{column.text?.(choice) ?? choice}</option>
                  {/each}
                </select>
              {:else if column.kind === 'length'}
                {#if disabled && row[column.key] === undefined}
                  <input aria-label={label} size="8" disabled />
                {:else}
                  <Value
                    aria-label={label}
                    size={8}
                    {disabled}
                    nullable={column.nullable?.(row, i) ?? false}
                    value={row[column.key] ?? null}
                    onvalue={(v) => set(i, column.key, v)}
                    onproblem={(m) => onproblem(`${name} ${id} ${column.key}`, m)}
                  />
                {/if}
              {:else}
                {#if column.kind === 'colour'}
                  <span class="swatch" style:background={row[column.key]}></span>
                {/if}
                <input
                  aria-label={label}
                  {disabled}
                  value={row[column.key] ?? ''}
                  oninput={(e) => typed(i, column, e.currentTarget)}
                  onchange={(e) => {
                    if (e.currentTarget.value !== before) oncommit?.(id, i, column.key, before);
                    before = e.currentTarget.value;
                  }}
                />
              {/if}
            </td>
          {/each}
        </tr>
      {/each}
    </tbody>
  </table>
  {#if add || remove || move || sort}
    <div class="bar">
      {#if add}
        <button type="button" aria-label={add.label} title={add.label} onclick={() => void addRow()}>
          Add
        </button>
      {/if}
      {#if move}
        {#each [[-1, 'Move Up'], [1, 'Move Down']] as const as [delta, text] (delta)}
          <button
            type="button"
            disabled={at === null || !move.can(at, delta)}
            onclick={() => moveRow(delta)}>{text}</button
          >
        {/each}
      {/if}
      {#if sort}
        <button type="button" aria-label={sort.label} title={sort.label} onclick={sortRows}>
          Sort
        </button>
      {/if}
      {#if remove}
        <button
          type="button"
          aria-label={remove.label}
          title={remove.label}
          disabled={at === null}
          onclick={removeRow}>Delete</button
        >
      {/if}
    </div>
  {/if}
</div>

<style>
  .grid {
    margin-bottom: var(--sp-4);
  }
  .bar {
    margin: var(--sp-2) 0 0;
  }
  th[scope='row'] {
    font-weight: 400;
    padding-right: var(--sp-3);
  }
  .swatch {
    display: inline-block;
    width: 0.9em;
    height: 0.9em;
    margin-right: var(--sp-2);
    border: 1px solid var(--line-strong);
    vertical-align: middle;
  }
</style>
