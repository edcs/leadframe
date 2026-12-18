<script lang="ts">
  import { unconnectedLabel } from '../lib/ratsnest';
  import type { BoardStore } from '../lib/stores';

  let { store, net, id }: { store: BoardStore; net: string; id: string } = $props();
  const revision = store.revision;

  /** The most connections listed for one net. */
  const LIMIT = 300;

  // Read again at each revision, as the board changes.
  const items = $derived.by(() => {
    void $revision;
    return store.unconnectedOf(net);
  });
</script>

<ul {id} class="unconnected" aria-label="Missing connections of {net}">
  {#each items.slice(0, LIMIT) as item, i (i)}
    <li>
      <button onclick={() => store.goToUnconnected(item)} title="Show both ends and highlight the net">
        <span class="mono">{unconnectedLabel(item)}</span>
      </button>
    </li>
  {:else}
    <li class="empty">No missing connections.</li>
  {/each}
  {#if items.length > LIMIT}
    <li class="empty">{items.length - LIMIT} more.</li>
  {/if}
</ul>

<style>
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li button {
    display: flex;
    align-items: center;
    width: 100%;
    height: var(--row-h);
    padding: 0 var(--sp-5) 0 calc(var(--sp-5) + 22px);
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--text-dim);
    text-align: left;
  }
  li button:hover {
    background: var(--bg-hover);
    color: var(--text);
  }
  li button span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .empty {
    padding: var(--sp-3) var(--sp-5) var(--sp-3) calc(var(--sp-5) + 22px);
    color: var(--text-faint);
  }
</style>
