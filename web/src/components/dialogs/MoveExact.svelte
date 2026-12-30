<!-- Ported from KiCad: pcbnew/dialogs/dialog_move_exact.cpp and dialog_move_exact_base.cpp (DIALOG_MOVE_EXACT: the layout, OnClear, OnTextChanged, buildRotationAnchorMenu) @ 97647cd -->
<!-- Deliberate differences: those of lib/dialogs.ts. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { get } from 'svelte/store';

  import {
    isOffBoard,
    moveExactFields,
    moveExactForm,
    rememberMoveExact,
    togglePolar,
  } from '../../lib/dialogs';
  import type { BoardStore } from '../../lib/stores';
  import Dialog from '../Dialog.svelte';
  import PolarFields from './PolarFields.svelte';

  let { store, ids }: { store: BoardStore; ids: string[] } = $props();

  // A dialog is made for one opening, on the items selected then.
  const several = untrack(() => ids.length > 1);
  let form = $state(untrack(() => moveExactForm(store, several)));
  onDestroy(() => rememberMoveExact(store, several, $state.snapshot(form)));

  const dialog = $derived(store.dialog);
  const yUp = () => get(store.frame).y_up ?? false;
  const offBoard = $derived(isOffBoard(store.viewer, ids, form, yUp()));

  function ok() {
    const fields = moveExactFields(form, ids, get(store.localOrigin), yUp());
    if (!('command' in fields)) store.dialogError(fields.error);
    else void store.submitDialog(fields, ids);
  }
</script>

<Dialog
  title="Move Item"
  open
  error={offBoard
    ? 'Invalid movement values.  Movement would place selection outside of the maximum board area.'
    : ($dialog?.error ?? '')}
  okDisabled={offBoard}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <PolarFields bind:form names={['Move X:', 'Move Y:']} onreset={(field) => (form[field] = '0')}>
    <label for="dialog-rotate">Rotate:</label>
    <input
      id="dialog-rotate"
      bind:value={form.rotate}
      onblur={() => form.rotate.trim() === '' && (form.rotate = '0')}
    />
    <span>deg</span>
    <button type="button" onclick={() => (form.rotate = '0')}>Reset</button>
  </PolarFields>
  <select aria-label="Rotate around" bind:value={form.anchor}>
    <option value="own">
      {several ? 'Rotate around selection center' : 'Rotate around item anchor'}
    </option>
    <option value="user">Rotate around local coordinates origin</option>
    <option value="aux">Rotate around drill/place origin</option>
  </select>
  {#snippet options()}
    <label>
      <input type="checkbox" checked={form.polar} onchange={() => (form = togglePolar(form, yUp()))} />
      Use polar coordinates
    </label>
  {/snippet}
</Dialog>

<style>
  select {
    width: 100%;
    margin-top: var(--sp-5);
  }
</style>
