<script lang="ts">
  import type { BoardStore, SearchResults } from '../lib/stores';

  let { store }: { store: BoardStore } = $props();
  const footprints = store.footprints;
  const nets = store.nets;
  const selection = store.selection;
  const highlight = store.highlight;
  const revision = store.revision;

  const TABS = [
    { id: 'footprints', label: 'Footprints' },
    { id: 'nets', label: 'Nets' },
  ] as const;
  type Tab = (typeof TABS)[number]['id'];

  let tab = $state<Tab>('footprints');
  let query = $state('');
  const LIMIT = 300;

  const sorted = $derived(
    [...$footprints].sort((a, b) => a.reference.localeCompare(b.reference, undefined, { numeric: true })),
  );
  // The search runs on the board as it is now: it follows a change of the board too.
  /** What the search found; null while the box is empty. */
  let results = $state<SearchResults | null>(null);
  const DEBOUNCE_MS = 150;

  // A search scans the board, so it waits for a pause in the typing; it runs again at each
  // revision, and when the footprint list is read again (a snapshot of another board).
  $effect(() => {
    void $revision;
    void $footprints;
    const q = query;
    if (!q.trim()) {
      results = null;
      return;
    }
    const timer = setTimeout(() => (results = store.search(q)), DEBOUNCE_MS);
    return () => clearTimeout(timer);
  });

  const status = $derived(
    results
      ? `${results.nets.length} ${results.nets.length === 1 ? 'net' : 'nets'}, ${results.items.length}${results.truncated ? '+' : ''} ${results.items.length === 1 ? 'item' : 'items'} found`
      : '',
  );

  function onTabKey(e: KeyboardEvent, i: number) {
    const to =
      e.key === 'ArrowRight' ? (i + 1) % TABS.length
      : e.key === 'ArrowLeft' ? (i + TABS.length - 1) % TABS.length
      : e.key === 'Home' ? 0
      : e.key === 'End' ? TABS.length - 1
      : -1;
    if (to < 0) return;
    e.preventDefault();
    tab = TABS[to].id;
    (e.currentTarget as HTMLElement).parentElement
      ?.querySelectorAll<HTMLElement>('[role="tab"]')[to]
      ?.focus();
  }

  /** Choosing a net lights it; choosing the lit net again turns it off. */
  function chooseNet(name: string) {
    store.setHighlight($highlight?.net === name ? null : { net: name });
  }

  function clearSearch(e: KeyboardEvent) {
    if (e.key === 'Escape' && query) {
      e.stopPropagation();
      query = '';
    }
  }
</script>

{#snippet netRow(name: string, count: string)}
  <button
    class:selected={$highlight?.net === name}
    aria-pressed={$highlight?.net === name}
    onclick={() => chooseNet(name)}>
    <span class="ref mono">{name}</span>
    <span class="value">{count}</span>
  </button>
{/snippet}

<section aria-label="Item browser">
  <div class="search">
    <input
      type="search"
      placeholder="Search references, values, nets, text"
      bind:value={query}
      onkeydown={clearSearch}
      aria-label="Search the board" />
  </div>

  <p class="sr-only" role="status">{status}</p>

  {#if results}
    <div class="results" role="region" aria-label="Search results">
      <h2>Nets <span class="count mono">{results.nets.length}</span></h2>
      <ul>
        {#each results.nets.slice(0, LIMIT) as net (net.name)}
          <li>{@render netRow(net.name, `${net.pads} pads`)}</li>
        {:else}
          <li class="empty">No net matches.</li>
        {/each}
      </ul>
      <h2>Items <span class="count mono">{results.items.length}{results.truncated ? '+' : ''}</span></h2>
      <ul>
        {#each results.items as item (item.id)}
          <li>
            <button
              class:selected={$selection === item.id}
              aria-current={$selection === item.id ? 'true' : undefined}
              onclick={() => store.select(item.id)}>
              <span class="ref mono">{item.title}</span>
              <span class="value">{item.note}</span>
            </button>
          </li>
        {:else}
          <li class="empty">No footprint or text matches.</li>
        {/each}
        {#if results.truncated}
          <li class="empty">More matches than shown. Search for more.</li>
        {/if}
      </ul>
    </div>
  {:else if query.trim()}
    <p class="empty">Searching…</p>
  {:else}
    <div role="tablist" aria-label="Browse by" class="tabs">
      {#each TABS as t, i (t.id)}
        <button
          role="tab"
          id="tab-{t.id}"
          aria-selected={tab === t.id}
          aria-controls={tab === t.id ? `panel-${t.id}` : undefined}
          tabindex={tab === t.id ? 0 : -1}
          onclick={() => (tab = t.id)}
          onkeydown={(e) => onTabKey(e, i)}>
          {t.label}
          <span class="count mono">{t.id === 'footprints' ? $footprints.length : $nets.length}</span>
        </button>
      {/each}
    </div>
    {#if tab === 'footprints'}
      <div role="tabpanel" id="panel-footprints" aria-labelledby="tab-footprints" class="panel">
        <ul aria-label="Footprints">
          {#each sorted.slice(0, LIMIT) as fp (fp.id)}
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
            <li class="empty">No footprints on this board.</li>
          {/each}
          {#if sorted.length > LIMIT}
            <li class="empty">{sorted.length - LIMIT} more. Search to find them.</li>
          {/if}
        </ul>
      </div>
    {:else}
      <div role="tabpanel" id="panel-nets" aria-labelledby="tab-nets" class="panel">
        <ul aria-label="Nets">
          {#each $nets.slice(0, LIMIT) as net (net.name)}
            <li>{@render netRow(net.name, `${net.pads} pads`)}</li>
          {:else}
            <li class="empty">No nets on this board.</li>
          {/each}
          {#if $nets.length > LIMIT}
            <li class="empty">{$nets.length - LIMIT} more. Search to find them.</li>
          {/if}
        </ul>
      </div>
    {/if}
  {/if}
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
    padding: var(--sp-3) var(--sp-5);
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
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .search {
    padding: var(--sp-3) var(--sp-4);
    border-bottom: 1px solid var(--line);
  }
  .search input {
    width: 100%;
  }
  .tabs {
    display: flex;
    border-bottom: 1px solid var(--line);
  }
  .tabs button {
    flex: 1;
    height: var(--row-h);
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--text-dim);
    font-weight: 600;
    box-shadow: inset 0 -2px transparent;
  }
  .tabs button[aria-selected='true'] {
    color: var(--text);
    box-shadow: inset 0 -2px var(--accent);
  }
  .panel,
  .results {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }
  .panel {
    display: flex;
    flex-direction: column;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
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
