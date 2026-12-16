<script lang="ts">
  import type { BoardStore } from '../lib/stores';

  let { store }: { store: BoardStore } = $props();
  const footprints = store.footprints;
  const selection = store.selection;
  let filter = $state('');
  const LIMIT = 300;

  const shown = $derived.by(() => {
    const q = filter.trim().toLowerCase();
    const all = q
      ? $footprints.filter((f) => f.reference.toLowerCase().includes(q) || f.value.toLowerCase().includes(q))
      : $footprints;
    return [...all].sort((a, b) => a.reference.localeCompare(b.reference, undefined, { numeric: true }));
  });
</script>

<section aria-label="Footprints">
  <h2>
    Footprints <span class="count mono">{$footprints.length}</span>
  </h2>
  <div class="filter">
    <input type="search" placeholder="Filter by reference or value" bind:value={filter} aria-label="Filter footprints" />
  </div>
  <ul>
    {#each shown.slice(0, LIMIT) as fp (fp.id)}
      <li>
        <button
          class:selected={$selection === fp.id}
          aria-current={$selection === fp.id ? 'true' : undefined}
          onclick={() => store.select(fp.id)}>
          <span class="ref mono">{fp.reference || '(none)'}</span>
          <span class="value">{fp.value}</span>
        </button>
      </li>
    {:else}
      <li class="empty">{$footprints.length ? 'No footprint matches.' : 'No footprints on this board.'}</li>
    {/each}
    {#if shown.length > LIMIT}
      <li class="empty">{shown.length - LIMIT} more. Filter to find them.</li>
    {/if}
  </ul>
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
  }
  h2 {
    margin: 0;
    padding: var(--sp-4) var(--sp-5);
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-dim);
    border-bottom: 1px solid var(--line);
  }
  .count {
    margin-left: var(--sp-2);
    color: var(--text-faint);
    font-weight: 400;
  }
  .filter {
    padding: var(--sp-3) var(--sp-4);
    border-bottom: 1px solid var(--line);
  }
  .filter input {
    width: 100%;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    flex: 1;
  }
  li button {
    display: flex;
    width: 100%;
    height: var(--row-h);
    gap: var(--sp-4);
    padding: 0 var(--sp-5);
    border: 0;
    border-radius: 0;
    background: transparent;
    text-align: left;
  }
  li button:hover {
    background: var(--bg-hover);
  }
  li button.selected {
    background: var(--accent-soft);
    box-shadow: inset 2px 0 var(--accent);
  }
  .ref {
    flex: none;
    min-width: 52px;
  }
  .value {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-dim);
  }
  .empty {
    padding: var(--sp-4) var(--sp-5);
    color: var(--text-faint);
  }
</style>
