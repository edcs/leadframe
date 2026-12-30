<!-- Ported from KiCad: pcbnew/dialogs/dialog_text_properties_base.cpp and dialog_textbox_properties_base.cpp (the font, size, thickness, style and justification controls) @ 97647cd -->
<!-- Deliberate differences: the icon buttons are labelled boxes and radio buttons, and a font is typed by its name. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  // The controls of a text's look, which the text, text box and dimension dialogs share.
  import { autoPen, KICAD_FONT, type TextStyle } from '../../lib/textdialogs';
  import Length from '../fields/Length.svelte';

  let {
    form,
    valigned = false,
    sizes = ['Width:', 'Height:'],
  }: {
    form: TextStyle & { vAlign?: string };
    /** The dialog has a vertical justification. */
    valigned?: boolean;
    /** The labels of the two sizes. */
    sizes?: [string, string];
  } = $props();

  function automatic(on: boolean) {
    // Turned off, the thickness stays what it was.
    if (!on) form.thickness = autoPen(form.width);
    form.autoThickness = on;
  }
</script>

<div class="style">
  <label for="text-font">Font:</label>
  <input id="text-font" bind:value={form.font} />
  <span></span>
  <div class="row">
    <label><input type="checkbox" bind:checked={form.bold} /> Bold</label>
    <label><input type="checkbox" bind:checked={form.italic} /> Italic</label>
    <label><input type="checkbox" bind:checked={form.mirrored} /> Mirrored</label>
  </div>
  <div class="row" role="radiogroup" aria-label="Horizontal justification">
    {#each ['Left', 'Center', 'Right'] as choice (choice)}
      <label><input type="radio" value={choice} bind:group={form.hAlign} /> {choice}</label>
    {/each}
  </div>
  {#if valigned}
    <div class="row" role="radiogroup" aria-label="Vertical justification">
      {#each ['Top', 'Center', 'Bottom'] as choice (choice)}
        <label><input type="radio" value={choice} bind:group={form.vAlign} /> {choice}</label>
      {/each}
    </div>
  {/if}
  <label for="text-width">{sizes[0]}</label>
  <Length id="text-width" bind:text={form.width} /><span>mm</span>
  <label for="text-height">{sizes[1]}</label>
  <Length id="text-height" bind:text={form.height} /><span>mm</span>
  {#if form.font === KICAD_FONT}
    <label for="text-thickness">Thickness:</label>
    {#if form.autoThickness}
      <input id="text-thickness" disabled value={autoPen(form.width)} />
    {:else}
      <Length id="text-thickness" bind:text={form.thickness} />
    {/if}
    <span>mm</span>
    <label class="row">
      <input
        type="checkbox"
        checked={form.autoThickness}
        onchange={(e) => automatic(e.currentTarget.checked)}
      /> Auto thickness
    </label>
  {/if}
</div>

<style>
  .style {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--sp-2) var(--sp-3);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-4);
    grid-column: 1 / -1;
  }
</style>
