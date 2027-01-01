<!-- Ported from KiCad: pcbnew/dialogs/panel_setup_tracks_and_vias.cpp (PANEL_SETUP_TRACKS_AND_VIAS), pcbnew/dialogs/panel_setup_tracks_and_vias_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: a size KiCad's check refuses is named by its row and cell in the message, where KiCad also moves to the cell. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import Grid, { type Column } from './Grid.svelte';
  import type { PageFields } from './setup';
  import './setup.css';

  let {
    fields,
    onchange,
    onproblem,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
    onproblem: (box: string, message: string | null) => void;
  } = $props();

  const length = (key: string, label: string): Column => ({
    key,
    label,
    kind: 'length',
    nullable: () => true,
  });
  const GRIDS = [
    {
      key: 'tracks',
      title: 'Tracks',
      columns: [length('width', 'Width')],
      add: 'Add a track width',
      sort: 'Sort track widths by increasing width',
      remove: 'Delete the selected track widths',
    },
    {
      key: 'vias',
      title: 'Vias',
      columns: [length('diameter', 'Diameter'), length('hole', 'Hole')],
      add: 'Add a via size',
      sort: 'Sort via sizes by increasing diameter, then hole',
      remove: 'Delete the selected via sizes',
    },
    {
      key: 'differential_pairs',
      title: 'Differential Pairs',
      columns: [length('width', 'Width'), length('gap', 'Gap'), length('via_gap', 'Via Gap')],
      add: 'Add a differential pair dimension',
      sort: 'Sort differential pairs by increasing width, then gap',
      remove: 'Delete the selected differential pair dimensions',
    },
  ];
</script>

<div class="panel sizes">
  {#each GRIDS as grid (grid.key)}
    {@const keys = grid.columns.map((c) => c.key)}
    <div>
      <h3>{grid.title}</h3>
      <Grid
        name={grid.title}
        columns={grid.columns}
        rows={fields[grid.key]}
        onchange={(rows) => onchange({ ...fields, [grid.key]: rows })}
        {onproblem}
        add={{ label: grid.add, row: () => Object.fromEntries(keys.map((k) => [k, null])) }}
        sort={{ label: grid.sort, keys }}
        remove={{ label: grid.remove }}
        enterAdds
      />
    </div>
  {/each}
</div>

<style>
  .sizes {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: var(--sp-5);
  }
  .sizes h3 {
    margin-top: 0;
  }
</style>
