<!-- Ported from KiCad: pcbnew/dialogs/dialog_text_properties.cpp and dialog_text_properties_base.cpp (DIALOG_TEXT_PROPERTIES: the titles, the controls and labels of board and footprint text, the reference's number selected) @ 97647cd -->
<!-- Deliberate differences: those of lib/textdialogs.ts and TextFields.svelte. There is no syntax help or text variable completion. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import type { BoardStore } from '../../lib/stores';
  import { ItemEdit, readText, textProperties } from '../../lib/textdialogs';
  import Dialog from '../Dialog.svelte';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';
  import TextFields from './TextFields.svelte';

  let { store, id }: { store: BoardStore; id: string } = $props();

  // A dialog is made for one opening: it holds what the board had then.
  const edit = untrack(
    () => new ItemEdit(store, id, 'text', (frame) => readText(store.viewer, id, frame)),
  );
  onDestroy(() => edit.end());
  let form = $state(edit.form());

  const dialog = $derived(store.dialog);
  const ok = () => void edit.submit(textProperties(store.viewer, edit.was, form, edit.frame));

  /** KiCad's `SelectReferenceNumber`: the number of a reference is what gets typed over. */
  function selectNumber(e: FocusEvent & { currentTarget: HTMLInputElement }) {
    if (!form.reference) return;
    const input = e.currentTarget;
    const number = /\d+/.exec(input.value);
    if (number) {
      queueMicrotask(() =>
        input.setSelectionRange(number.index, number.index + number[0].length),
      );
    }
  }
  const x = $derived(form.footprint ? 'Offset X:' : 'Position X:');
  const y = $derived(form.footprint ? 'Offset Y:' : 'Position Y:');
</script>

<Dialog
  title={form.title}
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <div class="page">
    <div class="text">
      <label for="text-text">{form.label}</label>
      {#if form.footprint}
        <input id="text-text" data-initial bind:value={form.text} onfocus={selectNumber} />
      {:else}
        <textarea id="text-text" data-initial rows="4" bind:value={form.text}></textarea>
      {/if}
    </div>
    {#if form.status}<p class="status">{form.status}</p>{/if}
    <div class="columns">
      <div class="grid">
        <label class="box"><input type="checkbox" bind:checked={form.locked} /> Locked</label>
        <label for="text-layer">Layer:</label>
        <select id="text-layer" bind:value={form.layer}>
          {#each form.layers as layer (layer)}<option value={layer}>{layer}</option>{/each}
        </select>
        <span></span>
        {#if form.visible !== null}
          <label class="box">
            <input
              type="checkbox"
              checked={form.visible}
              onchange={(e) => (form.visible = e.currentTarget.checked)}
            /> Show
          </label>
        {/if}
        <label class="box"><input type="checkbox" bind:checked={form.knockout} /> Knockout</label>
        {#if form.keepUpright !== null}
          <label class="box">
            <input
              type="checkbox"
              checked={form.keepUpright}
              onchange={(e) => (form.keepUpright = e.currentTarget.checked)}
            /> Keep upright
          </label>
        {/if}
        <label for="text-x">{x}</label>
        <Length id="text-x" zeroIfEmpty bind:text={form.x} /><span>mm</span>
        <label for="text-y">{y}</label>
        <Length id="text-y" zeroIfEmpty bind:text={form.y} /><span>mm</span>
        <label for="text-orientation">Orientation:</label>
        <Angle id="text-orientation" list="text-orientations" zeroIfEmpty bind:text={form.orientation} />
        <span>deg</span>
        <datalist id="text-orientations">
          {#each ['0', '90', '-90', '180'] as angle (angle)}<option value={angle}></option>{/each}
        </datalist>
      </div>
      <TextFields {form} valigned />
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
  .status {
    margin: 0 0 var(--sp-4);
    font-size: var(--text-sm);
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
