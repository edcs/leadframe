<!-- Ported from KiCad: pcbnew/dialogs/dialog_exchange_footprints.cpp and dialog_exchange_footprints_base.cpp (DIALOG_EXCHANGE_FOOTPRINTS: the titles, choices and labels of each mode, which of them show, checkAll, confirmPadChanges' question before an update, the report) @ 97647cd -->
<!-- Deliberate differences: those of lib/tools.ts. A library ID is typed, with no button that opens the chooser. The report has no severity filters and can't be saved. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import { rebaseDialog } from '../../lib/dialogs';
  import type { ExchangedFootprint } from '../../lib/api';
  import type { BoardStore } from '../../lib/stores';
  import {
    EXCHANGE_OPTIONS,
    exchangeFields,
    exchangeForm,
    exchangeReport,
    exchangeWithQuestion,
    PAD_CHANGES_DETAIL,
    rememberExchange,
    type ExchangeMode,
    type ExchangeOption,
    type MatchMode,
    type ReportLine,
  } from '../../lib/tools';
  import Dialog from '../Dialog.svelte';
  import './dialog.css';

  let {
    store,
    mode,
    ids,
    selected,
  }: { store: BoardStore; mode: ExchangeMode; ids: string[]; selected: boolean } = $props();

  // A dialog is made for one opening, on the footprints selected then.
  const update = untrack(() => mode === 'update');
  let edit = untrack(() => store.startEdit());
  onDestroy(() => store.endEdit(edit));
  let form = $state(untrack(() => exchangeForm(store, mode, ids, selected)));
  onDestroy(() => rememberExchange(store, $state.snapshot(form)));
  let report = $state<ReportLine[]>([]);

  const verb = update ? 'Update' : 'Change';
  const MATCHES: { value: MatchMode; label: string; field?: 'reference' | 'value' | 'libId' }[] = [
    { value: 'all', label: `${verb} all footprints on board` },
    { value: 'selected', label: `${verb} selected footprint(s)` },
    {
      value: 'reference',
      label: `${verb} footprints matching reference designator:`,
      field: 'reference',
    },
    { value: 'value', label: `${verb} footprints matching value:`, field: 'value' },
    { value: 'lib_id', label: `${verb} footprints with library id:`, field: 'libId' },
  ];
  // KiCad hides "all" when changing, and "selected" with no footprint selected.
  const matches = MATCHES.filter(
    (m) => (update || m.value !== 'all') && (m.value !== 'selected' || form.ids.length > 0),
  );

  const LABELS: Record<ExchangeOption, string> = {
    remove_extra_text: 'Remove text items if not in library footprint',
    reset_text_layers: `${update ? 'Update/reset' : 'Update'} text layers and visibilities`,
    reset_text_effects: `${update ? 'Update/reset' : 'Update'} text sizes and styles`,
    reset_text_positions: update ? 'Update/reset text position and rotation' : 'Update text positions',
    reset_text_content: `${update ? 'Update/reset' : 'Update'} text content`,
    reset_fabrication_attributes: `${update ? 'Update/reset' : 'Update'} fabrication attributes`,
    reset_clearance_overrides: `${update ? 'Update/reset' : 'Update'} clearance overrides`,
    reset_3d_models: `${update ? 'Update/reset' : 'Update'} 3D models`,
    reset_transform: 'Reset scale',
    match_pad_positions: 'Match pad positions',
  };

  const dialog = $derived(store.dialog);

  function checkAll(checked: boolean) {
    for (const key of EXCHANGE_OPTIONS) form.options[key] = checked;
  }

  let asking: { message: string; answer: (yes: boolean) => void } | null = $state(null);
  const ask = (message: string) =>
    new Promise<boolean>((resolve) => {
      asking = {
        message,
        answer: (yes) => {
          asking = null;
          resolve(yes);
        },
      };
    });
  // The dry run before an update can take a while on a large board: OK waits meanwhile.
  let checking = $state(false);

  async function ok() {
    if (checking) return;
    checking = true;
    try {
      await exchangeWithQuestion(store, $state.snapshot(form), ask, submit);
    } finally {
      checking = false;
    }
  }

  /** Puts the keyboard on the question's Update button. */
  function focused(node: HTMLElement) {
    node.focus();
  }

  async function submit() {
    report = [];
    await store.submitDialog(
      exchangeFields($state.snapshot(form)),
      form.ids,
      edit,
      rebase,
      undefined,
      (result) => {
        report = exchangeReport(form.mode, (result.footprints ?? []) as ExchangedFootprint[]);
      },
    );
  }

  function rebase(): string {
    const next = rebaseDialog(store, edit, true, 'board');
    edit = next.edit;
    return next.message;
  }
</script>

<Dialog
  title={update ? 'Update Footprints' : 'Change Footprints'}
  open
  error={$dialog?.error ?? ''}
  onok={() => void ok()}
  oncancel={() => (asking ? asking.answer(false) : store.closeDialog())}
  okDisabled={$dialog?.busy || checking || asking !== null}
  okLabel={verb}
  cancelLabel="Close"
>
  {#if asking}
    <div class="confirm" role="alertdialog" aria-label="Confirmation">
      <p>{asking.message}</p>
      <p>{PAD_CHANGES_DETAIL}</p>
      <button type="button" use:focused onclick={() => asking?.answer(true)}>Update</button>
      <button type="button" onclick={() => asking?.answer(false)}>Cancel</button>
    </div>
  {/if}
  {#if checking && !asking && !$dialog?.busy}
    <p role="status">Checking the library footprints…</p>
  {/if}
  <div class="page" hidden={asking !== null} aria-busy={checking}>
    {#each matches as m (m.value)}
      <div class="row">
        <label>
          <input
            type="radio"
            value={m.value}
            bind:group={form.match}
            data-initial={form.match === m.value ? true : undefined}
          />
          {m.label}
        </label>
        {#if m.field}
          {@const field = m.field}
          <input
            aria-label={m.label}
            bind:value={form[field]}
            oninput={() => (form.match = m.value)}
          />
        {/if}
      </div>
    {/each}
    {#if !update}
      <div class="row">
        <label for="ex-new">New footprint library id:</label>
        <input id="ex-new" bind:value={form.newLibId} />
      </div>
    {/if}
    <fieldset>
      <legend>Update Options</legend>
      {#each EXCHANGE_OPTIONS as key (key)}
        <label><input type="checkbox" bind:checked={form.options[key]} /> {LABELS[key]}</label>
      {/each}
      <div class="all">
        <button type="button" onclick={() => checkAll(true)}>Check All Update Options</button>
        <button type="button" onclick={() => checkAll(false)}>Uncheck All Update Options</button>
      </div>
    </fieldset>
    <ul class="report" role="log" aria-label="Output Messages">
      {#each report as line, i (i)}
        <li class={line.severity}>{line.text}</li>
      {/each}
    </ul>
  </div>
</Dialog>

<style>
  .page {
    width: min(640px, 85vw);
    max-height: 66vh;
    overflow: auto;
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: var(--sp-3);
    min-height: var(--row-h);
  }
  fieldset {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--sp-2) var(--sp-3);
    margin: var(--sp-4) 0;
    border: 1px solid var(--line);
  }
  .all {
    grid-column: 1 / -1;
    display: flex;
    gap: var(--sp-3);
  }
  .report {
    height: 120px;
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    overflow: auto;
    list-style: none;
    border: 1px solid var(--line);
    user-select: text;
  }
  .error {
    color: var(--danger);
  }
  .warning {
    font-weight: 600;
  }
</style>
