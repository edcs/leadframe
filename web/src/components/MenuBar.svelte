<!-- Ported from KiCad: pcbnew/menubar_pcb_editor.cpp (PCB_EDIT_FRAME::doReCreateMenuBar: the menus and their order) @ 97647cd -->
<!-- Deliberate differences: only the entries that work here, so no Route or Inspect menu yet, and no submenus. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import {
    editMenu,
    fileMenu,
    placeMenu,
    preferencesMenu,
    toolsMenu,
    viewMenu,
    type MenuEntry,
  } from '../lib/actions';
  import { isMac } from '../lib/selection';
  import type { BoardStore } from '../lib/stores';
  import ContextMenu from './ContextMenu.svelte';

  let { store }: { store: BoardStore } = $props();

  const MENUS = [
    { name: 'File', entries: fileMenu },
    { name: 'Edit', entries: editMenu },
    { name: 'View', entries: viewMenu },
    { name: 'Place', entries: placeMenu },
    { name: 'Tools', entries: toolsMenu },
    { name: 'Preferences', entries: preferencesMenu },
  ];

  let bar: HTMLDivElement;
  /** The open menu, with its entries as they were when it opened. */
  let open = $state<{ index: number; entries: MenuEntry[]; x: number; y: number } | null>(null);

  function show(index: number) {
    const i = (index + MENUS.length) % MENUS.length;
    const at = bar.querySelectorAll('button')[i].getBoundingClientRect();
    open = { index: i, entries: MENUS[i].entries(store, isMac()), x: at.left, y: at.bottom };
  }
</script>

<div class="bar" role="menubar" aria-label="Menu" bind:this={bar} data-menubar>
  {#each MENUS as m, i (m.name)}
    <button
      class="quiet"
      role="menuitem"
      aria-haspopup="menu"
      aria-expanded={open?.index === i}
      onclick={() => (open?.index === i ? (open = null) : show(i))}
      onpointerenter={() => open && open.index !== i && show(i)}
      onkeydown={(e) => {
        if (e.key !== 'ArrowDown') return;
        e.preventDefault();
        show(i);
      }}
    >
      {m.name}
    </button>
  {/each}
</div>

{#if open}
  {#key open.index}
    <ContextMenu
      entries={open.entries}
      label={MENUS[open.index].name}
      x={open.x}
      y={open.y}
      onclose={() => (open = null)}
      onstep={(by) => open && show(open.index + by)}
    />
  {/key}
{/if}

<style>
  .bar {
    display: flex;
  }
  button[aria-expanded='true'] {
    background: var(--bg-hover);
  }
</style>
