<!-- Ported from KiCad: common/dialogs/dialog_paste_special.cpp and dialog_paste_special_base.cpp (DIALOG_PASTE_SPECIAL: the choices, their order, the tooltips and the one it opens on), pcbnew/tools/pcb_control.cpp (PCB_CONTROL::Paste: no "Clear net assignments" for a lone footprint) @ 97647cd -->
<!-- Deliberate differences: "Clear net assignments" is kept until the page reloads, as the other dialogs' values are, where KiCad's DIALOG_SHIM keeps it in its settings across runs. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { untrack } from 'svelte';

  import type { BoardStore, PasteOptions } from '../../lib/stores';
  import Dialog from '../Dialog.svelte';

  let { store, text }: { store: BoardStore; text: string } = $props();

  const CHOICES: { value: PasteOptions['references']; label: string; title?: string }[] = [
    {
      value: 'unique',
      label: 'Assign unique reference designators to pasted symbols',
      title:
        'Finds the next available reference designator for any designators that already exist in the design.',
    },
    { value: 'keep', label: 'Keep existing reference designators, even if they are duplicated' },
    {
      value: 'remove',
      label: 'Clear reference designators on all pasted symbols',
      title: "Replaces reference designators with 'REF**'.",
    },
  ];

  // Read once: the prop goes with the dialog, which OK closes before it pastes.
  const pasted = untrack(() => text);
  const footprint = pasted.trimStart().startsWith('(footprint');
  let references = $state<PasteOptions['references']>('keep');
  let clearNets = $state(untrack(() => store.dialogMemory.pasteClearNets));

  function ok() {
    store.dialogMemory.pasteClearNets = clearNets;
    store.closeDialog();
    store.mover?.startPaste(pasted, { references, clearNets: !footprint && clearNets });
  }
</script>

<Dialog title="Paste Special" open error="" onok={ok} oncancel={() => store.closeDialog()}>
  <fieldset>
    <legend>Reference Designators</legend>
    {#each CHOICES as choice (choice.value)}
      <label title={choice.title}>
        <input
          type="radio"
          name="paste-references"
          value={choice.value}
          bind:group={references}
          data-initial={choice.value === 'keep' ? true : undefined}
        />
        {choice.label}
      </label>
    {/each}
  </fieldset>
  {#if !footprint}
    <label title="Remove the net information from all connected items before pasting">
      <input type="checkbox" bind:checked={clearNets} />
      Clear net assignments
    </label>
  {/if}
</Dialog>

<style>
  fieldset {
    margin: 0 0 var(--sp-4);
    padding: var(--sp-3) var(--sp-4);
    border: 1px solid var(--line);
    border-radius: var(--radius-md);
  }
  label {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    min-height: var(--row-h);
  }
</style>
