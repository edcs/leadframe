<!-- Ported from KiCad: pcbnew/dialogs/dialog_non_copper_zones_properties.cpp and dialog_non_copper_zones_properties_base.cpp (DIALOG_NON_COPPER_ZONES_EDITOR: the controls and labels) @ 97647cd -->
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
  import { setHatched, SMOOTHING_CHOICES } from '../../lib/zone';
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
</script>

<Dialog
  title="Non Copper Zone Properties"
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  <div class="sections">
    <ZoneLayers {form} />
    <fieldset>
      <legend>Shape</legend>
      <label class="box"><input type="checkbox" bind:checked={form.locked} /> Locked</label>
      <ZoneOutline {form} />
      <label for="zone-min-width">Minimum width:</label>
      <Length id="zone-min-width" data-initial bind:text={form.minWidth} />
      <span>mm</span>
      <label for="zone-smoothing">Corner smoothing:</label>
      <Select id="zone-smoothing" choices={SMOOTHING_CHOICES} bind:value={form.smoothing} />
      <span></span>
      <label for="zone-radius">{form.smoothing === 'chamfer' ? 'Chamfer distance:' : 'Fillet radius:'}</label>
      <Length id="zone-radius" disabled={form.smoothing === 'none'} bind:text={form.radius} />
      <span>mm</span>
    </fieldset>
    <fieldset>
      <legend>Fill</legend>
      <label for="zone-fill">Fill type:</label>
      <Select
        id="zone-fill"
        choices={[
          { value: 'solid', label: 'Solid fill' },
          { value: 'hatch', label: 'Hatch pattern' },
        ]}
        bind:value={() => (form.hatched ? 'hatch' : 'solid'), (v) => setHatched(form, v === 'hatch')}
      />
      <span></span>
      {#if form.hatched}<ZoneHatch {form} />{/if}
    </fieldset>
  </div>
</Dialog>
