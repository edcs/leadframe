<script lang="ts">
  import { derived } from 'svelte/store';

  import type { BoardStore } from '../lib/stores';
  import { NET_LAYERS } from '../lib/view';

  let { store }: { store: BoardStore } = $props();
  // The net-name layers are among the view options.
  const names = new Set<string>(Object.values(NET_LAYERS));
  const layers = derived(store.layers, (all) => all.filter((l) => !names.has(l.name)));
</script>

<section aria-label="Layers">
  <h2>Layers</h2>
  <ul>
    {#each $layers as layer (layer.name)}
      <li>
        <label>
          <input
            type="checkbox"
            checked={layer.visible}
            style:--swatch={layer.color}
            onchange={(e) => store.setLayerVisible(layer.name, e.currentTarget.checked)}
          />
          <span class="name" class:off={!layer.visible}>{layer.name}</span>
        </label>
      </li>
    {:else}
      <li class="empty">No board loaded.</li>
    {/each}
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
  ul {
    list-style: none;
    margin: 0;
    padding: var(--sp-2) 0;
    overflow-y: auto;
  }
  li label {
    display: flex;
    align-items: center;
    gap: var(--sp-4);
    height: var(--row-h);
    padding: 0 var(--sp-5);
    cursor: pointer;
  }
  li label:hover {
    background: var(--bg-hover);
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }
  .name.off {
    color: var(--text-faint);
  }
  input {
    appearance: none;
    flex: none;
    width: 12px;
    height: 12px;
    margin: 0;
    border: 1.5px solid var(--swatch);
    border-radius: var(--radius-sm);
    background: var(--swatch);
    cursor: pointer;
  }
  input:not(:checked) {
    background: transparent;
  }
  .empty {
    padding: var(--sp-4) var(--sp-5);
    color: var(--text-faint);
  }
</style>
