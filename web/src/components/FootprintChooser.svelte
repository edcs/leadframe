<!-- Ported from KiCad: pcbnew/footprint_chooser_frame.cpp (FOOTPRINT_CHOOSER_FRAME), pcbnew/widgets/panel_footprint_chooser.cpp (PANEL_FOOTPRINT_CHOOSER: the tree, preview and details, OnChar's Esc, a footprint selected and chosen), common/widgets/lib_tree.cpp (LIB_TREE: the keys in the search box), common/widgets/footprint_preview_widget.cpp (its status texts), pcbnew/generate_footprint_info.cpp (GenerateFootprintInfo: the details) @ 97647cd -->
<!-- Deliberate differences: the dialog and its panes have fixed sizes. Its title has no count of items. There is no 3D view and no pin count or footprint filter. The details also give the pad count, and have no Documentation link from a Datasheet field. What can't be read is said under the list, where KiCad shows an error box. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script module lang="ts">
  import { FootprintPreview } from '../lib/wasm/lf_wasm.js';

  const WIDTH = 360;
  const HEIGHT = 300;

  // One canvas and one renderer for the page: a browser keeps only so many WebGL contexts, and
  // drops the oldest, the board's, when a new one is one too many.
  let shared: { canvas: HTMLCanvasElement; preview: Promise<FootprintPreview> } | null = null;

  function sharedPreview() {
    if (!shared) {
      const canvas = document.createElement('canvas');
      const ratio = window.devicePixelRatio || 1;
      canvas.width = Math.round(WIDTH * ratio);
      canvas.height = Math.round(HEIGHT * ratio);
      canvas.style.width = `${WIDTH}px`;
      canvas.style.height = `${HEIGHT}px`;
      canvas.setAttribute('aria-label', 'Footprint preview');
      shared = { canvas, preview: FootprintPreview.new(canvas) };
    }
    return shared;
  }
</script>

<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { get } from 'svelte/store';

  import type { LibraryFootprint } from '../lib/api';
  import { ChooserTree, documentationUrl, splitLibId, type Row } from '../lib/chooser';
  import type { BoardStore } from '../lib/stores';
  import Dialog from './Dialog.svelte';

  let { store }: { store: BoardStore } = $props();

  const tree = new ChooserTree(
    (fields) => untrack(() => store).ask(fields),
    untrack(() => store.dialogMemory.lastFootprint ?? null),
  );
  const view = tree.state;
  const key = untrack(() => get(store.dialog)?.key);
  const open = () => get(store.dialog)?.key === key;

  let query = $state('');
  let list = $state<HTMLUListElement>();
  let pane = $state<HTMLDivElement>();
  let detail = $state<LibraryFootprint | null>(null);
  /** What the preview says in place of a footprint. */
  let status = $state('No footprint selected');
  let preview: FootprintPreview | null = null;

  const selected = $derived($view.rows.find((r) => r.key === $view.selected));
  const libId = $derived(selected?.kind === 'item' ? selected.libId : null);
  const url = $derived(detail ? documentationUrl(detail.description) : null);

  const read = (id: string) => {
    const [library, name] = splitLibId(id);
    const answer = store.ask({ command: 'get_library_footprint', library, name });
    return answer as unknown as Promise<LibraryFootprint>;
  };

  function draw() {
    if (!preview) return;
    try {
      if (detail) preview.show(detail.sexpr);
      else preview.clear();
    } catch (e) {
      status = String(e);
      preview.clear();
    }
  }

  // The footprint selected is read one at a time: holding an arrow key reads only where it
  // ends up.
  let reading = false;
  async function show() {
    if (reading) return;
    reading = true;
    let shown: string | null | undefined;
    while (shown !== libId && open()) {
      shown = libId;
      let next: LibraryFootprint | null = null;
      let said = 'No footprint selected';
      if (shown !== null) {
        try {
          next = await read(shown);
          said = '';
        } catch {
          said = 'Footprint not found.';
        }
      }
      if (shown !== libId) continue;
      detail = next;
      status = said;
      draw();
    }
    reading = false;
  }

  $effect(() => {
    void libId;
    void untrack(show);
  });

  $effect(() => {
    if ($view.selected === null) return;
    void tick().then(() => {
      const row = list?.querySelector<HTMLElement>('[aria-selected="true"]');
      // A search shows the match's library above it.
      (row?.previousElementSibling as HTMLElement | null)?.scrollIntoView({ block: 'nearest' });
      row?.scrollIntoView({ block: 'nearest' });
    });
  });

  onMount(() => {
    void tree.load();
    const { canvas, preview: made } = sharedPreview();
    pane?.prepend(canvas);
    made.then(
      (p) => {
        if (!open()) return;
        preview = p;
        draw();
      },
      (e) => (status = `The preview can't start: ${e}`),
    );
    return () => {
      tree.dispose();
      canvas.remove();
    };
  });

  let choosing = false;
  /** Closes the chooser and puts the footprint under the pointer. */
  async function choose(id: string) {
    if (choosing) return;
    choosing = true;
    try {
      const footprint = detail?.lib_id === id ? detail : await read(id);
      if (!open()) return;
      store.dialogMemory.lastFootprint = id;
      const [library, name] = splitLibId(id);
      store.closeDialog();
      store.mover?.startPlacing({ library, name, sexpr: footprint.sexpr });
    } catch (e) {
      store.dialogError(e instanceof Error ? e.message : String(e));
    } finally {
      choosing = false;
    }
  }

  /** OK: with no footprint selected the chooser just closes, as KiCad's does. */
  function ok() {
    void tree.flush().then(() => {
      const id = tree.chosen();
      if (id !== null) void choose(id);
      else if (open()) store.closeDialog();
    });
  }

  function search(text: string) {
    query = text;
    tree.setQuery(text);
  }

  function keydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    // The first Esc clears the search, and the next closes.
    if (e.key === 'Escape' && query !== '') search('');
    else if (e.key === 'ArrowUp') tree.move(-1);
    else if (e.key === 'ArrowDown') tree.move(1);
    else if (e.key === 'Enter') void tree.enter().then((id) => (id === null ? undefined : choose(id)));
    else if (e.code === 'NumpadAdd' || e.code === 'NumpadSubtract') {
      const library = tree.selectedLibrary();
      if (library !== null) void tree.toggle(library, e.code === 'NumpadAdd');
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }

  function activate(row: Row) {
    if (row.kind === 'library') void tree.toggle(row.name);
    else void choose(row.libId);
  }
</script>

<Dialog title="Footprint Chooser" open error={$view.error} onok={ok} oncancel={() => store.closeDialog()}>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="chooser" onkeydown={keydown}>
    <div class="find">
      <input
        type="text"
        aria-label="Search footprints"
        placeholder="Filter"
        spellcheck="false"
        autocomplete="off"
        data-initial
        value={query}
        oninput={(e) => search(e.currentTarget.value)}
      />
      <ul role="tree" aria-label="Footprint libraries" bind:this={list}>
        {#each $view.rows as row (row.key)}
          <!-- The search box has the keys. -->
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_interactive_supports_focus -->
          <li
            role="treeitem"
            class={row.kind}
            class:broken={row.kind === 'library' && row.error !== undefined}
            aria-selected={row.key === $view.selected}
            aria-level={row.kind === 'library' ? 1 : 2}
            aria-expanded={row.kind === 'library' && !row.error ? row.expanded : undefined}
            data-lib-id={row.kind === 'item' ? row.libId : undefined}
            title={row.kind === 'library' ? (row.error ?? row.description) : row.description}
            onmousedown={(e) => e.preventDefault()}
            onclick={() => tree.select(row.key)}
            ondblclick={() => activate(row)}
          >
            {#if row.kind === 'library'}
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <span
                class="twist"
                aria-hidden="true"
                onclick={(e) => {
                  e.stopPropagation();
                  if (!row.error) void tree.toggle(row.name);
                }}
                ondblclick={(e) => e.stopPropagation()}
              >{row.error ? '!' : row.expanded ? '▾' : '▸'}</span>
            {/if}
            <span class="name">{row.name}</span>
            <span class="about">{row.kind === 'library' ? (row.error ?? row.description) : row.description}</span>
          </li>
        {/each}
      </ul>
      {#if $view.note}<p class="note" role="status">{$view.note}</p>{/if}
    </div>
    <div class="preview" bind:this={pane}>
      {#if status}<p class="status">{status}</p>{/if}
    </div>
    <div class="details" aria-label="Footprint details" role="region">
      {#if detail}
        <b>{splitLibId(detail.lib_id)[1]}</b>
        <p>{detail.description}</p>
        <dl>
          <dt>Keywords</dt>
          <dd>{detail.keywords}</dd>
          <dt>Pads</dt>
          <dd>{detail.pad_count}</dd>
          {#if url}
            <dt>Documentation</dt>
            <dd><a href={url} target="_blank" rel="noreferrer">{url}</a></dd>
          {/if}
        </dl>
      {:else if selected?.kind === 'library'}
        <b>{selected.name}</b>
        <p>{selected.error ?? selected.description}</p>
      {/if}
    </div>
  </div>
</Dialog>

<style>
  .chooser {
    display: grid;
    grid-template-columns: 420px 360px;
    grid-template-rows: 300px 132px;
    gap: var(--sp-4);
  }
  .find {
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
    min-height: 0;
  }
  ul {
    flex: 1;
    min-height: 0;
    overflow: auto;
    margin: 0;
    padding: 0;
    list-style: none;
    background: var(--bg-input);
    border: 1px solid var(--line);
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    height: var(--row-h);
    padding: 0 var(--sp-3);
    white-space: nowrap;
    cursor: default;
    user-select: none;
  }
  li.item {
    padding-left: var(--sp-6);
  }
  li[aria-selected='true'] {
    background: var(--accent-soft);
  }
  .twist {
    width: 10px;
    color: var(--text-dim);
  }
  .about {
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-faint);
    font-size: var(--text-xs);
  }
  .broken .about,
  .broken .twist {
    color: var(--warn);
  }
  .note {
    margin: 0;
    color: var(--text-dim);
  }
  .preview {
    position: relative;
    background: var(--canvas-bg);
    overflow: hidden;
  }
  .preview :global(canvas) {
    display: block;
  }
  .status {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    margin: 0;
    color: #9aa8be;
  }
  .details {
    grid-column: 1 / -1;
    overflow: auto;
    border: 1px solid var(--line);
    padding: var(--sp-3) var(--sp-4);
    user-select: text;
  }
  .details p {
    margin: var(--sp-2) 0;
  }
  dl {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: var(--sp-1) var(--sp-5);
    margin: 0;
  }
  dt {
    font-weight: 600;
  }
  dd {
    margin: 0;
  }
</style>
