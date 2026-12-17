<script lang="ts">
  import { tick } from 'svelte';

  import { hitTitle, menuKey } from '../lib/selection';
  import type { BoardStore } from '../lib/stores';

  let {
    store,
    dpr,
    width,
    height,
  }: { store: BoardStore; dpr: number; width: number; height: number } = $props();

  const choices = store.pickChoices;
  const at = store.pickAt;
  const hasMore = store.pickHasMore;
  const notes = store.pickNotes;

  let menu = $state<HTMLDivElement>();
  let index = $state(0);
  let menuWidth = $state(0);
  let menuHeight = $state(0);
  /** Where the focus was before the list opened, to give it back. */
  let before: HTMLElement | null = null;

  /** The entries: each choice, then Show more choices when there are more. */
  const count = $derived(($choices?.length ?? 0) + ($hasMore ? 1 : 0));

  // Kept inside the board view, below and right of the click where there is room.
  const left = $derived($at ? Math.max(4, Math.min($at.x / dpr + 2, width - menuWidth - 4)) : 0);
  const top = $derived($at ? Math.max(4, Math.min($at.y / dpr + 2, height - menuHeight - 4)) : 0);

  // The list takes the focus when it opens, so the keyboard works in it at once.
  let open = false;
  $effect(() => {
    const list = $choices;
    if (list && !open) {
      open = true;
      before = document.activeElement as HTMLElement | null;
      void tick().then(() => focusEntry(0));
    } else if (!list && open) {
      open = false;
      if (before?.isConnected) before.focus();
      before = null;
    }
  });

  function focusEntry(i: number) {
    index = i;
    menu?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')[i]?.focus();
    store.previewChoice($choices?.[i]?.id ?? null);
  }

  function activate(i: number) {
    const list = $choices;
    if (!list) return;
    if (i < list.length) {
      store.choose(list[i].id);
    } else {
      store.showMoreChoices();
      void tick().then(() => focusEntry(list.length));
    }
  }

  function onkeydown(e: KeyboardEvent) {
    // Every key stays with the list, so Esc doesn't also clear the selection.
    e.stopPropagation();
    if (e.key === 'Tab') {
      e.preventDefault();
      return;
    }
    if (e.key.toLowerCase() === 'm' && $hasMore) {
      e.preventDefault();
      activate(count - 1);
      return;
    }
    const action = menuKey(e.key, index, count);
    if (!action) return;
    e.preventDefault();
    if (action.kind === 'move') focusEntry(action.index);
    else if (action.kind === 'choose') activate(action.index);
    else store.closeChoices();
  }

  /** A press outside the list closes it, as outside a menu. The board's own press does this
   * itself, so the click there doesn't also select. */
  function onwindowpointerdown(e: PointerEvent) {
    if (!$choices || !menu) return;
    if (!menu.contains(e.target as Node) && !(e.target instanceof HTMLCanvasElement)) {
      store.closeChoices();
    }
  }
</script>

<svelte:window onpointerdown={onwindowpointerdown} />

{#if $choices && $at}
  <div
    class="menu"
    role="menu"
    aria-label="Choose the item to select"
    tabindex="-1"
    style:left="{left}px"
    style:top="{top}px"
    bind:this={menu}
    bind:offsetWidth={menuWidth}
    bind:offsetHeight={menuHeight}
    {onkeydown}
  >
    {#each $choices as choice, i (choice.id)}
      <button
        role="menuitem"
        tabindex={i === index ? 0 : -1}
        class:current={i === index}
        onclick={() => activate(i)}
        onpointerenter={() => focusEntry(i)}
      >
        <span class="text">
          <span class="title">{hitTitle(choice)}</span>
          {#if $notes[i]}<span class="note">{$notes[i]}</span>{/if}
        </span>
        {#if i < 9}<kbd aria-hidden="true">{i + 1}</kbd>{/if}
      </button>
    {/each}
    {#if $hasMore}
      <div class="sep" role="separator"></div>
      <button
        role="menuitem"
        tabindex={index === $choices.length ? 0 : -1}
        class:current={index === $choices.length}
        onclick={() => activate($choices.length)}
        onpointerenter={() => focusEntry($choices.length)}
      >
        <span class="text"><span class="title">Show more choices…</span></span>
        <kbd aria-hidden="true">M</kbd>
      </button>
    {/if}
  </div>
{/if}

<style>
  .menu {
    position: absolute;
    z-index: 5;
    min-width: 200px;
    max-width: 360px;
    max-height: calc(100% - 8px);
    overflow-y: auto;
    padding: var(--sp-2) 0;
    background: var(--bg-raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow);
  }
  button {
    display: flex;
    align-items: center;
    gap: var(--sp-4);
    width: 100%;
    min-height: 28px;
    padding: var(--sp-2) var(--sp-4);
    border: 0;
    border-radius: 0;
    background: transparent;
    text-align: left;
  }
  button.current {
    background: var(--bg-hover);
  }
  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }
  .title,
  .note {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .note {
    color: var(--text-dim);
    font-size: var(--text-xs);
  }
  .sep {
    height: 1px;
    margin: var(--sp-2) 0;
    background: var(--line);
  }
</style>
