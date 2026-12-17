<script lang="ts">
  import type { BoardStore, ViewerLike } from '../lib/stores';

  let {
    store,
    viewer,
    width,
    height,
    dpr,
  }: { store: BoardStore; viewer: ViewerLike; width: number; height: number; dpr: number } = $props();

  const selectedAt = store.selectedAt;
  const redraw = store.redraw;

  // The redraw counter changes with the camera, so the marker follows pan and zoom.
  const marker = $derived.by(() => {
    void $redraw;
    const at = $selectedAt;
    if (!at) return null;
    const p = viewer.to_screen(at.x, at.y);
    return { x: p[0] / dpr, y: p[1] / dpr };
  });
</script>

{#if marker}
  <svg {width} {height} aria-hidden="true">
    <g transform="translate({marker.x} {marker.y})">
      <g class="halo"><circle r="12" /><path d="M-24 0H-9M9 0H24M0 -24V-9M0 9V24" /></g>
      <g class="ring"><circle r="12" /><path d="M-24 0H-9M9 0H24M0 -24V-9M0 9V24" /></g>
    </g>
  </svg>
{/if}

<style>
  svg {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  g :global(circle),
  g :global(path) {
    fill: none;
  }
  .halo {
    stroke: var(--canvas-bg);
    stroke-width: 4.5;
    opacity: 0.75;
  }
  .ring {
    stroke: var(--accent);
    stroke-width: 1.75;
  }
</style>
