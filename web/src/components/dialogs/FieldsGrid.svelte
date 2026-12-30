<!-- Ported from KiCad: pcbnew/dialogs/dialog_footprint_properties.cpp (DIALOG_FOOTPRINT_PROPERTIES: the fields grid, OnAddField, OnDeleteField) and pcbnew/pcb_fields_grid_table.cpp (PCB_FIELDS_GRID_TABLE: the columns shown by default and a mandatory field's name) @ 97647cd -->
<!-- Deliberate differences: those of lib/footprint.ts. The columns hidden by default can't be shown, and rows can't be reordered. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { tick } from 'svelte';

  import { addField, deleteField, type FootprintForm } from '../../lib/footprint';
  import type { BoardStore } from '../../lib/stores';
  import Length from '../fields/Length.svelte';

  let { store, form }: { store: BoardStore; form: FootprintForm } = $props();

  let table: HTMLTableElement;
  /** The grid's cursor row, which Delete takes. */
  let current = $state(0);

  async function add() {
    addField(form);
    current = form.fields.length - 1;
    await tick();
    const name = table.querySelector<HTMLInputElement>('tbody tr:last-child input');
    name?.focus();
    name?.select();
  }

  function remove() {
    store.dialogError(deleteField(form, current));
    current = Math.min(current, form.fields.length - 1);
  }
</script>

<div class="grid">
  <table bind:this={table} aria-label="Fields">
    <thead>
      <tr>
        <th>Name</th>
        <th>Value</th>
        <th>Show</th>
        <th>Width</th>
        <th>Height</th>
        <th>Thickness</th>
        <th>Layer</th>
      </tr>
    </thead>
    <tbody>
      {#each form.fields as field, row (field)}
        <tr class:current={row === current} onfocusin={() => (current = row)}>
          <td class="name">
            <input
              aria-label="{field.name} Name"
              readonly={field.id !== null}
              data-initial={row === 0 ? '' : undefined}
              bind:value={field.name}
            />
          </td>
          <td class="value"><input aria-label="{field.name} Value" bind:value={field.text} /></td>
          <td>
            <input type="checkbox" aria-label="{field.name} Show" bind:checked={field.visible} />
          </td>
          <td><Length aria-label="{field.name} Width" bind:text={field.width} /></td>
          <td><Length aria-label="{field.name} Height" bind:text={field.height} /></td>
          <td><Length aria-label="{field.name} Thickness" bind:text={field.thickness} /></td>
          <td>
            <select aria-label="{field.name} Layer" bind:value={field.layer}>
              {#if !form.layers.includes(field.layer)}
                <option value={field.layer} hidden>{field.layer}</option>
              {/if}
              {#each form.layers as layer (layer)}<option value={layer}>{layer}</option>{/each}
            </select>
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>
<div class="buttons">
  <button type="button" onclick={add}>Add Field</button>
  <button type="button" onclick={remove}>Delete Field</button>
</div>

<style>
  .grid {
    max-height: 220px;
    overflow: auto;
    border: 1px solid var(--line);
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th {
    position: sticky;
    top: 0;
    z-index: 1;
    text-align: left;
    font-weight: 600;
    background: var(--bg-panel);
  }
  th,
  td {
    padding: var(--sp-1);
  }
  td :global(input:not([type='checkbox'])) {
    width: 100%;
    min-width: 56px;
  }
  .name input {
    min-width: 96px;
  }
  .value {
    width: 40%;
  }
  .current {
    background: var(--bg-hover);
  }
  .buttons {
    display: flex;
    gap: var(--sp-3);
    margin-top: var(--sp-3);
  }
</style>
