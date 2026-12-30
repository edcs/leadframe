<!-- Ported from KiCad: pcbnew/dialogs/panel_zone_properties.cpp, panel_zone_properties_base.cpp and dialog_copper_zones.cpp (the controls and labels, and which of them a choice shows) @ 97647cd -->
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
  import {
    CONNECTION_CHOICES,
    ISLAND_CHOICES,
    SMOOTHING_CHOICES,
  } from '../../lib/zone';
  import Length from '../fields/Length.svelte';
  import Select from './Select.svelte';
  import ZoneHatch from './ZoneHatch.svelte';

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

  const nets = untrack(() => store.viewer.nets(null).nets.map((n) => n.name)).filter((n) => n !== '');
  nets.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
  const netChoices = [{ value: '', label: '<no net>' }, ...nets.map((n) => ({ value: n, label: n }))];
</script>

<Dialog
  title="Copper Zone Properties"
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <div class="sections">
    <ZoneLayers {form} />
    <fieldset>
      <legend>General</legend>
      <label for="zone-name">Zone name:</label>
      <input id="zone-name" data-initial bind:value={form.name} />
      <span></span>
      <label for="zone-net">Net name:</label>
      <Select id="zone-net" choices={netChoices} bind:value={form.net} />
      <span></span>
      {#if form.net === ''}
        <p class="box warning">&lt;no net&gt; will result in an isolated copper island.</p>
      {/if}
      <label class="box"><input type="checkbox" bind:checked={form.locked} /> Locked</label>
      <ZoneOutline {form} />
      <label for="zone-smoothing">Corner smoothing:</label>
      <Select id="zone-smoothing" choices={SMOOTHING_CHOICES} bind:value={form.smoothing} />
      <span></span>
      {#if form.smoothing !== 'none'}
        <label for="zone-radius">{form.smoothing === 'chamfer' ? 'Chamfer distance:' : 'Fillet radius:'}</label>
        <Length id="zone-radius" bind:text={form.radius} />
        <span>mm</span>
      {/if}
      <label for="zone-islands">Remove islands:</label>
      <Select
        id="zone-islands"
        disabled={form.net === ''}
        choices={ISLAND_CHOICES}
        bind:value={() => (form.net === '' ? 'never' : form.islands), (v) => (form.islands = v)}
      />
      <span></span>
      {#if form.net !== '' && form.islands === 'below_area_limit'}
        <label for="zone-area">Area limit:</label>
        <input id="zone-area" inputmode="decimal" bind:value={form.area} />
        <span>mm²</span>
      {/if}
    </fieldset>
    <fieldset>
      <legend>Clearances &amp; Pad Connections</legend>
      <label for="zone-clearance">Clearance:</label>
      <Length id="zone-clearance" bind:text={form.clearance} />
      <span>mm</span>
      <label for="zone-min-width">Minimum width:</label>
      <Length id="zone-min-width" bind:text={form.minWidth} />
      <span>mm</span>
      <label for="zone-connection">Pad connections:</label>
      <Select id="zone-connection" choices={CONNECTION_CHOICES} bind:value={form.connection} />
      <span></span>
      <label for="zone-gap">Thermal relief gap:</label>
      <Length id="zone-gap" bind:text={form.thermalGap} />
      <span>mm</span>
      <label for="zone-spoke">Thermal spoke width:</label>
      <Length id="zone-spoke" bind:text={form.spokeWidth} />
      <span>mm</span>
    </fieldset>
    <fieldset>
      <legend>Hatched Fill</legend>
      <label class="box"><input type="checkbox" bind:checked={form.hatched} /> Hatched fill</label>
      {#if form.hatched}
        <ZoneHatch {form} />
        <span class="box">Hatch offset overrides:</span>
        {#each form.offsets as offset (offset.layer)}
          <span class="box">{form.choices.find((c) => c.value === offset.layer)?.label ?? offset.layer}</span>
          <label for="zone-x-{offset.layer}">X Offset:</label>
          <Length id="zone-x-{offset.layer}" aria-label="{offset.layer} X Offset" bind:text={offset.x} />
          <span>mm</span>
          <label for="zone-y-{offset.layer}">Y Offset:</label>
          <Length id="zone-y-{offset.layer}" aria-label="{offset.layer} Y Offset" bind:text={offset.y} />
          <span>mm</span>
        {/each}
      {/if}
    </fieldset>
  </div>
</Dialog>
