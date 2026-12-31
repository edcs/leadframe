<!-- Ported from KiCad: pcbnew/dialogs/dialog_unused_pad_layers.cpp and dialog_unused_pad_layers_base.cpp (DIALOG_UNUSED_PAD_LAYERS: the boxes and the three buttons) @ 97647cd -->
<!-- Deliberate differences: those of lib/tools.ts. The pictures of the two settings are left out. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { get } from 'svelte/store';

  import { rebaseDialog } from '../../lib/dialogs';
  import type { BoardStore } from '../../lib/stores';
  import { skippedNotice, unusedPadsFields, unusedPadsForm } from '../../lib/tools';
  import Dialog from '../Dialog.svelte';

  let { store }: { store: BoardStore } = $props();

  // A dialog is made for one opening, on what was selected then.
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  const selection = untrack(() => get(store.selection));
  let form = $state(untrack(() => unusedPadsForm(store)));
  onDestroy(() => (store.dialogMemory.unusedPads = $state.snapshot(form)));

  const dialog = $derived(store.dialog);

  const send = (restore: boolean) =>
    void store.submitDialog(
      unusedPadsFields($state.snapshot(form), selection, restore),
      selection,
      edit,
      rebase,
      undefined,
      (result) => {
        store.closeDialog();
        const notice = skippedNotice(result);
        if (notice) store.say(notice);
      },
    );

  function rebase(): string {
    const next = rebaseDialog(store, edit, true, 'board');
    edit = next.edit;
    return next.message;
  }
</script>

<Dialog
  title="Remove Unused Pads"
  open
  error={$dialog?.error ?? ''}
  onok={() => send(false)}
  oncancel={() => store.closeDialog()}
  okDisabled={$dialog?.busy}
  okLabel="Remove Unused Layers"
>
  <label><input type="checkbox" bind:checked={form.vias} data-initial /> Vias</label>
  <label><input type="checkbox" bind:checked={form.pads} /> Pads</label>
  <label><input type="checkbox" bind:checked={form.selectedOnly} /> Selected only</label>
  <label><input type="checkbox" bind:checked={form.keepOutside} /> Keep outside layers</label>
  {#snippet options()}
    <button type="button" disabled={$dialog?.busy} onclick={() => send(true)}>
      Restore All Layers
    </button>
  {/snippet}
</Dialog>

<style>
  label {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    min-height: var(--row-h);
  }
</style>
