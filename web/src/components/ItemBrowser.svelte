<!-- Ported from KiCad: pcbnew/widgets/pcb_net_inspector_panel.cpp (PCB_NET_INSPECTOR_PANEL::OnNetsListContextMenu: Rename Selected Net and Delete Selected Net) @ 97647cd -->
<!-- Deliberate differences: the lists are Leadframe's own. A net's menu has only the two entries, each for the one net pressed on, as "Rename Net…" and "Delete Net". -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { tick } from 'svelte';

  import { netMenu, type MenuEntry } from '../lib/actions';
  import type { NetInfo } from '../lib/api';
  import type { BoardStore, SearchResults } from '../lib/stores';
  import ContextMenu from './ContextMenu.svelte';
  import UnconnectedList from './UnconnectedList.svelte';

  let { store }: { store: BoardStore } = $props();
  const footprints = store.footprints;
  const nets = store.nets;
  const selection = store.selection;
  const highlight = store.highlight;
  const revision = store.revision;
  const hiddenNets = store.hiddenNets;
  const openNet = store.openNet;
  const tab = store.browserTab;
  const onlyUnconnected = store.onlyUnconnected;
  const browseRequest = store.browseRequest;

  const TABS = [
    { id: 'footprints', label: 'Footprints' },
    { id: 'nets', label: 'Nets' },
  ] as const;

  let query = $state('');
  let netsPanel = $state<HTMLElement>();
  const LIMIT = 300;

  const selected = $derived(new Set($selection));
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

  /** The Nets tab's nets: all, or those with missing connections. */
  const shownNets = $derived($onlyUnconnected ? $nets.filter((n) => n.unconnected > 0) : $nets);

  // The status bar asked for the missing connections: the search makes way for the Nets tab,
  // and the focus goes to the first net's list of missing connections.
  let seenRequest = $browseRequest;
  $effect(() => {
    if ($browseRequest === seenRequest) return;
    seenRequest = $browseRequest;
    query = '';
    results = null;
    void tick().then(() => netsPanel?.querySelector<HTMLElement>('[data-browse-target]')?.focus());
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
    tab.set(TABS[to].id);
    (e.currentTarget as HTMLElement).parentElement
      ?.querySelectorAll<HTMLElement>('[role="tab"]')[to]
      ?.focus();
  }

  /** Choosing a net lights it; choosing the lit net again turns it off. */
  function chooseNet(name: string) {
    store.setHighlight($highlight?.net === name ? null : { net: name });
  }

  /** A net's context menu, while it is open. */
  let menu = $state<{ entries: MenuEntry[]; x: number; y: number } | null>(null);

  function showMenu(e: MouseEvent, net: NetInfo) {
    e.preventDefault();
    // The keyboard's menu key gives no pointer: the menu opens at the row.
    const at = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const [x, y] = e.clientX || e.clientY ? [e.clientX, e.clientY] : [at.left, at.bottom];
    menu = { entries: netMenu(store, net), x, y };
  }

  function toggleOpen(name: string) {
    openNet.set($openNet === name ? null : name);
  }

  function clearSearch(e: KeyboardEvent) {
    if (e.key === 'Escape' && query) {
      e.stopPropagation();
      query = '';
    }
  }
</script>

{#snippet netRow(net: NetInfo, key: string, first = false)}
  {@const open = $openNet === net.name && net.unconnected > 0}
  {@const hidden = $hiddenNets.has(net.name)}
  <div class="net-row" class:selected={$highlight?.net === net.name}>
    {#if net.unconnected > 0}
      <button
        class="disclose"
        aria-expanded={open}
        aria-controls={open ? `${key}-missing` : undefined}
        aria-label="Missing connections"
        aria-describedby="{key}-name"
        title="List the missing connections"
        data-browse-target={first ? '' : undefined}
        onclick={() => toggleOpen(net.name)}>
        <svg viewBox="0 0 10 10" width="10" height="10" aria-hidden="true"><path d="M3 1.5 7 5 3 8.5z" /></svg>
      </button>
    {:else}
      <span class="disclose-gap"></span>
    {/if}
    <button
      class="net"
      aria-pressed={$highlight?.net === net.name}
      onclick={() => chooseNet(net.name)}
      oncontextmenu={(e) => showMenu(e, net)}>
      <span class="ref mono" id="{key}-name">{net.name}</span>
      <span class="value">{net.pads} pads</span>
      {#if net.unconnected > 0}<span class="missing mono">{net.unconnected} unconnected</span>{/if}
    </button>
    <button
      class="eye"
      class:off={hidden}
      aria-pressed={hidden}
      aria-label="Hide ratsnest lines"
      aria-describedby="{key}-name"
      title="Hide ratsnest lines"
      onclick={() => store.toggleNetHidden(net.name)}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
        <path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8 12.1 12.5 8 12.5 1.5 8 1.5 8z" />
        <circle cx="8" cy="8" r="2" />
        {#if hidden}<path d="M2.5 13.5 13.5 2.5" />{/if}
      </svg>
    </button>
  </div>
  {#if open}<UnconnectedList {store} {net} id="{key}-missing" />{/if}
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
        {#each results.nets.slice(0, LIMIT) as net, i (net.name)}
          <li>{@render netRow(net, `found-net-${i}`)}</li>
        {:else}
          <li class="empty">No net matches.</li>
        {/each}
      </ul>
      <h2>Items <span class="count mono">{results.items.length}{results.truncated ? '+' : ''}</span></h2>
      <ul>
        {#each results.items as item (item.id)}
          <li>
            <button
              class:selected={selected.has(item.id)}
              aria-current={selected.has(item.id) ? 'true' : undefined}
              onclick={() => store.select([item.id])}>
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
          aria-selected={$tab === t.id}
          aria-controls={$tab === t.id ? `panel-${t.id}` : undefined}
          tabindex={$tab === t.id ? 0 : -1}
          onclick={() => tab.set(t.id)}
          onkeydown={(e) => onTabKey(e, i)}>
          {t.label}
          <span class="count mono">{t.id === 'footprints' ? $footprints.length : $nets.length}</span>
        </button>
      {/each}
    </div>
    {#if $tab === 'footprints'}
      <div role="tabpanel" id="panel-footprints" aria-labelledby="tab-footprints" class="panel">
        <ul aria-label="Footprints">
          {#each sorted.slice(0, LIMIT) as fp (fp.id)}
            <li>
              <button
                class:selected={selected.has(fp.id)}
                aria-current={selected.has(fp.id) ? 'true' : undefined}
                onclick={() => store.select([fp.id])}>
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
      <div role="tabpanel" id="panel-nets" aria-labelledby="tab-nets" class="panel" bind:this={netsPanel}>
        {#if $onlyUnconnected}
          <div class="filter">
            <span>Nets with missing connections</span>
            <button class="quiet" onclick={() => onlyUnconnected.set(false)}>Show all nets</button>
          </div>
        {/if}
        <ul aria-label={$onlyUnconnected ? 'Nets with missing connections' : 'Nets'}>
          {#each shownNets.slice(0, LIMIT) as net, i (net.name)}
            <li>{@render netRow(net, `net-${i}`, i === 0)}</li>
          {:else}
            <li class="empty">{$onlyUnconnected ? 'No missing connections' : 'No nets on this board.'}</li>
          {/each}
          {#if shownNets.length > LIMIT}
            <li class="empty">{shownNets.length - LIMIT} more. Search to find them.</li>
          {/if}
        </ul>
      </div>
    {/if}
  {/if}
</section>

{#if menu}
  <ContextMenu {...menu} label="Net" onclose={() => (menu = null)} />
{/if}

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
  .filter {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-4);
    padding: var(--sp-2) var(--sp-3) var(--sp-2) var(--sp-5);
    border-bottom: 1px solid var(--line);
    color: var(--text-dim);
    font-size: var(--text-xs);
  }
  .net-row {
    display: flex;
    align-items: center;
  }
  .net-row:hover {
    background: var(--bg-hover);
  }
  .net-row.selected {
    background: var(--accent-soft);
    box-shadow: inset 2px 0 var(--accent);
  }
  .net-row button.net {
    flex: 1;
    min-width: 0;
    padding-left: 0;
  }
  .net-row button.net:hover {
    background: transparent;
  }
  li .net-row button.disclose,
  li .net-row button.eye {
    flex: none;
    width: 22px;
    padding: 0;
    justify-content: center;
    align-items: center;
    color: var(--text-faint);
  }
  li .net-row button.disclose {
    margin-left: var(--sp-2);
  }
  .disclose-gap {
    flex: none;
    width: 22px;
    margin-left: var(--sp-2);
  }
  .disclose svg {
    fill: currentColor;
    transition: transform 0.1s;
  }
  .disclose[aria-expanded='true'] svg {
    transform: rotate(90deg);
  }
  li .net-row button.eye {
    margin-right: var(--sp-3);
  }
  .eye svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.4;
  }
  li .net-row button.eye.off {
    color: var(--warn);
  }
  li .net-row button.disclose:hover,
  li .net-row button.eye:hover {
    color: var(--text);
  }
  .missing {
    flex: none;
    margin-left: auto;
    color: var(--warn);
  }
</style>
