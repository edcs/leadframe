<script lang="ts">
  import type { BoardStore } from '../lib/stores';

  let { store }: { store: BoardStore } = $props();
  const footprints = store.footprints;
  const selection = store.selection;
  const selectedAt = store.selectedAt;

  const fp = $derived($footprints.find((f) => f.id === $selection) ?? null);
  const fmt = (v: number) => v.toFixed(3);
</script>

<section aria-label="Properties">
  <h2>Properties</h2>
  {#if fp}
    <dl>
      <dt>Reference</dt>
      <dd class="mono">{fp.reference}</dd>
      <dt>Value</dt>
      <dd>{fp.value}</dd>
      <dt>Layer</dt>
      <dd class="mono">{fp.layer}</dd>
      <dt>X</dt>
      <dd class="mono">{fmt($selectedAt?.x ?? fp.x)} mm</dd>
      <dt>Y</dt>
      <dd class="mono">{fmt($selectedAt?.y ?? fp.y)} mm</dd>
      <dt>Angle</dt>
      <dd class="mono">{fp.angle.toFixed(1)}&deg;</dd>
      <dt>Pads</dt>
      <dd class="mono">{fp.pad_count}</dd>
    </dl>
    <div class="actions">
      <button onclick={() => store.rotateSelected()}>Rotate 90&deg; <kbd>R</kbd></button>
    </div>
  {:else}
    <p>Select a footprint on the board or in the list. Drag it to move it.</p>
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
  dl {
    display: grid;
    grid-template-columns: 72px 1fr;
    margin: 0;
    padding: var(--sp-3) var(--sp-5);
    row-gap: var(--sp-2);
  }
  dt {
    color: var(--text-dim);
  }
  dd {
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .actions {
    padding: var(--sp-3) var(--sp-5) var(--sp-5);
  }
  p {
    margin: 0;
    padding: var(--sp-4) var(--sp-5);
    color: var(--text-faint);
  }
</style>
