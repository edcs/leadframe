<!-- Ported from KiCad: pcbnew/dialogs/dialog_global_edit_tracks_and_vias.cpp and dialog_global_edit_tracks_and_vias_base.cpp (DIALOG_GLOBAL_EDIT_TRACKS_AND_VIAS: the controls and labels, onVias, updateViasCheckbox, onActionButtonChange, buildFilterLists, TransferDataToWindow) @ 97647cd -->
<!-- Deliberate differences: those of lib/tools.ts. The annular rings and protection features settings are left out, as the command has none. Nets and classes are chosen from lists with no filter box. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';
  import { get } from 'svelte/store';

  import { rebaseDialog } from '../../lib/dialogs';
  import { isCopper } from '../../lib/pad';
  import type { BoardStore } from '../../lib/stores';
  import {
    LEAVE,
    skippedNotice,
    trackEditFields,
    trackEditForm,
    type Sizes,
  } from '../../lib/tools';
  import { formatNumber } from '../../lib/units';
  import Dialog from '../Dialog.svelte';
  import Length from '../fields/Length.svelte';
  import ItemFilter from './ItemFilter.svelte';
  import Select from './Select.svelte';
  import './dialog.css';

  let { store }: { store: BoardStore } = $props();

  // A dialog is made for one opening, on what was selected then.
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  const selection = untrack(() => get(store.selection));
  let form = $state(untrack(() => trackEditForm(store)));
  onDestroy(() => (store.dialogMemory.trackEdit = $state.snapshot(form)));

  const layers = untrack(() =>
    store.viewer
      .layers()
      .filter((l) => isCopper(l.canonical))
      .map((l) => ({ value: l.canonical, label: l.name })),
  );
  const netList = untrack(() => store.viewer.nets(null).nets);
  const nets = netList.map((n) => n.name).filter((n) => n !== '');
  nets.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
  const netChoices = [{ value: '', label: '<no net>' }, ...nets.map((n) => ({ value: n, label: n }))];
  untrack(() => {
    // A net kept from another board.
    if (form.net !== '' && !nets.includes(form.net)) form.net = '';
    if (!layers.some((l) => l.value === form.layer)) form.layer = 'F.Cu';
  });

  let classes = $state(['Default']);
  let sizes = $state<Sizes>({ tracks: [], vias: [] });
  let loading = $state(true);
  onMount(async () => {
    const page = async (name: string) => {
      const result = await store.read({ command: 'get_board_setup', page: name });
      return (result?.fields ?? {}) as Record<string, unknown>;
    };
    const [netClasses, predefined] = [await page('net_classes'), await page('pre_defined_sizes')];
    const names = ((netClasses.classes ?? []) as { name: string }[]).map((c) => c.name);
    // KiCad lists the default class first.
    classes = ['Default', ...names.filter((n) => n !== 'Default')];
    if (!classes.includes(form.netClass)) form.netClass = 'Default';
    sizes = {
      tracks: ((predefined.tracks ?? []) as Sizes['tracks']).filter((t) => t.width != null),
      vias: ((predefined.vias ?? []) as Sizes['vias']).filter((v) => v.diameter != null),
    };
    loading = false;
  });

  const mm = (v: number) => `${formatNumber(v, 'length')} mm`;
  const widths = $derived([
    { value: LEAVE, label: LEAVE },
    ...sizes.tracks.map((t, i) => ({ value: String(i), label: mm(t.width) })),
  ]);
  const vias = $derived([
    { value: LEAVE, label: LEAVE },
    ...sizes.vias.map((v, i) => ({ value: String(i), label: `${mm(v.diameter)} / ${mm(v.hole)}` })),
  ]);

  const VIA_TYPES = [
    ['through', 'Through vias'],
    ['micro', 'Microvias'],
    ['blind', 'Blind vias'],
    ['buried', 'Buried vias'],
  ] as const;
  const viaCount = $derived(VIA_TYPES.filter(([key]) => form[key]).length);
  const byValues = $derived(form.action === 'values');
  const dialog = $derived(store.dialog);

  async function ok() {
    const fields = trackEditFields($state.snapshot(form), selection, sizes);
    if ('error' in fields) return store.dialogError(String(fields.error));
    await store.submitDialog(fields, selection, edit, rebase, undefined, (result) => {
      store.closeDialog();
      const notice = skippedNotice(result);
      if (notice) store.say(notice);
    });
  }

  function rebase(): string {
    const next = rebaseDialog(store, edit, true, 'board');
    edit = next.edit;
    return next.message;
  }
