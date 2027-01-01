<!-- Ported from KiCad: common/tool/action_menu.cpp (ACTION_MENU: an entry's name and its key, greyed or ticked) @ 97647cd -->
<!-- Deliberate differences: the look and the keys that move in it are Leadframe's own. There are no submenus, icons or letter accelerators. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { onMount } from 'svelte';

  import type { MenuEntry, MenuItem } from '../lib/actions';

  let {
    entries,
    label,
    x,
    y,
    onclose,
    onstep,
  }: {
    entries: MenuEntry[];
    label: string;
    /** Where the menu opens, in window pixels. */
    x: number;
    y: number;
    onclose: () => void;
    /** Left or Right was pressed: the menu bar moves to the next menu. */
    onstep?: (by: number) => void;
  } = $props();

  let menu = $state<HTMLDivElement>();
  let width = $state(0);
  let height = $state(0);
  let windowWidth = $state(0);
  let windowHeight = $state(0);

  const left = $derived(Math.max(0, Math.min(x, windowWidth - width)));
  const top = $derived(Math.max(0, Math.min(y, windowHeight - height)));

  function buttons(): HTMLButtonElement[] {
    return [...(menu?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])];
  }

  onMount(() => {
    const before = document.activeElement;
    buttons()[0]?.focus();
    return () => {
      // The focus goes back, unless it has already moved elsewhere.
      if (before instanceof HTMLElement && before.isConnected && menu?.contains(document.activeElement)) {
        before.focus();
      }
    };
  });

  function choose(item: MenuItem) {
    onclose();
    item.run();
  }

  function onkeydown(e: KeyboardEvent) {
    // The browser's and the app's Ctrl keys work with a menu open, which they close.
    if (e.ctrlKey || e.metaKey) {
      onclose();
      return;
    }
    // Every other key stays with the menu, so none edits the board behind it.
    e.stopPropagation();
    const all = buttons();
    const at = all.indexOf(document.activeElement as HTMLButtonElement);
    const to = (i: number) => all[(i + all.length) % all.length]?.focus();
    if (e.key === 'Escape' || e.key === 'Tab') onclose();
    else if (e.key === 'ArrowDown') to(at + 1);
    else if (e.key === 'ArrowUp') to(at - 1);
    else if (e.key === 'Home') to(0);
    else if (e.key === 'End') to(-1);
    else if (e.key === 'ArrowLeft') onstep?.(-1);
    else if (e.key === 'ArrowRight') onstep?.(1);
    else return;
    e.preventDefault();
  }

  /** A press outside the menu closes it; a left press on the board does only that, as with the
   * pick list. The menu bar's own buttons switch it themselves. */
  function onwindowpointerdown(e: PointerEvent) {
    const target = e.target as Element;
    if (menu?.contains(target) || target.closest?.('[data-menubar]')) return;
    if (target instanceof HTMLCanvasElement && e.button === 0) e.stopPropagation();
    onclose();
  }
</script>

<svelte:window
  onpointerdowncapture={onwindowpointerdown}
  onblur={onclose}
  bind:innerWidth={windowWidth}
  bind:innerHeight={windowHeight}
/>

<div
  class="menu"
  role="menu"
  aria-label={label}
  tabindex="-1"
  style:left="{left}px"
  style:top="{top}px"
  bind:this={menu}
  bind:offsetWidth={width}
  bind:offsetHeight={height}
  {onkeydown}
  oncontextmenu={(e) => e.preventDefault()}
>
  {#each entries as item, i (i)}
    {#if item === 'separator'}
      <hr />
    {:else}
      <button
        role={item.checked === undefined ? 'menuitem' : 'menuitemcheckbox'}
        aria-checked={item.checked}
        tabindex="-1"
        disabled={!item.enabled}
        onclick={() => choose(item)}
        onpointerenter={(e) => e.currentTarget.focus()}
      >
        <span class="tick" aria-hidden="true">{item.checked ? '✓' : ''}</span>
        <span class="label">{item.label}</span>
        {#if item.key}<kbd aria-hidden="true">{item.key}</kbd>{/if}
      </button>
    {/if}
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 20;
    display: flex;
    flex-direction: column;
    min-width: 200px;
    max-height: 100%;
    overflow-y: auto;
    padding: var(--sp-2) 0;
    background: var(--bg-raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow);
  }
  button {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--sp-3);
    height: var(--row-h);
    padding: 0 var(--sp-5) 0 var(--sp-3);
    border: 0;
    border-radius: 0;
    background: transparent;
    text-align: left;
    white-space: nowrap;
  }
  button:focus,
  button:hover:not(:disabled) {
    background: var(--bg-hover);
  }
  button:disabled {
    color: var(--text-faint);
    cursor: default;
  }
  .tick {
    width: 1em;
  }
  .label {
    flex: 1;
  }
  kbd {
    margin-left: var(--sp-5);
  }
  hr {
    width: 100%;
    margin: var(--sp-2) 0;
    border: 0;
    border-top: 1px solid var(--line);
  }
</style>
