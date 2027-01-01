<!-- Ported from KiCad: pcbnew/dialogs/dialog_textbox_properties.cpp and dialog_textbox_properties_base.cpp (DIALOG_TEXTBOX_PROPERTIES: the controls and labels, the border's controls off while it has none) @ 97647cd -->
<!-- Deliberate differences: those of lib/textdialogs.ts and TextFields.svelte. There is no syntax help or text variable completion. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import type { BoardStore } from '../../lib/stores';
  import { ItemEdit, readTextBox, textBoxProperties } from '../../lib/textdialogs';
  import Dialog from '../Dialog.svelte';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';
  import TextFields from './TextFields.svelte';

  let { store, id }: { store: BoardStore; id: string } = $props();

  // A dialog is made for one opening: it holds what the board had then.
  const edit = untrack(
    () => new ItemEdit(store, id, 'text box', (frame) => readTextBox(store.viewer, id, frame)),
  );
  onDestroy(() => edit.end());
  let form = $state(edit.form());

  const dialog = $derived(store.dialog);
  const ok = () => void edit.submit(textBoxProperties(edit.was, form));
</script>

<Dialog
  title="Text Box Properties"
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <div class="page">
    <div class="text">
      <label for="box-text">Text:</label>
      <textarea id="box-text" data-initial rows="4" bind:value={form.text}></textarea>
    </div>
    <div class="columns">
      <div class="grid">
        {#if !form.inFootprint}
          <label class="box"><input type="checkbox" bind:checked={form.locked} /> Locked</label>
        {/if}
        <label for="box-layer">Layer:</label>
        <select id="box-layer" bind:value={form.layer}>
          {#each form.layers as layer (layer)}<option value={layer}>{layer}</option>{/each}
        </select>
        <span></span>
        <label class="box"><input type="checkbox" bind:checked={form.knockout} /> Knockout</label>
        <label for="box-orientation">Orientation:</label>
        <Angle id="box-orientation" list="box-orientations" zeroIfEmpty bind:text={form.orientation} />
        <span>deg</span>
        <datalist id="box-orientations">
          {#each ['0', '90', '-90', '180'] as angle (angle)}<option value={angle}></option>{/each}
        </datalist>
        <label class="box"><input type="checkbox" bind:checked={form.border} /> Border</label>
        <label for="box-border-width">Border width:</label>
        <Length id="box-border-width" disabled={!form.border} bind:text={form.borderWidth} />
        <span>mm</span>
        <label for="box-border-style">Border style:</label>
        <select id="box-border-style" disabled={!form.border} bind:value={form.borderStyle}>
          {#each form.borderStyles as style (style)}<option value={style}>{style}</option>{/each}
        </select>
      </div>
      <TextFields {form} valigned sizes={['Text width:', 'Text height:']} />
    </div>
  </div>
</Dialog>

<style>
  .page {
    width: min(640px, 85vw);
    max-height: 70vh;
    overflow: auto;
  }
  .text {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: var(--sp-3);
    margin-bottom: var(--sp-4);
  }
  textarea {
    font: inherit;
    resize: vertical;
  }
  .columns {
    display: grid;
    grid-template-columns: 1fr 1fr;
    align-items: start;
    gap: var(--sp-5);
  }
  .grid {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--sp-2) var(--sp-3);
  }
  .box {
    grid-column: 1 / -1;
  }
</style>
