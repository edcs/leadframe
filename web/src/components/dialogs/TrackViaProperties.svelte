<!-- Ported from KiCad: pcbnew/dialogs/dialog_track_via_properties.cpp and dialog_track_via_properties_base.cpp (DIALOG_TRACK_VIA_PROPERTIES: the controls and labels, which of them a track, a via and a via type show and enable) @ 97647cd -->
<!-- Deliberate differences: those of lib/trackvia.ts. The questions about a net change show in the dialog itself. A net is chosen from the board's nets, with no filter box. The backdrill and post-machining sketches are left out. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import { MIXED } from '../../lib/panel';
  import type { BoardStore } from '../../lib/stores';
  import {
    BACKDRILL_CHOICES,
    CUSTOM,
    MACHINING_CHOICES,
    modeLayers,
    PRESET_CHOICES,
    readTrackVia,
    rebaseTrackVia,
    RING_CHOICES,
    setBackdrill,
    submitTrackVia,
    VIA_TYPE_CHOICES,
    type Ask,
  } from '../../lib/trackvia';
  import Dialog from '../Dialog.svelte';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';
  import Select from './Select.svelte';
  import Tristate from './Tristate.svelte';
  import './dialog.css';

  let { store, ids }: { store: BoardStore; ids: string[] } = $props();

  // A dialog is made for one opening: it holds what the board had then.
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  const read = () => untrack(() => readTrackVia(store.viewer, ids, edit.frame));
  const was = read();
  let form = $state(read());
  const nets = untrack(() => store.viewer.nets(null).nets.map((n) => n.name)).filter((n) => n !== '');
  nets.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
  const netChoices = [{ value: '', label: '<no net>' }, ...nets.map((n) => ({ value: n, label: n }))];

  const hasTracks = was.tracks.length > 0;
  const hasVias = was.vias.length > 0;
  const layers = was.copperLayers.map((l) => ({ value: l, label: was.layerNames[l] ?? l }));
  const external = (l: string) => l === 'F.Cu' || l === 'B.Cu';

  const dialog = $derived(store.dialog);
  let asking: { message: string; yes: string; no: string; answer: (yes: boolean) => void } | null =
    $state(null);
  const ask: Ask = (message, yes, no) =>
    new Promise((resolve) => {
      asking = {
        message,
        yes,
        no,
        answer: (a) => {
          asking = null;
          resolve(a);
        },
      };
    });
  let busy = false;

  async function ok() {
    if (busy) return;
    busy = true;
    try {
      await submitTrackVia(store, was, form, edit, ask, rebase);
    } finally {
      busy = false;
    }
  }

  function rebase(): string {
    const next = rebaseTrackVia(store, was, edit);
    edit = next.edit;
    return next.message;
  }

  const via = $derived(form.via);
  const through = $derived(via.type === 'Through');
  const bottom = $derived(['Backdrill bottom', 'Backdrill both'].includes(via.backdrill));
  const top = $derived(['Backdrill top', 'Backdrill both'].includes(via.backdrill));
  const editLayers = $derived(
    via.mode === MIXED
      ? [{ value: 'F.Cu', label: was.layerNames['F.Cu'] ?? 'F.Cu' }]
      : modeLayers(via.mode, was.copperLayers).map((l) => ({
          value: l,
          label:
            via.mode === 'front_inner_back' && l === 'In1.Cu'
              ? 'Inner Layers'
              : (was.layerNames[l] ?? l),
        })),
  );

  function setType() {
    if (via.type === 'Through') [via.top, via.bottom] = ['F.Cu', 'B.Cu'];
  }
</script>

<Dialog
  title="Track & Via Properties"
  open
  error={$dialog?.error ?? ''}
  onok={() => void ok()}
  oncancel={() => (asking ? asking.answer(false) : store.closeDialog())}
  okDisabled={asking !== null}
