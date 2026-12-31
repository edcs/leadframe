<!-- Ported from KiCad: pcbnew/dialogs/dialog_global_edit_tracks_and_vias_base.cpp and dialog_global_edit_text_and_graphics_base.cpp (the "Filter Items" box: a tick beside each filter), dialog_global_edit_tracks_and_vias.cpp (OnNetFilterSelect: choosing a value ticks its filter) @ 97647cd -->
<!-- Deliberate differences: none. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  // The filter block the global edits share: their own rows go before and after the layer's.
  import type { Snippet } from 'svelte';

  import type { SharedFilter } from '../../lib/tools';
  import Select from './Select.svelte';

  let {
    form,
    layers,
    before,
    after,
  }: {
    form: SharedFilter;
    layers: { value: string; label: string }[];
    before?: Snippet;
    after?: Snippet;
  } = $props();
</script>

<fieldset aria-label="Filter Items">
  <legend>Filter Items</legend>
  {@render before?.()}
  <label><input type="checkbox" bind:checked={form.layerOn} /> Filter items by layer:</label>
  <Select
    aria-label="Layer filter"
    choices={layers}
    bind:value={() => form.layer, (v) => ((form.layer = v), (form.layerOn = true))}
  />
  <span></span>
  {@render after?.()}
  <label class="box">
    <input type="checkbox" bind:checked={form.selectedOnly} /> Selected items only
  </label>
</fieldset>
