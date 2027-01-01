<!-- Ported from KiCad: pcbnew/dialogs/panel_setup_via_stacks.cpp (PANEL_SETUP_VIA_STACKS), pcbnew/dialogs/dialog_microvia_stack.cpp (DIALOG_MICROVIA_STACK: TransferDataToWindow, updateEnableState) and its _base.cpp (the labels) @ 97647cd -->
<!-- Deliberate differences: a preset's values are cells of the grid, where KiCad edits them in a dialog. A new preset's name is typed in its cell, not asked for first, and it starts from F.Cu to the next copper layer. A duplicate or empty name is refused at OK, where KiCad puts the old name back at once. With "Use netclass values" the size boxes keep their values, greyed, where KiCad shows the net class's. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { Row } from './grid';
  import Grid, { type Column } from './Grid.svelte';
  import type { PageFields } from './setup';

  let {
    fields,
    onchange,
    onproblem,
    copper,
    layerName,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
    onproblem: (box: string, message: string | null) => void;
    /** The board's copper layers, front to back. */
    copper: string[];
    /** What a layer is called on this board. */
    layerName: (layer: string) => string;
  } = $props();

  const netclass = (row: Row) => row.use_netclass_values;
  const stacked = (row: Row) => row.type === 'Stacked';
  const COLUMNS: Column[] = [
    { key: 'name', label: 'Name', kind: 'text' },
    { key: 'type', label: 'Type', kind: 'select', choices: ['Stacked', 'Staggered'] },
    {
      key: 'start_layer',
      label: 'Start layer',
      kind: 'select',
      choices: () => copper,
      text: (layer) => layerName(layer),
    },
    {
      key: 'end_layer',
      label: 'End layer',
      kind: 'select',
      choices: () => copper,
      text: (layer) => layerName(layer),
    },
    { key: 'use_netclass_values', label: 'Use netclass values', kind: 'check' },
    { key: 'via_diameter', label: 'Via diameter', kind: 'length', disabled: netclass },
    { key: 'via_hole', label: 'Via hole', kind: 'length', disabled: netclass },
    { key: 'copper_filled', label: 'Copper-filled', kind: 'check', disabled: stacked },
    { key: 'capped', label: 'Capped', kind: 'check' },
    { key: 'pitch', label: 'Pitch', kind: 'length', disabled: stacked },
  ];

  const fresh = () => ({
    name: '',
    type: 'Stacked',
    start_layer: copper[0],
    end_layer: copper[1],
    via_diameter: 0,
    via_hole: 0,
    use_netclass_values: false,
    copper_filled: true,
    capped: false,
    pitch: 0,
  });
</script>

<div class="panel">
  <Grid
    name="Microvia stack presets"
    columns={COLUMNS}
    rows={fields.presets}
    onchange={(presets) =>
      // A stacked stack is always copper filled.
      onchange({
        ...fields,
        presets: presets.map((p) => (stacked(p) ? { ...p, copper_filled: true } : p)),
      })}
    {onproblem}
    add={{ label: 'Add a microvia stack preset', row: fresh }}
    remove={{ label: 'Delete the selected preset' }}
  />
</div>
