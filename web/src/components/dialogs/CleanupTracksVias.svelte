<!-- Ported from KiCad: pcbnew/dialogs/dialog_cleanup_tracks_and_vias.cpp and dialog_cleanup_tracks_and_vias_base.cpp (DIALOG_CLEANUP_TRACKS_AND_VIAS: the actions, their labels and tooltips, the list of changes, OnCheckBox, TransferDataFromWindow, "Build Changes" then "Update PCB", OnSelectItem) @ 97647cd -->
<!-- Deliberate differences: those of lib/tools.ts. Choosing a change selects its item without moving the view, and no progress page is shown. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import { rebaseDialog } from '../../lib/dialogs';
  import { itemTitle } from '../../lib/selection';
  import type { BoardStore } from '../../lib/stores';
  import {
    CLEANUP_OPTIONS,
    cleanupFields,
    CleanupPreview,
    cleanupOptions,
    rememberCleanup,
  } from '../../lib/tools';
  import Dialog from '../Dialog.svelte';

  let { store }: { store: BoardStore } = $props();

  // A dialog is made for one opening.
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  let options = $state(untrack(() => cleanupOptions(store)));
  onDestroy(() => rememberCleanup(store, $state.snapshot(options)));
  const preview = untrack(() => new CleanupPreview(store));
  const list = preview.list;

  const dialog = $derived(store.dialog);

  function title(id: string): string {
    try {
      return itemTitle(store.viewer.describe(id, ''), store.viewer.footprints());
    } catch {
      return id;
    }
  }

  function changed() {
    store.dialogError('');
    preview.clear();
  }

  /** The first OK builds the list, the next applies it. */
  function ok() {
    if ($list.built) {
      void store.submitDialog(cleanupFields($state.snapshot(options)), [], edit, rebase);
      return;
    }
    store.dialogError('');
    // What is applied goes on the board the list was built from.
    store.endEdit(edit);
    edit = store.startEdit();
    void preview.run($state.snapshot(options));
  }

  function rebase(): string {
    const next = rebaseDialog(store, edit, true, 'board');
    edit = next.edit;
    preview.clear();
    return 'The board changed elsewhere. Press Build Changes again.';
  }
</script>

<Dialog
  title="Cleanup Tracks and Vias"
  open
  error={$dialog?.error || $list.error}
  onok={ok}
  oncancel={() => store.closeDialog()}
  okDisabled={$list.busy || $dialog?.busy}
  okLabel={$list.built ? 'Update PCB' : 'Build Changes'}
>
  <div class="page">
    <fieldset>
      <legend>Actions</legend>
      {#each CLEANUP_OPTIONS as [key, label, hint], i (key)}
        <label title={hint}>
          <input
            type="checkbox"
            bind:checked={options[key]}
            onchange={changed}
            data-initial={i === 0 ? true : undefined}
          />
          {label}
        </label>
      {/each}
    </fieldset>
    <p id="cleanup-changes">Changes to be applied:</p>
    <ul aria-labelledby="cleanup-changes" aria-busy={$list.busy}>
      {#each $list.items as item, i (i)}
        <li>
          <button type="button" class="quiet" onclick={() => store.select([item.id])}>
            {item.reason}: {title(item.id)}
          </button>
        </li>
      {/each}
    </ul>
  </div>
</Dialog>

<style>
  .page {
    width: min(560px, 85vw);
  }
  fieldset {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    border: 1px solid var(--line);
  }
  p {
    margin: var(--sp-4) 0 var(--sp-2);
  }
  ul {
    height: min(200px, 30vh);
    margin: 0;
    padding: 0;
    overflow: auto;
    list-style: none;
    border: 1px solid var(--line);
  }
  li button {
    width: 100%;
    text-align: left;
  }
</style>
