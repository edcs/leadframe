<!-- Ported from KiCad: pcbnew/dialogs/dialog_pad_properties.cpp and dialog_pad_properties_base.cpp (DIALOG_PAD_PROPERTIES: the controls and labels of its General and Clearance Overrides pages, which controls a type and a shape show) @ 97647cd -->
<!-- Deliberate differences: those of lib/pad.ts and PadPreview.svelte. A net is chosen from the board's nets, with no filter box. The Connections page's teardrops and custom shape pages are left out. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import {
    copperChoices,
    editLayers,
    FAB_CHOICES,
    hasConnection,
    hasHole,
    MODE_CHOICES,
    PAD_TYPE_CHOICES,
    PAD_ZONE_CHOICES,
    readPad,
    rebasePad,
    setMode,
    setShape,
    setType,
    SHAPE_CHOICES,
    SIM_CHOICES,
    submitPad,
    TECH_LAYERS,
    TRAP_AXES,
    type PadType,
    type ShapeChoice,
  } from '../../lib/pad';
  import { formatPaste, parsePaste } from '../../lib/footprint';
  import type { PadStackMode } from '../../lib/api';
  import type { BoardStore } from '../../lib/stores';
  import Dialog from '../Dialog.svelte';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';
  import PadPreview from './PadPreview.svelte';

  let { store, id }: { store: BoardStore; id: string } = $props();

  // A dialog is made for one opening: it holds what the board had then.
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  const read = () => untrack(() => readPad(store.viewer, id, edit.frame));
  const was = read();
  let form = $state(read());
  const nets = untrack(() => store.viewer.nets(null).nets.map((n) => n.name)).filter((n) => n !== '');
  nets.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));

  const PAGES = ['General', 'Clearance Overrides'];
  let page = $state(0);

  const dialog = $derived(store.dialog);
  const ok = () => void submitPad(store, was, form, edit, rebase);

  function rebase(): string {
    const next = rebasePad(store, was, edit);
    edit = next.edit;
    return next.message;
  }

  function tidyPaste() {
    const paste = parsePaste(form.paste);
    if (paste) form.paste = formatPaste(paste);
  }

  const shape = $derived(form.shapes[form.editLayer]);
  const round = $derived(shape.choice === 'circle' || shape.choice === 'custom_circle');
  const chamfered = $derived(shape.choice === 'chamfered' || shape.choice === 'mixed');

  const CORNERS = [
    ['top_left', 'Top left'],
    ['top_right', 'Top right'],
    ['bottom_left', 'Bottom left'],
    ['bottom_right', 'Bottom right'],
  ] as const;

  const value = (e: Event) => (e.currentTarget as HTMLSelectElement).value;

  function toggle(layer: string, on: boolean) {
    form.tech = on ? [...form.tech, layer] : form.tech.filter((l) => l !== layer);
  }
</script>

