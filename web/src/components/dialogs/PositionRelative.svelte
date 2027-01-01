<!-- Ported from KiCad: pcbnew/dialogs/dialog_position_relative.cpp and dialog_position_relative_base.cpp (DIALOG_POSITION_RELATIVE: the layout, OnClear, OnSelectItemClick, OnSelectPointClick, updateAnchorInfo) @ 97647cd -->
<!-- Deliberate differences: the dialog is modal, and hidden while it picks, where KiCad's stays open beside the board. A picked item is named as the Properties panel names it. Those of lib/dialogs.ts too. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { get } from 'svelte/store';

  import {
    positionFields,
    positionForm,
    rememberPosition,
    resetOffset,
    togglePolar,
    type Reference,
  } from '../../lib/dialogs';
  import { toNm } from '../../lib/frame';
  import { itemTitle } from '../../lib/selection';
  import type { BoardStore } from '../../lib/stores';
  import Dialog from '../Dialog.svelte';
  import PolarFields from './PolarFields.svelte';

  let { store, ids }: { store: BoardStore; ids: string[] } = $props();

  let form = $state(untrack(() => positionForm(store)));
  onDestroy(() => rememberPosition(store, $state.snapshot(form)));

  const dialog = $derived(store.dialog);
  const picking = $derived(store.picking);
  const yUp = () => get(store.frame).y_up ?? false;

  function describeReference(at: Reference): string {
    switch (at.type) {
      case 'grid':
        return 'Reference location: grid origin';
      case 'local':
        return 'Reference location: local coordinates origin';
      case 'item':
        return `Reference item: ${at.title}`;
      case 'point':
        return `Reference location: selected point (${toNm(at.x)} mm, ${toNm(at.y)} mm)`;
    }
  }

  function selectItem() {
    store.startPick({
      kind: 'item',
      message: 'Select reference item...',
      done: (id) => {
        const title = itemTitle(store.viewer.describe(id, ''), get(store.footprints));
        form.reference = { type: 'item', id, title };
      },
    });
  }

  function selectPoint() {
    store.startPick({
      kind: 'point',
      message: 'Select reference point...',
      done: (at) => (form.reference = { type: 'point', ...at }),
    });
  }

  function reset(field: 'x' | 'y') {
    const next = resetOffset(store, ids, $state.snapshot(form), field, yUp());
    if (next) form = next;
  }

  function switchPolar(box: HTMLInputElement) {
    const next = togglePolar(form, yUp());
    if ('error' in next) {
      box.checked = form.polar;
      store.dialogError(next.error);
    } else {
      form = next;
      store.dialogError('');
    }
  }

  function ok() {
    const fields = positionFields(form, ids, get(store.localOrigin), yUp());
    if (!('command' in fields)) {
      store.dialogError(fields.error);
      return;
    }
    const named = form.reference.type === 'item' ? [...ids, form.reference.id] : ids;
    void store.submitDialog(fields, named);
  }

  const axis = $derived(form.polar ? ['distance', 'angle'] : ['X offset', 'Y offset']);
</script>

<Dialog
  title="Position Relative To Reference Item"
  open={$picking === null}
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <p>{describeReference(form.reference)}</p>
  <div class="references">
    <button type="button" onclick={() => (form.reference = { type: 'local' })}>Use Local Origin</button>
    <button type="button" onclick={() => (form.reference = { type: 'grid' })}>Use Grid Origin</button>
    <button
      type="button"
      title={'Click and select a board item.\nThe anchor position will be the position of the selected item.'}
      onclick={selectItem}>Select Item...</button
    >
    <button type="button" onclick={selectPoint}>Select Point...</button>
  </div>
  <PolarFields
    bind:form
    names={['Offset X:', 'Offset Y:']}
    onreset={reset}
    resetTitles={[
      `Reset to the current ${axis[0]} from the reference position.`,
      `Reset to the current ${axis[1]} from the reference position.`,
    ]}
  />
  {#snippet options()}
    <label>
      <input type="checkbox" checked={form.polar} onchange={(e) => switchPolar(e.currentTarget)} />
      Use polar coordinates
    </label>
  {/snippet}
</Dialog>

<style>
  p {
    margin: 0 0 var(--sp-4);
  }
  .references {
    display: flex;
    gap: var(--sp-3);
    padding-bottom: var(--sp-4);
    margin-bottom: var(--sp-4);
    border-bottom: 1px solid var(--line);
  }
</style>