</script>

<Dialog
  title="Set Track and Via Properties"
  open
  error={$dialog?.error ?? ''}
  onok={() => void ok()}
  oncancel={() => store.closeDialog()}
  okDisabled={loading || $dialog?.busy}
  okLabel="Apply and Close"
  cancelLabel="Close"
>
  <div class="sections">
    <fieldset aria-label="Scope">
      <legend>Scope</legend>
      <label class="box"><input type="checkbox" bind:checked={form.tracks} data-initial /> Tracks</label>
      <label class="box">
        <input
          type="checkbox"
          checked={viaCount === VIA_TYPES.length}
          indeterminate={viaCount > 0 && viaCount < VIA_TYPES.length}
          onchange={(e) => {
            for (const [key] of VIA_TYPES) form[key] = e.currentTarget.checked;
          }}
        />
        Vias
      </label>
      {#each VIA_TYPES as [key, label] (key)}
        <label class="box sub"><input type="checkbox" bind:checked={form[key]} /> {label}</label>
      {/each}
    </fieldset>

    <ItemFilter {form} {layers}>
      {#snippet before()}
        <label><input type="checkbox" bind:checked={form.netOn} /> Filter items by net:</label>
        <Select
          aria-label="Net filter"
          choices={netChoices}
          bind:value={() => form.net, (v) => ((form.net = v), (form.netOn = true))}
        />
        <span></span>
        <label><input type="checkbox" bind:checked={form.classOn} /> Filter items by net class:</label>
        <Select
          aria-label="Net class filter"
          choices={classes}
          bind:value={() => form.netClass, (v) => ((form.netClass = v), (form.classOn = true))}
        />
        <span></span>
      {/snippet}
      {#snippet after()}
        <label><input type="checkbox" bind:checked={form.widthOn} /> Filter tracks by width:</label>
        <Length
          aria-label="Track width filter"
          bind:text={form.width}
          oninput={() => (form.widthOn = true)}
        />
        <span>mm</span>
        <label><input type="checkbox" bind:checked={form.viaOn} /> Filter vias by size:</label>
        <Length
          aria-label="Via size filter"
          bind:text={form.viaSize}
          oninput={() => (form.viaOn = true)}
        />
        <span>mm</span>
      {/snippet}
    </ItemFilter>

    <fieldset aria-label="Action">
      <legend>Action</legend>
      <label class="box">
        <input type="radio" value="values" bind:group={form.action} /> Set to specified values
      </label>
      <label for="ge-layer">Layer:</label>
      <Select
        id="ge-layer"
        disabled={!byValues}
        choices={[{ value: LEAVE, label: LEAVE }, ...layers]}
        bind:value={form.newLayer}
      />
      <span></span>
      <label for="ge-width">Track width:</label>
      <Select id="ge-width" disabled={!byValues} choices={widths} bind:value={form.newWidth} />
      <span></span>
      <label for="ge-via">Via size:</label>
      <Select id="ge-via" disabled={!byValues} choices={vias} bind:value={form.newVia} />
      <span></span>
      <label class="box">
        <input type="radio" value="net_class" bind:group={form.action} /> Set to net class / custom rule
        values
      </label>
    </fieldset>
  </div>
</Dialog>

<style>
  .sub {
    padding-left: var(--sp-5);
  }
</style>
