<!-- Ported from KiCad: pcbnew/dialogs/dialog_global_edit_text_and_graphics.cpp and dialog_global_edit_text_and_graphics_base.cpp (DIALOG_GLOBAL_EDIT_TEXT_AND_GRAPHICS: the controls and labels, TransferDataToWindow and its grid of layer defaults, onActionButtonChange, onDimensionItemCheckbox, onAutoTextThickness, the filters ticked by their values) @ 97647cd -->
<!-- Deliberate differences: those of lib/tools.ts. A font is typed by its name. The computed thickness isn't shown beside "Auto thickness", which is a box where KiCad has a toggle button. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';
  import { get } from 'svelte/store';

  import { rebaseDialog } from '../../lib/dialogs';
  import type { BoardStore } from '../../lib/stores';
  import {
    GRAPHIC_SCOPE,
    LEAVE,
    skippedNotice,
    textEditFields,
    textEditForm,
  } from '../../lib/tools';
  import { formatNumber } from '../../lib/units';
  import { NET_LAYERS } from '../../lib/view';
  import Dialog from '../Dialog.svelte';
  import Length from '../fields/Length.svelte';
  import ItemFilter from './ItemFilter.svelte';
  import Select from './Select.svelte';
  import Tristate from './Tristate.svelte';
  import './dialog.css';

  let { store }: { store: BoardStore } = $props();

  // A dialog is made for one opening, on what was selected then.
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  const selection = untrack(() => get(store.selection));
  let form = $state(untrack(() => textEditForm(store)));
  onDestroy(() => (store.dialogMemory.textEdit = $state.snapshot(form)));

  const pseudo: string[] = Object.values(NET_LAYERS);
  const layers = untrack(() =>
    store.viewer
      .layers()
      .filter((l) => !pseudo.includes(l.canonical))
      .map((l) => ({ value: l.canonical, label: l.name })),
  );
  untrack(() => {
    if (!layers.some((l) => l.value === form.layer)) form.layer = layers[0]?.value ?? '';
  });

  type Row = Record<string, unknown>;
  const ROWS = [
    ['silk_layers', 'Silk Layers'],
    ['copper_layers', 'Copper Layers'],
    ['edge_cuts', 'Edge Cuts'],
    ['courtyards', 'Courtyards'],
    ['fab_layers', 'Fab Layers'],
    ['other_layers', 'Other Layers'],
  ] as const;
  const COLUMNS = [
    ['line_thickness', 'Line Thickness'],
    ['text_width', 'Text Width'],
    ['text_height', 'Text Height'],
    ['text_thickness', 'Text Thickness'],
    ['italic', 'Italic'],
    ['keep_upright', 'Keep Upright'],
  ] as const;
  let defaults = $state<Record<string, Row>>({});
  onMount(async () => {
    const result = await store.read({ command: 'get_board_setup', page: 'defaults' });
    defaults = (result?.fields ?? {}) as Record<string, Row>;
  });
  const cell = (value: unknown) =>
    typeof value === 'number'
      ? `${formatNumber(value, 'length')} mm`
      : typeof value === 'boolean'
        ? value
          ? '✓'
          : ''
        : '';

  const byValues = $derived(form.action === 'values');
  const dimensions = $derived(form.scope.footprint_dimensions || form.scope.board_dimensions);
  const dialog = $derived(store.dialog);

  async function ok() {
    const fields = textEditFields($state.snapshot(form), selection);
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

  const LENGTHS = [
    ['lineWidth', 'Line thickness:'],
    ['textWidth', 'Text width:'],
    ['textHeight', 'Text height:'],
    ['thickness', 'Text thickness:'],
  ] as const;
</script>

<Dialog
  title="Edit Text and Graphic Properties"
  open
  error={$dialog?.error ?? ''}
  onok={() => void ok()}
  oncancel={() => store.closeDialog()}
  okDisabled={$dialog?.busy}
  okLabel="Apply and Close"
  cancelLabel="Close"
>
  <div class="sections">
    <fieldset aria-label="Scope">
      <legend>Scope</legend>
      {#each GRAPHIC_SCOPE as [key, label], i (key)}
        <label class="box">
          <input
            type="checkbox"
            bind:checked={form.scope[key]}
            data-initial={i === 0 ? true : undefined}
          />
          {label}
        </label>
      {/each}
    </fieldset>

    <ItemFilter {form} {layers}>
      {#snippet after()}
        <label>
          <input type="checkbox" bind:checked={form.referenceOn} /> By parent reference designator:
        </label>
        <input
          aria-label="Reference filter"
          bind:value={form.reference}
          oninput={() => (form.referenceOn = true)}
        />
        <span></span>
        <label>
          <input type="checkbox" bind:checked={form.footprintOn} /> By parent footprint library link:
        </label>
        <input
          aria-label="Library link filter"
          bind:value={form.footprint}
          oninput={() => (form.footprintOn = true)}
        />
        <span></span>
      {/snippet}
    </ItemFilter>

    <fieldset aria-label="Action">
      <legend>Action</legend>
      <label class="box">
        <input type="radio" value="values" bind:group={form.action} /> Set to specified values:
      </label>
      <label for="gt-layer">Layer:</label>
      <Select
        id="gt-layer"
        disabled={!byValues}
        choices={[{ value: LEAVE, label: LEAVE }, ...layers]}
        bind:value={form.newLayer}
      />
      <span></span>
      <Tristate label="Visible  (fields only)" disabled={!byValues} bind:value={form.visible} />
      {#each LENGTHS as [key, label] (key)}
        <label for="gt-{key}">{label}</label>
        <Length
          id="gt-{key}"
          disabled={!byValues || (key === 'thickness' && form.autoThickness)}
          bind:text={form[key]}
        />
        <span>mm</span>
      {/each}
      <label class="box">
        <input type="checkbox" disabled={!byValues} bind:checked={form.autoThickness} /> Auto thickness
      </label>
      <label for="gt-font">Font:</label>
      <input id="gt-font" disabled={!byValues} bind:value={form.font} />
      <span></span>
      <Tristate label="Bold" disabled={!byValues} bind:value={form.bold} />
      <Tristate label="Italic" disabled={!byValues} bind:value={form.italic} />
      <Tristate label="Keep upright" disabled={!byValues} bind:value={form.keepUpright} />
      <label class="box">
        <input type="checkbox" disabled={!byValues} bind:checked={form.center} /> Center on footprint
      </label>
      <label class="box">
        <input type="radio" value="layer_defaults" bind:group={form.action} />
        {dimensions ? 'Set to layer and dimension default values:' : 'Set to layer default values:'}
      </label>
      <table class="box" aria-label="Layer defaults">
        <thead>
          <tr>
            <th></th>
            {#each COLUMNS as [key, label] (key)}<th scope="col">{label}</th>{/each}
          </tr>
        </thead>
        <tbody class:off={byValues}>
          {#each ROWS as [row, name] (row)}
            <tr>
              <th scope="row">{name}</th>
              {#each COLUMNS as [key] (key)}<td>{cell(defaults[row]?.[key])}</td>{/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </fieldset>
  </div>
</Dialog>

<style>
  table {
    border-collapse: collapse;
    font-size: var(--text-sm);
  }
  th,
  td {
    padding: var(--sp-1) var(--sp-2);
    border: 1px solid var(--line);
    text-align: center;
  }
  .off {
    color: var(--text-faint);
  }
</style>
