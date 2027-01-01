<!-- Ported from KiCad: pcbnew/dialogs/dialog_footprint_properties.cpp, dialog_footprint_properties_base.cpp and dialog_footprint_properties_base.fbp (DIALOG_FOOTPRINT_PROPERTIES: the pages, their boxes and labels, the page kept for the next opening) @ 97647cd -->
<!-- Deliberate differences: those of lib/footprint.ts. The Embedded Files page and the buttons that edit the footprint are left out. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { get } from 'svelte/store';

  import {
    FOOTPRINT_TYPES,
    formatPaste,
    parsePaste,
    readFootprint,
    rebaseFootprint,
    submitFootprint,
    ZONE_CHOICES,
  } from '../../lib/footprint';
  import type { BoardStore } from '../../lib/stores';
  import Dialog from '../Dialog.svelte';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';
  import FieldsGrid from './FieldsGrid.svelte';
  import Models3d from './Models3d.svelte';

  let { store, id }: { store: BoardStore; id: string } = $props();

  // A dialog is made for one opening: it holds what the board had then.
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  const read = () => untrack(() => readFootprint(store.viewer, id, edit.frame));
  const was = read();
  let form = $state(read());

  const PAGES = ['General', 'Clearance Overrides & Pad Connections', '3D Models'];
  let page = $state(untrack(() => store.dialogMemory.footprintPage));
  onDestroy(() => (store.dialogMemory.footprintPage = page));

  const dialog = $derived(store.dialog);
  const ok = () => void submitFootprint(store, was, form, edit, rebase);

  /** KiCad's buttons apply the dialog's values, then open the exchange on this footprint. */
  async function exchange(mode: 'update' | 'change') {
    // The prop goes with the dialog, which the OK closes.
    const footprint = id;
    if (!(await submitFootprint(store, was, form, edit, rebase))) return;
    await store.settled();
    // Not over a dialog opened while the answer was on its way.
    if (get(store.dialog) !== null) return;
    store.openDialog('exchangeFootprints', { mode, ids: [footprint], selected: true });
  }

  function rebase(): string {
    const next = rebaseFootprint(store, was, edit);
    edit = next.edit;
    return next.message;
  }

  function tidyPaste() {
    const paste = parsePaste(form.paste);
    if (paste) form.paste = formatPaste(paste);
  }

  const ATTRIBUTES = [
    ['noSim', 'Exclude from simulation'],
    ['boardOnly', 'Not in schematic'],
    ['dnp', 'Do not populate'],
    ['noBom', 'Exclude from bill of materials'],
    ['noPos', 'Exclude from position files'],
  ] as const;
</script>

<Dialog
  title="Footprint Properties"
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <div class="pages" role="tablist">
    {#each PAGES as name, i (name)}
      <button type="button" role="tab" aria-selected={page === i} onclick={() => (page = i)}>
        {name}
      </button>
    {/each}
  </div>
  <div class="page" role="tabpanel" aria-label={PAGES[0]} hidden={page !== 0}>
    <FieldsGrid {store} {form} />
    <div class="boxes">
      <fieldset>
        <legend>Position</legend>
        <label for="fp-x">X:</label><Length id="fp-x" zeroIfEmpty bind:text={form.x} /><span>mm</span>
        <label for="fp-y">Y:</label><Length id="fp-y" zeroIfEmpty bind:text={form.y} /><span>mm</span>
        <label for="fp-orientation">Orientation:</label>
        <Angle id="fp-orientation" list="fp-orientations" zeroIfEmpty bind:text={form.orientation} />
        <span>deg</span>
        <datalist id="fp-orientations">
          {#each ['0', '90', '-90', '180'] as angle (angle)}<option value={angle}></option>{/each}
        </datalist>
        <label for="fp-side">Side:</label>
        <select id="fp-side" bind:value={form.side}>
          <option value="F.Cu">Front</option>
          <option value="B.Cu">Back</option>
        </select>
        <span></span>
        <label for="fp-height">Height:</label>
        <Length id="fp-height" bind:text={form.height} /><span>mm</span>
        <label class="box"><input type="checkbox" bind:checked={form.locked} /> Locked</label>
      </fieldset>
      <fieldset>
        <legend>Fabrication Attributes</legend>
        <label for="fp-type">Footprint type:</label>
        <select id="fp-type" bind:value={form.type}>
          {#each FOOTPRINT_TYPES as type (type)}<option value={type}>{type}</option>{/each}
        </select>
        <span></span>
        {#each ATTRIBUTES as [key, label] (key)}
          <label class="box"><input type="checkbox" bind:checked={form[key]} /> {label}</label>
        {/each}
      </fieldset>
    </div>
    <p class="library">Library link: <span class="mono">{form.libraryLink}</span></p>
    <p class="exchange">
      <button type="button" onclick={() => void exchange('update')}>
        Update Footprint from Library…
      </button>
      <button type="button" onclick={() => void exchange('change')}>Change Footprint…</button>
    </p>
  </div>
  <div class="page" role="tabpanel" aria-label={PAGES[1]} hidden={page !== 1}>
    <fieldset>
      <legend>Clearances</legend>
      <p class="note">Leave values blank to use Board Setup values.</p>
      <label for="fp-clearance">Pad clearance:</label>
      <Length id="fp-clearance" bind:text={form.clearance} /><span>mm</span>
      <label for="fp-paste">Solder paste clearance:</label>
      <input
        id="fp-paste"
        bind:value={form.paste}
        onblur={tidyPaste}
        title="Local solder paste clearance for this footprint.
Enter an absolute value (e.g., -0.1mm), a percentage (e.g., -5%), or both (e.g., -0.1mm - 5%).
If blank, the global value is used."
      />
      <span></span>
      <p class="note">Note: solder mask and paste values are used only for pads on copper layers.</p>
    </fieldset>
    <fieldset>
      <legend>Pad Connections</legend>
      <label for="fp-zone">Pad connection to zones:</label>
      <select id="fp-zone" bind:value={form.zone}>
        {#each ZONE_CHOICES as choice (choice.value)}
          <option value={choice.value}>{choice.label}</option>
        {/each}
      </select>
    </fieldset>
  </div>
  <div class="page" role="tabpanel" aria-label={PAGES[2]} hidden={page !== 2}>
    <Models3d {form} />
  </div>
</Dialog>

<style>
  .pages {
    display: flex;
    gap: var(--sp-2);
    margin-bottom: var(--sp-4);
  }
  .pages button[aria-selected='true'] {
    border-color: var(--accent);
  }
  .page {
    width: min(720px, 85vw);
    height: min(480px, 65vh);
    overflow: auto;
  }
  .boxes {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--sp-4);
    margin-top: var(--sp-4);
  }
  fieldset {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-content: start;
    align-items: center;
    gap: var(--sp-2) var(--sp-3);
    margin: 0 0 var(--sp-4);
    border: 1px solid var(--line);
  }
  .box,
  .note {
    grid-column: 1 / -1;
  }
  .note {
    margin: 0;
    font-style: italic;
  }
  .library {
    margin: 0;
  }
  .exchange {
    display: flex;
    gap: var(--sp-3);
    margin: var(--sp-3) 0 0;
  }
</style>
