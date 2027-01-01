<!-- Ported from KiCad: pcbnew/dialogs/panel_fp_properties_3d_model.cpp and panel_fp_properties_3d_model_base.cpp (PANEL_FP_PROPERTIES_3D_MODEL: the model list, its rows added and removed) and 3d-viewer/dialogs/panel_preview_3d_model_base.cpp (PANEL_PREVIEW_3D_MODEL_BASE: the selected model's scale, rotation, offset and opacity) @ 97647cd -->
<!-- Deliberate differences: those of lib/footprint.ts. The list is edited as data: there is no preview, file picker, path configuration or extruded body, and opacity is typed rather than slid. A file name isn't checked for whether it can be found. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { addModel, removeModel, type FootprintForm } from '../../lib/footprint';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';
  import NumberField from '../fields/Number.svelte';

  let { form }: { form: FootprintForm } = $props();

  let current = $state(0);
  const model = $derived(form.models[current]);

  const AXES = ['X', 'Y', 'Z'];

  function add() {
    addModel(form);
    current = form.models.length - 1;
  }

  function remove() {
    removeModel(form, current);
    current = Math.max(0, Math.min(current, form.models.length - 1));
  }
</script>

<table aria-label="3D Model(s)">
  <thead>
    <tr>
      <th>3D Model(s)</th>
      <th>Show</th>
    </tr>
  </thead>
  <tbody>
    {#each form.models as row, i (row)}
      <tr class:current={i === current} onfocusin={() => (current = i)}>
        <td class="file">
          <input aria-label="Model {i + 1} file name" bind:value={row.filename} />
        </td>
        <td>
          <input type="checkbox" aria-label="Model {i + 1} Show" bind:checked={row.show} />
        </td>
      </tr>
    {/each}
  </tbody>
</table>
<div class="buttons">
  <button type="button" onclick={add}>Add 3D Model</button>
  <button type="button" onclick={remove} disabled={!model}>Remove 3D Model</button>
</div>

{#if model}
  {#key model}
    <div class="values">
      <fieldset>
        <legend>Scale</legend>
        {#each AXES as axis, i (axis)}
          <label>{axis}: <NumberField aria-label="Scale {axis}" zeroIfEmpty bind:text={model.scale[i]} /></label>
        {/each}
      </fieldset>
      <fieldset>
        <legend>Rotation</legend>
        {#each AXES as axis, i (axis)}
          <label>{axis}: <Angle aria-label="Rotation {axis}" zeroIfEmpty bind:text={model.rotation[i]} /> deg</label>
        {/each}
      </fieldset>
      <fieldset>
        <legend>Offset</legend>
        {#each AXES as axis, i (axis)}
          <label>{axis}: <Length aria-label="Offset {axis}" zeroIfEmpty bind:text={model.offset[i]} /> mm</label>
        {/each}
      </fieldset>
    </div>
    <label>
      Opacity: <NumberField aria-label="Opacity" zeroIfEmpty bind:text={model.opacity} /> %
    </label>
  {/key}
{/if}

<style>
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th {
    text-align: left;
    font-weight: 600;
  }
  th,
  td {
    padding: var(--sp-1);
  }
  .file {
    width: 100%;
  }
  .file input {
    width: 100%;
  }
  .current {
    background: var(--bg-hover);
  }
  .buttons {
    display: flex;
    gap: var(--sp-3);
    margin: var(--sp-3) 0;
  }
  .values {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: var(--sp-3);
    margin-bottom: var(--sp-3);
  }
  fieldset {
    display: grid;
    gap: var(--sp-2);
    min-width: 0;
    border: 1px solid var(--line);
  }
  .values :global(input) {
    width: 90px;
  }
</style>
