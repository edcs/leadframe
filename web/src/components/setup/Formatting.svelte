<!-- Ported from KiCad: pcbnew/dialogs/panel_setup_formatting.cpp (PANEL_SETUP_FORMATTING), pcbnew/dialogs/panel_setup_formatting_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: a ratio that isn't a number stops OK, where KiCad reads what it can of it. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { PageFields } from './setup';
  import Value from './Value.svelte';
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

  const APPLY = [
    ['apply_board_defaults_to_footprint_fields', 'footprint fields'],
    ['apply_board_defaults_to_footprint_text', 'footprint text'],
    ['apply_board_defaults_to_non_copper_footprint_shapes', 'non-copper footprint shapes'],
    ['apply_board_defaults_to_footprint_dimensions', 'footprint dimensions'],
    ['apply_board_defaults_to_footprint_barcodes', 'footprint barcodes'],
  ];
</script>

<div class="panel">
  <h3>Dashed Lines</h3>
  <div class="form">
    {#each [['dash_length', 'Dash length:'], ['gap_length', 'Gap length:']] as [name, label] (name)}
      <label for="setup-{name}">{label}</label>
      <Value
        id="setup-{name}"
        kind="number"
        value={fields[name]}
        onvalue={(v) => onchange({ ...fields, [name]: v })}
        onproblem={(m) => onproblem(name, m)}
      />
      <span></span>
    {/each}
  </div>
  <p class="note">Dash and dot lengths are ratios of the line width.</p>
  <h3>When Adding Footprints to Board</h3>
  <div class="form">
    {#each APPLY as [name, what] (name)}
      <label class="wide">
        <input
          type="checkbox"
          checked={fields[name]}
          onchange={(e) => onchange({ ...fields, [name]: e.currentTarget.checked })}
        />
        Apply board defaults to {what}
      </label>
    {/each}
  </div>
</div>
