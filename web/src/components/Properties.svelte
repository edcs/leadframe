<!-- Ported from KiCad: common/widgets/properties_panel.cpp (PROPERTIES_PANEL::rebuildProperties: the caption, the groups and their rows) @ 97647cd -->
<!-- Deliberate differences: those of lib/panel.ts and PanelValue.svelte. The caption names the one item by its kind and name, and gives several the length of their tracks. A group can't be folded. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { rotateCcw } from '../lib/actions';
  import { isPage } from '../lib/frame';
  import { selectionNote, itemTitle } from '../lib/selection';
  import type { BoardStore } from '../lib/stores';
  import PanelValue from './PanelValue.svelte';

  let { store }: { store: BoardStore } = $props();
  const detail = store.detail;
  const footprints = store.footprints;
  const selectedAt = store.selectedAt;
  const frame = store.frame;
  const summary = store.selectionSummary;

  const selection = store.selection;
  const panel = store.panel;

  // A dragged footprint shows where it is drawn until the move lands; the preview is in page
  // millimetres, so only in the page frame.
  const groups = $derived.by(() => {
    const at = $detail?.kind === 'footprint' && isPage($frame) ? $selectedAt : null;
    if (!at) return $panel;
    const moved: Record<string, number> = { 'Position X': at.x, 'Position Y': at.y };
    return $panel.map((group) => ({
      ...group,
      rows: group.rows.map((row) =>
        row.name in moved ? { ...row, value: String(Number(moved[row.name].toFixed(4))) } : row,
      ),
    }));
  });
  const title = $derived($detail ? itemTitle($detail, $footprints) : '');
  /** The footprint that moves and turns with the selection: itself, or its owner. */
  const footprint = $derived.by(() => {
    const d = $detail;
    if (!d) return null;
    const id = d.kind === 'footprint' ? d.id : d.owner;
    return $footprints.find((f) => f.id === id) ?? null;
  });
</script>

<section aria-label="Properties">
  <h2>Properties</h2>
  {#if $summary}
    <h3 data-selection>{selectionNote($summary)}</h3>
  {:else if $detail}
    <h3>{title}</h3>
  {/if}
  {#if $selection.length > 0}
    <div class="scroll">
      {#each groups as group (group.name)}
        <h4>{group.name}</h4>
        <dl>
          {#each group.rows as row (row.name)}
            <dt>{row.name}</dt>
            <dd data-property={row.name}><PanelValue {store} {row} ids={$selection} /></dd>
          {/each}
        </dl>
      {/each}
    </div>
    {#if footprint}
      <div class="actions">
        <button onclick={() => rotateCcw(store)}>
          Rotate {$detail?.kind === 'footprint' ? '' : `${footprint.reference} `}90&deg; <kbd>R</kbd>
        </button>
      </div>
    {/if}
  {:else}
    <p>
      Select an item on the board, or one in the browser. Where items overlap, choose one
      from the list that opens. Shift-click adds, and a drag from empty board selects with a
      box. Drag a footprint, or one of its pads, to move it.
    </p>
  {/if}
</section>

<style>
  h2 {
    margin: 0;
    padding: var(--sp-4) var(--sp-5);
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-dim);
    border-bottom: 1px solid var(--line);
  }
  h3 {
    margin: 0;
    padding: var(--sp-3) var(--sp-5) 0;
    font-size: var(--text-md);
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  h4 {
    margin: 0;
    padding: var(--sp-3) var(--sp-5) 0;
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-dim);
  }
  .scroll {
    max-height: 40vh;
    overflow-y: auto;
  }
  dl {
    display: grid;
    grid-template-columns: minmax(0, 11fr) minmax(0, 14fr);
    column-gap: var(--sp-4);
    margin: 0;
    padding: var(--sp-3) var(--sp-5);
    row-gap: var(--sp-2);
  }
  dt {
    color: var(--text-dim);
    overflow-wrap: anywhere;
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .actions {
    padding: var(--sp-3) var(--sp-5) var(--sp-5);
  }
  p {
    margin: 0;
    padding: var(--sp-4) var(--sp-5);
    color: var(--text-faint);
  }
  h3[data-selection] {
    padding-bottom: var(--sp-4);
  }
</style>
