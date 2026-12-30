<!-- Ported from KiCad: pcbnew/dialogs/dialog_board_setup.cpp (DIALOG_BOARD_SETUP), common/widgets/paged_dialog.cpp (PAGED_DIALOG: the tree beside the page) @ 97647cd -->
<!-- Deliberate differences: those of setup/setup.ts and setup/pages.ts. There is no search box and no "Import Settings from Another Board...". -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import type { BoardStore } from '../lib/stores';
  import Dialog from './Dialog.svelte';
  import BoardEditorLayers from './setup/BoardEditorLayers.svelte';
  import BoardFinish from './setup/BoardFinish.svelte';
  import DrillChart from './setup/DrillChart.svelte';
  import { flatPages, pageTitle } from './setup/pages';
  import PhysicalStackup from './setup/PhysicalStackup.svelte';
  import { BoardSetupSession } from './setup/setup';
  import SolderMaskPaste from './setup/SolderMaskPaste.svelte';

  let { store }: { store: BoardStore } = $props();

  // A dialog is made for one opening.
  const session = untrack(() => new BoardSetupSession(store));
  const setup = session.state;
  onDestroy(() => session.close());
  void session.load($setup.page);

  const dialog = $derived(store.dialog);
  const pages = flatPages();
  const layers = $derived($setup.pages.board_editor_layers);
  /** A page whose panel reads another waits for both. */
  const shownLoaded = $derived(
    $setup.pages[$setup.page] !== undefined &&
      ($setup.page !== 'physical_stackup' || layers !== undefined),
  );
  const change = (page: string) => (fields: Record<string, unknown>) => session.change(page, fields);
  const problem = (page: string) => (box: string, message: string | null) =>
    session.problem(page, box, message);
</script>

<Dialog
  title="Board Setup"
  open
  error={$dialog?.error ?? ''}
  okDisabled={$setup.question !== null}
  onok={() => void session.ok()}
  oncancel={() => store.closeDialog()}
>
  <div class="setup">
    <nav aria-label="Pages">
      {#each pages as { node, depth } (node.title)}
        {#if node.page === undefined}
          <p class="heading" style:--depth={depth}>{node.title}</p>
        {:else}
          <button
            type="button"
            style:--depth={depth}
            disabled={node.waitsFor !== undefined}
            aria-current={$setup.page === node.page ? 'page' : undefined}
            onclick={() => void session.show(node.page!)}
          >
            {node.title}
            {#if node.waitsFor}<small>waits for {node.waitsFor}</small>{/if}
          </button>
        {/if}
      {/each}
    </nav>
    <section aria-label={pageTitle($setup.page)}>
      {#if $setup.question}
        <div role="alertdialog" aria-label="Warning" class="question">
          <p>{$setup.question.text}</p>
          <details>
            <summary>Show Details</summary>
            <ul>
              {#each $setup.question.items as item, i (i)}<li>{item}</li>{/each}
            </ul>
          </details>
          <button type="button" onclick={() => void session.answer(true)}>Continue</button>
          <button type="button" onclick={() => void session.answer(false)}>Go Back</button>
        </div>
      {/if}
      {#if !shownLoaded}<p>Reading the page…</p>{/if}
      <!-- A page once shown stays, with what was typed in it. -->
      {#if layers}
        <div hidden={$setup.page !== 'board_editor_layers'}>
          <BoardEditorLayers fields={layers.fields} onchange={change('board_editor_layers')} />
        </div>
      {/if}
      {#if $setup.pages.physical_stackup && layers}
        <div hidden={$setup.page !== 'physical_stackup'}>
          <PhysicalStackup
            fields={$setup.pages.physical_stackup.fields}
            onchange={change('physical_stackup')}
            onproblem={problem('physical_stackup')}
            layers={layers.fields}
            copperRead={layers.original.copper_layers}
            oncopper={(n) => session.setCopperCount(n)}
          />
        </div>
      {/if}
      {#if $setup.pages.board_finish}
        <div hidden={$setup.page !== 'board_finish'}>
          <BoardFinish fields={$setup.pages.board_finish.fields} onchange={change('board_finish')} />
        </div>
      {/if}
      {#if $setup.pages.drill_chart}
        <div hidden={$setup.page !== 'drill_chart'}>
          <DrillChart
            fields={$setup.pages.drill_chart.fields}
            onchange={change('drill_chart')}
            onproblem={problem('drill_chart')}
          />
        </div>
      {/if}
      {#if $setup.pages.solder_mask_paste}
        <div hidden={$setup.page !== 'solder_mask_paste'}>
          <SolderMaskPaste
            fields={$setup.pages.solder_mask_paste.fields}
            onchange={change('solder_mask_paste')}
            onproblem={problem('solder_mask_paste')}
          />
        </div>
      {/if}
    </section>
  </div>
</Dialog>

<style>
  .setup {
    display: grid;
    grid-template-columns: 210px minmax(0, 1fr);
    gap: var(--sp-5);
    width: min(980px, 85vw);
    height: min(600px, 66vh);
  }
  nav,
  section {
    min-height: 0;
    overflow: auto;
  }
  nav {
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--line);
    padding-right: var(--sp-3);
  }
  nav .heading,
  nav button {
    flex: none;
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    padding-left: calc(var(--sp-3) + var(--depth) * var(--sp-5));
    text-align: left;
  }
  nav .heading {
    font-weight: 600;
  }
  nav button {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    border: 0;
    background: none;
    height: auto;
  }
  nav button[aria-current='page'] {
    background: var(--bg-hover);
  }
  nav small {
    color: var(--text-dim);
  }
  .question {
    margin-bottom: var(--sp-4);
    padding: var(--sp-4);
    background: var(--warn-soft);
    border: 1px solid var(--warn);
    border-radius: var(--radius-md);
  }
</style>
