<!-- Ported from KiCad: pcbnew/dialogs/dialog_rule_area_properties.cpp and dialog_rule_area_properties_base.cpp (DIALOG_RULE_AREA_PROPERTIES: the controls and labels, and the page it opens on) @ 97647cd -->
<!-- Deliberate differences: those of lib/zone.ts. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import type { BoardStore } from '../../lib/stores';
  import { readZone, rebaseZone, submitZone } from '../../lib/zone';
  import Dialog from '../Dialog.svelte';
  import ZoneLayers from './ZoneLayers.svelte';
  import ZoneOutline from './ZoneOutline.svelte';
  import './dialog.css';
  import { KEEP_OUTS, PLACEMENT_CHOICES } from '../../lib/zone';

  let { store, id }: { store: BoardStore; id: string } = $props();

  // A dialog is made for one opening: it holds what the board had then.
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  const read = () => untrack(() => readZone(store.viewer, id, edit.frame));
  const was = read();
  let form = $state(read());

  const dialog = $derived(store.dialog);
  const ok = () => void submitZone(store, was, form, edit, rebase);

  function rebase(): string {
    const next = rebaseZone(store, was, edit);
    edit = next.edit;
    return next.message;
  }

  // It opens on the placement page for an area that only places.
  let page = $state(
    untrack(() => (was.placement.enabled && !Object.values(was.keepOut).some(Boolean) ? 1 : 0)),
  );
</script>

<Dialog
  title="Rule Area Properties"
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <div class="sections">
    <ZoneLayers {form} />
    <fieldset>
      <legend>Area</legend>
      <label for="zone-name">Area name:</label>
      <input id="zone-name" data-initial bind:value={form.name} />
      <span></span>
      <label class="box"><input type="checkbox" bind:checked={form.locked} /> Locked</label>
      <ZoneOutline {form} />
    </fieldset>
    <div>
      <div role="tablist">
        {#each ['Keepouts', 'Placement'] as name, i (name)}
          <button type="button" role="tab" aria-selected={page === i} onclick={() => (page = i)}>
            {name}
          </button>
        {/each}
      </div>
      {#if page === 0}
        <fieldset aria-label="Keepouts">
          {#each KEEP_OUTS as [key, label] (key)}
            <label class="box"><input type="checkbox" bind:checked={form.keepOut[key]} /> {label}</label>
          {/each}
        </fieldset>
      {:else}
        <fieldset aria-label="Placement">
          <label class="box">
            <input
              type="radio"
              name="placement"
              checked={!form.placement.enabled}
              onchange={() => (form.placement.enabled = false)}
            />
            No placement
          </label>
          {#each PLACEMENT_CHOICES as c (c.value)}
            {#if c.value !== 'design_block' || was.placement.type === c.value}
              <label class="box">
                <input
                  type="radio"
                  name="placement"
                  checked={form.placement.enabled && form.placement.type === c.value}
                  onchange={() => (form.placement = { enabled: true, type: c.value, source: '' })}
                />
                {c.label}
              </label>
            {/if}
          {/each}
          {#if form.placement.enabled}
            <label for="zone-source">Source:</label>
            <input id="zone-source" bind:value={form.placement.source} />
            <span></span>
          {/if}
        </fieldset>
      {/if}
    </div>
  </div>
</Dialog>
