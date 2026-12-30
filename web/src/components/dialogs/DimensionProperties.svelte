<!-- Ported from KiCad: pcbnew/dialogs/dialog_dimension_properties.cpp, dialog_dimension_properties_base.cpp (DIALOG_DIMENSION_PROPERTIES: the boxes each kind shows, their controls, labels and choices, the value off in the driven mode, the orientation off while the text is kept aligned) @ 97647cd -->
<!-- Deliberate differences: those of lib/textdialogs.ts and TextFields.svelte. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import type { BoardStore } from '../../lib/stores';
  import {
    dimensionProperties,
    dimensionShows,
    ItemEdit,
    readDimension,
    type DimensionForm,
  } from '../../lib/textdialogs';
  import Dialog from '../Dialog.svelte';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';
  import TextFields from './TextFields.svelte';

  let { store, id }: { store: BoardStore; id: string } = $props();

  // A dialog is made for one opening: it holds what the board had then.
  const edit = untrack(
    () => new ItemEdit(store, id, 'dimension', (frame) => readDimension(store.viewer, id, frame)),
  );
  onDestroy(() => edit.end());
  let form = $state(edit.form());
  const shows = dimensionShows(edit.was.subtype);

  const dialog = $derived(store.dialog);
  const ok = () => void edit.submit(dimensionProperties(edit.was, form));

  /** The board's names for the unit formats, as KiCad's dialog words them. */
  const FORMATS: Record<string, string> = {
    '1234.0': '1234',
    '1234.0 mm': '1234 mm',
    '1234.0 (mm)': '1234 (mm)',
  };

  type ChoiceKey = {
    [K in keyof DimensionForm]: DimensionForm[K] extends string ? K : never;
  }[keyof DimensionForm];
</script>

{#snippet choice(key: ChoiceKey, name: string, label: string)}
  <label for="dim-{key}">{label}</label>
  <select id="dim-{key}" bind:value={form[key]}>
    {#each form.choices[name] as value (value)}
      <option {value}>{FORMATS[value] ?? value}</option>
    {/each}
  </select>
  <span></span>
{/snippet}

{#snippet length(key: ChoiceKey, label: string)}
  <label for="dim-{key}">{label}</label>
  <Length id="dim-{key}" bind:text={form[key]} /><span>mm</span>
{/snippet}

<Dialog
  title="Dimension Properties"
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <div class="page">
    <div class="column">
      {#if shows.leader}
        <fieldset>
          <legend>Leader Format</legend>
          <label for="dim-leaderText">Text:</label>
          <input id="dim-leaderText" data-initial bind:value={form.leaderText} />
          <span></span>
          {@render choice('textFrame', 'Text Frame', 'Text frame:')}
          {@render choice('layer', 'Layer', 'Layer:')}
        </fieldset>
      {/if}
      {#if shows.format}
        <fieldset>
          <legend>Dimension Format</legend>
          <label for="dim-value">Value:</label>
          <input id="dim-value" disabled={form.valueMode === 'Driven'} bind:value={form.value} />
          <span></span>
          {@render choice('valueMode', 'Value Mode', 'Value mode:')}
          {@render choice('units', 'Units', 'Units:')}
          {@render choice('unitsFormat', 'Units Format', 'Units format:')}
          <label for="dim-prefix">Prefix:</label>
          <input id="dim-prefix" bind:value={form.prefix} />
          <span></span>
          <label for="dim-suffix">Suffix:</label>
          <input id="dim-suffix" bind:value={form.suffix} />
          <span></span>
          {@render choice('precision', 'Precision', 'Precision:')}
          {@render choice('layer', 'Layer', 'Layer:')}
          <label class="box">
            <input type="checkbox" bind:checked={form.suppressZeroes} /> Suppress trailing zeroes
          </label>
        </fieldset>
      {/if}
      {#if shows.center}
        <fieldset>
          <legend>Dimension Format</legend>
          {@render choice('layer', 'Layer', 'Layer:')}
        </fieldset>
      {/if}
      <fieldset>
        <legend>Dimension Line</legend>
        {@render length('lineThickness', 'Line thickness:')}
        {#if shows.arrowLength}{@render length('arrowLength', 'Arrow length:')}{/if}
        {#if shows.extensionOffset}
          {@render length('extensionOffset', 'Extension line offset:')}
        {/if}
        {#if shows.overshoot}{@render length('overshoot', 'Extension line overshoot:')}{/if}
        {#if shows.arrowDirection}
          {@render choice('arrowDirection', 'Arrow Direction', 'Arrow direction:')}
        {/if}
      </fieldset>
    </div>
    {#if shows.text}
      <div class="column">
        <fieldset class="text">
          <legend>Dimension Text</legend>
          <TextFields {form} />
          <div class="grid">
            {#if !shows.leader}
              {@render choice('textPosition', 'Text Position', 'Position mode:')}
            {/if}
            <label class="box">
              <input type="checkbox" bind:checked={form.keepAligned} /> Keep aligned with dimension
            </label>
            <label for="dim-orientation">Orientation:</label>
            <Angle
              id="dim-orientation"
              list="dim-orientations"
              zeroIfEmpty
              disabled={form.keepAligned}
              bind:text={form.orientation}
            />
            <span>deg</span>
            <datalist id="dim-orientations">
              {#each ['0', '90', '-90', '180'] as angle (angle)}<option value={angle}></option>{/each}
            </datalist>
          </div>
        </fieldset>
      </div>
    {/if}
  </div>
</Dialog>

<style>
  .page {
    display: flex;
    align-items: start;
    gap: var(--sp-4);
    max-width: 85vw;
    max-height: 70vh;
    overflow: auto;
  }
  .column {
    width: 340px;
  }
  fieldset {
    margin: 0 0 var(--sp-4);
    border: 1px solid var(--line);
  }
  fieldset:not(.text),
  .grid {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--sp-2) var(--sp-3);
  }
  .grid {
    margin-top: var(--sp-2);
  }
  .box {
    grid-column: 1 / -1;
  }
</style>