<Dialog
  title="Pad Properties"
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
>
  {#if form.status}<p class="status">{form.status}</p>{/if}
  <div class="pages" role="tablist">
    {#each PAGES as name, i (name)}
      <button type="button" role="tab" aria-selected={page === i} onclick={() => (page = i)}>
        {name}
      </button>
    {/each}
  </div>
  <div class="page" role="tabpanel" aria-label={PAGES[0]} hidden={page !== 0}>
    <div class="columns">
      <div class="grid">
        <label for="pad-type">Pad type:</label>
        <select
          id="pad-type"
          value={form.type}
          onchange={(e) => setType(form, value(e) as PadType, was)}
        >
          {#each PAD_TYPE_CHOICES as c (c.value)}<option value={c.value}>{c.label}</option>{/each}
        </select>
        <span></span>
        <label for="pad-number">Pad number:</label>
        <input id="pad-number" data-initial disabled={!hasConnection(form.type)} bind:value={form.number} />
        <span></span>
        <label for="pad-net">Net name:</label>
        <select id="pad-net" disabled={!hasConnection(form.type)} bind:value={form.net}>
          <option value="">&lt;no net&gt;</option>
          {#each nets as net (net)}<option value={net}>{net}</option>{/each}
        </select>
        <span></span>
        <label for="pad-x">Position X:</label>
        <Length id="pad-x" bind:text={form.x} />
        <span>mm</span>
        <label for="pad-y">Position Y:</label>
        <Length id="pad-y" bind:text={form.y} />
        <span>mm</span>
        <label for="pad-orientation">Orientation:</label>
        <Angle id="pad-orientation" zeroIfEmpty bind:text={form.orientation} />
        <span>deg</span>

        {#if form.type === 'pth'}
          <label for="pad-mode">Padstack mode:</label>
          <select
            id="pad-mode"
            value={form.mode}
            onchange={(e) => setMode(form, value(e) as PadStackMode)}
          >
            {#each MODE_CHOICES as c (c.value)}<option value={c.value}>{c.label}</option>{/each}
          </select>
          <span></span>
          <label for="pad-edit-layer">Edit layer:</label>
          <select id="pad-edit-layer" disabled={form.mode === 'normal'} bind:value={form.editLayer}>
            {#each editLayers(form) as l (l.value)}<option value={l.value}>{l.label}</option>{/each}
          </select>
          <span></span>
        {/if}

        <label for="pad-shape">Pad shape:</label>
        <select
          id="pad-shape"
          value={shape.choice}
          onchange={(e) => setShape(form, value(e) as ShapeChoice)}
        >
          {#each SHAPE_CHOICES as c (c.value)}<option value={c.value}>{c.label}</option>{/each}
        </select>
        <span></span>
        <label for="pad-width">{round ? 'Diameter:' : 'Pad size X:'}</label>
        <Length id="pad-width" bind:text={shape.width} />
        <span>mm</span>
        {#if !round}
          <label for="pad-height">Pad size Y:</label>
          <Length id="pad-height" bind:text={shape.height} />
          <span>mm</span>
        {/if}
        {#if shape.choice === 'trapezoid'}
          <label for="pad-delta">Trapezoid delta:</label>
          <Length id="pad-delta" bind:text={shape.trapDelta} />
          <span>mm</span>
          <label for="pad-axis">Trapezoid axis:</label>
          <select id="pad-axis" bind:value={shape.trapAxis}>
            {#each TRAP_AXES as c (c.value)}<option value={c.value}>{c.label}</option>{/each}
          </select>
          <span></span>
        {/if}
        {#if shape.choice === 'roundrect' || shape.choice === 'mixed'}
          <label for="pad-corner">Corner size:</label>
          <input id="pad-corner" inputmode="decimal" bind:value={shape.corner} />
          <span>%</span>
        {/if}
        {#if chamfered}
          <label for="pad-chamfer">Chamfer size:</label>
          <input id="pad-chamfer" inputmode="decimal" bind:value={shape.chamfer} />
          <span>%</span>
          <span>Chamfered corners:</span>
          <div class="corners">
            {#each CORNERS as [key, label] (key)}
              <label><input type="checkbox" bind:checked={shape.corners[key]} /> {label}</label>
            {/each}
          </div>
          <span></span>
        {/if}
        {#if shape.choice !== 'circle'}
          <label class="box">
            <input type="checkbox" bind:checked={shape.offset} /> Offset shape from hole
          </label>
          {#if shape.offset}
            <label for="pad-offset-x">Offset X:</label>
            <Length id="pad-offset-x" bind:text={shape.offsetX} />
            <span>mm</span>
            <label for="pad-offset-y">Offset Y:</label>
            <Length id="pad-offset-y" bind:text={shape.offsetY} />
            <span>mm</span>
          {/if}
        {/if}

        {#if hasHole(form.type)}
          <label for="pad-hole-shape">Hole shape:</label>
          <select id="pad-hole-shape" bind:value={form.holeShape}>
            <option value="Round">Round</option>
            <option value="Oblong">Oblong</option>
          </select>
          <span></span>
          <label for="pad-hole-x">{form.holeShape === 'Round' ? 'Diameter:' : 'Hole size X:'}</label>
          <Length id="pad-hole-x" bind:text={form.holeX} />
          <span>mm</span>
          {#if form.holeShape === 'Oblong'}
            <label for="pad-hole-y">Hole size Y:</label>
            <Length id="pad-hole-y" bind:text={form.holeY} />
            <span>mm</span>
          {/if}
        {/if}

        {#if hasConnection(form.type)}
          <label for="pad-to-die">Pad to die length:</label>
          <Length id="pad-to-die" bind:text={form.padToDie} />
          <span>mm</span>
        {/if}
        <label for="pad-fab">Fabrication property:</label>
        <select id="pad-fab" bind:value={form.fab}>
          {#each FAB_CHOICES as c (c.value)}<option value={c.value}>{c.label}</option>{/each}
        </select>
        <span></span>
        <label for="pad-sim">Simulation electrical type:</label>
        <select id="pad-sim" bind:value={form.sim}>
          {#each SIM_CHOICES as c (c)}<option value={c}>{c}</option>{/each}
        </select>
        <span></span>
      </div>

      <div class="side">
        <PadPreview {store} {form} {was} />
        <fieldset>
          <legend>Copper layers</legend>
          {#each copperChoices(form) as label, i (i)}
            <label>
              <input type="radio" name="pad-copper" value={i} bind:group={form.copper} />
              {label}
            </label>
          {/each}
        </fieldset>
        <fieldset>
          <legend>Technical layers</legend>
          {#each TECH_LAYERS as layer (layer)}
            <label>
              <input
                type="checkbox"
                checked={form.tech.includes(layer)}
                onchange={(e) => toggle(layer, e.currentTarget.checked)}
              />
              {form.layerNames[layer] ?? layer}
            </label>
          {/each}
        </fieldset>
      </div>
    </div>
  </div>
  <div class="page" role="tabpanel" aria-label={PAGES[1]} hidden={page !== 1}>
    <div class="grid">
      <label for="pad-clearance">Pad clearance:</label>
      <Length id="pad-clearance" bind:text={form.clearance} />
      <span>mm</span>
      <label for="pad-mask">Solder mask expansion:</label>
      <Length id="pad-mask" bind:text={form.maskMargin} />
      <span>mm</span>
      <label for="pad-paste">Solder paste clearance:</label>
      <input id="pad-paste" bind:value={form.paste} onblur={tidyPaste} />
      <span>mm / %</span>
      <label for="pad-zone">Zone connection:</label>
      <select id="pad-zone" bind:value={form.zone}>
        {#each PAD_ZONE_CHOICES as c (c.value)}<option value={c.value}>{c.label}</option>{/each}
        {#if !PAD_ZONE_CHOICES.some((c) => c.value === was.zone)}
          <option value={was.zone}>{was.zone}</option>
        {/if}
      </select>
      <span></span>
      <label for="pad-spoke-width">Spoke width:</label>
      <Length id="pad-spoke-width" bind:text={form.spokeWidth} />
      <span>mm</span>
      <label for="pad-spoke-angle">Spoke angle:</label>
      <Angle id="pad-spoke-angle" zeroIfEmpty bind:text={form.spokeAngle} />
      <span>deg</span>
      <label for="pad-gap">Thermal gap:</label>
      <Length id="pad-gap" bind:text={form.gap} />
      <span>mm</span>
    </div>
  </div>
</Dialog>

<style>
  .status {
    margin: 0 0 var(--sp-3);
    color: var(--text-dim);
  }
  .pages {
    display: flex;
    gap: var(--sp-2);
    margin-bottom: var(--sp-3);
  }
  .pages button[aria-selected='true'] {
    font-weight: 600;
  }
  .page {
    width: min(720px, 85vw);
    max-height: 66vh;
    overflow: auto;
  }
  .page[hidden] {
    display: none;
  }
  .columns {
    display: grid;
    grid-template-columns: 1fr 1fr;
    align-items: start;
    gap: var(--sp-5);
  }
  .grid {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--sp-2) var(--sp-3);
  }
  .box {
    grid-column: 1 / -1;
  }
  .side,
  fieldset {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
  }
  .corners {
    display: grid;
    grid-template-columns: 1fr 1fr;
  }
</style>