>
  {#if asking}
    <div class="confirm" role="alertdialog" aria-label="Confirmation">
      <p>{asking.message}</p>
      <button type="button" onclick={() => asking?.answer(true)}>{asking.yes}</button>
      <button type="button" onclick={() => asking?.answer(false)}>{asking.no}</button>
    </div>
  {/if}
  <div class="sections" hidden={asking !== null}>
    <fieldset>
      <legend>Common</legend>
      <label for="tv-net">Net:</label>
      <Select
        id="tv-net"
        disabled={!hasTracks && form.autoNet === 'on'}
        choices={netChoices}
        bind:value={() => form.net, (v) => ((form.net = v), hasVias && (form.autoNet = 'off'))}
      />
      <span></span>
      {#if hasVias}
        <Tristate label="Automatically update via nets" bind:value={form.autoNet} />
      {/if}
      <Tristate label="Locked" bind:value={form.locked} />
    </fieldset>

    {#if hasTracks}
      <fieldset aria-label="Track">
        <legend>Track</legend>
        <label for="tv-start-x">Start X:</label>
        <Length id="tv-start-x" bind:text={form.track.startX} />
        <span>mm</span>
        <label for="tv-start-y">Start Y:</label>
        <Length id="tv-start-y" bind:text={form.track.startY} />
        <span>mm</span>
        <label for="tv-end-x">End X:</label>
        <Length id="tv-end-x" bind:text={form.track.endX} />
        <span>mm</span>
        <label for="tv-end-y">End Y:</label>
        <Length id="tv-end-y" bind:text={form.track.endY} />
        <span>mm</span>
        <label for="tv-width">Width:</label>
        <Length id="tv-width" data-initial bind:text={form.track.width} />
        <span>mm</span>
        <label for="tv-layer">Layer:</label>
        <Select id="tv-layer" choices={layers} bind:value={form.track.layer} />
        <span></span>
        <Tristate
          label="Solder mask"
          disabled={form.track.layer !== MIXED && !external(form.track.layer)}
          bind:value={form.track.mask}
        />
        <label for="tv-margin">Solder mask margin:</label>
        <Length
          id="tv-margin"
          disabled={form.track.mask !== 'on' && form.track.mask !== 'mixed'}
          bind:text={form.track.margin}
        />
        <span>mm</span>
      </fieldset>
    {/if}

    {#if hasVias}
      <fieldset aria-label="Vias">
        <legend>Vias</legend>
        <label for="tv-x">Position X:</label>
        <Length id="tv-x" bind:text={form.via.x} />
        <span>mm</span>
        <label for="tv-y">Position Y:</label>
        <Length id="tv-y" bind:text={form.via.y} />
        <span>mm</span>
        <label for="tv-mode">Padstack mode:</label>
        <Select
          id="tv-mode"
          choices={[
            { value: 'normal', label: 'Normal' },
            { value: 'front_inner_back', label: 'Front/Inner/Back' },
            { value: 'custom', label: 'Custom' },
          ]}
          bind:value={() => form.via.mode, (v) => ((form.via.mode = v as typeof form.via.mode), (form.via.editLayer = 'F.Cu'))}
        />
        <span></span>
        <label for="tv-edit-layer">Edit layer:</label>
        <Select
          id="tv-edit-layer"
          disabled={via.mode === 'normal' || via.mode === MIXED}
          choices={editLayers}
          bind:value={form.via.editLayer}
        />
        <span></span>
        <label for="tv-diameter">Diameter:</label>
        {#key via.editLayer}
          <Length id="tv-diameter" bind:text={form.via.diameters[form.via.editLayer]} />
        {/key}
        <span>mm</span>
        <label for="tv-hole">Hole:</label>
        <Length id="tv-hole" bind:text={form.via.drill} />
        <span>mm</span>
        <label for="tv-type">Via type:</label>
        <Select id="tv-type" choices={VIA_TYPE_CHOICES} bind:value={form.via.type} onchange={setType} />
        <span></span>
        <label for="tv-top">Start layer:</label>
        <Select id="tv-top" disabled={through} choices={layers} bind:value={form.via.top} />
        <span></span>
        <label for="tv-bottom">End layer:</label>
        <Select id="tv-bottom" disabled={through} choices={layers} bind:value={form.via.bottom} />
        <span></span>
        {#if was.copperLayers.length > 2}
          <label for="tv-rings">Annular rings:</label>
          <Select id="tv-rings" choices={RING_CHOICES} bind:value={form.via.rings} />
          <span></span>
        {/if}
        <label for="tv-protection">Protection features:</label>
        <Select
          id="tv-protection"
          choices={PRESET_CHOICES.filter((c) => c !== CUSTOM || was.via.preset === CUSTOM)}
          bind:value={form.via.preset}
        />
        <span></span>
        <label for="tv-backdrill">Backdrill:</label>
        <Select
          id="tv-backdrill"
          disabled={!through}
          choices={BACKDRILL_CHOICES}
          bind:value={() => form.via.backdrill, (v) => setBackdrill(form, v)}
        />
        <span></span>
        {#if bottom}
          <label for="tv-bottom-size">Bottom backdrill size:</label>
          <Length id="tv-bottom-size" bind:text={form.via.bottomSize} />
          <span>mm</span>
          <label for="tv-bottom-layer">Bottom backdrill must-cut:</label>
          <Select id="tv-bottom-layer" choices={layers} bind:value={form.via.bottomLayer} />
          <span></span>
        {/if}
        {#if top}
          <label for="tv-top-size">Top backdrill size:</label>
          <Length id="tv-top-size" bind:text={form.via.topSize} />
          <span>mm</span>
          <label for="tv-top-layer">Top backdrill must-cut:</label>
          <Select id="tv-top-layer" choices={layers} bind:value={form.via.topLayer} />
          <span></span>
        {/if}
        {#each [['front', 'Front'], ['back', 'Back']] as const as [side, name] (side)}
          <label for="tv-pm-{side}">{name} post-machining:</label>
          <Select id="tv-pm-{side}" choices={MACHINING_CHOICES} bind:value={form.via[side].mode} />
          <span></span>
          {#if form.via[side].mode === 'Countersink' || form.via[side].mode === 'Counterbore'}
            <label for="tv-pm-{side}-size">{name} size:</label>
            <Length id="tv-pm-{side}-size" bind:text={form.via[side].size} />
            <span>mm</span>
          {/if}
          {#if form.via[side].mode === 'Counterbore'}
            <label for="tv-pm-{side}-depth">{name} depth:</label>
            <Length id="tv-pm-{side}-depth" bind:text={form.via[side].depth} />
            <span>mm</span>
          {/if}
          {#if form.via[side].mode === 'Countersink'}
            <label for="tv-pm-{side}-angle">{name} angle:</label>
            <Angle id="tv-pm-{side}-angle" bind:text={form.via[side].angle} />
            <span>deg</span>
          {/if}
        {/each}
      </fieldset>
    {/if}
  </div>
</Dialog>
