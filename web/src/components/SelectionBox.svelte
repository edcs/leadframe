<!-- Ported from KiCad: common/preview_items/selection_area.cpp (SELECTION_AREA: the box a drag draws), pcbnew/tools/pcb_selection_tool.cpp (DragSelectionArea: left to right takes what is enclosed, right to left what is crossed) @ 97647cd
     Deliberate differences: the colours are Leadframe's own, and a crossing box is dashed as well, so the two tell apart without colour. -->
<script lang="ts">
  import type { BoardStore, ViewerLike } from '../lib/stores';

  let {
    store,
    viewer,
    width,
    height,
    dpr,
  }: { store: BoardStore; viewer: ViewerLike; width: number; height: number; dpr: number } = $props();

  const selectionBox = store.selectionBox;
  const redraw = store.redraw;

  // The corners are board points, so the box stays put on the board when the wheel zooms.
  const rect = $derived.by(() => {
    void $redraw;
    const box = $selectionBox;
    if (!box) return null;
    const a = viewer.to_screen(box.from.x, box.from.y);
    const b = viewer.to_screen(box.to.x, box.to.y);
    return {
      x: Math.min(a[0], b[0]) / dpr,
      y: Math.min(a[1], b[1]) / dpr,
      width: Math.abs(b[0] - a[0]) / dpr,
      height: Math.abs(b[1] - a[1]) / dpr,
      crossing: box.crossing,
    };
  });
</script>

{#if rect}
  <svg {width} {height} aria-hidden="true">
    <rect
      data-box={rect.crossing ? 'crossing' : 'window'}
      class:crossing={rect.crossing}
      x={rect.x}
      y={rect.y}
      width={rect.width}
      height={rect.height} />
  </svg>
{/if}

<style>
  svg {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  rect {
    fill: rgb(77 144 254 / 0.18);
    stroke: rgb(77 144 254);
    stroke-width: 1;
  }
  rect.crossing {
    fill: rgb(64 190 100 / 0.18);
    stroke: rgb(64 190 100);
    stroke-dasharray: 6 4;
  }
</style>
