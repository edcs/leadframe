<script lang="ts">
  import { onMount } from 'svelte';

  import { PointerController } from '../lib/drag';
  import { handleKey } from '../lib/keys';
  import PickList from './PickList.svelte';
  import SelectionMarker from './SelectionMarker.svelte';
  import type { BoardStore, ViewerLike } from '../lib/stores';

  let {
    store,
    viewer,
    oncanvas,
  }: {
    store: BoardStore | null;
    viewer: ViewerLike | null;
    /** Called once with the canvas, so the app can make the viewer. */
    oncanvas: (canvas: HTMLCanvasElement) => void;
  } = $props();

  let canvas: HTMLCanvasElement;
  let host: HTMLDivElement;
  let width = $state(0);
  let height = $state(0);
  let space = $state(false);
  let panning = $state(false);
  let dpr = $state(1);

  const frame = $derived(store ? store.frame : null);

  let pointer: PointerController | null = null;
  $effect(() => {
    pointer = store && viewer ? new PointerController(viewer, store) : null;
  });

  function local(e: PointerEvent | WheelEvent) {
    const r = canvas.getBoundingClientRect();
    return { x: (e.clientX - r.left) * dpr, y: (e.clientY - r.top) * dpr };
  }

  function onpointerdown(e: PointerEvent) {
    if (!pointer) return;
    canvas.setPointerCapture(e.pointerId);
    panning = e.button === 1 || (e.button === 0 && space);
    pointer.down({ ...local(e), button: e.button, space });
    e.preventDefault();
  }
  function onpointermove(e: PointerEvent) {
    if (!pointer || !store || !viewer) return;
    const p = local(e);
    store.hoverAt = p;
    pointer.move(p);
    const o = viewer.to_screen(0, 0);
    const s = viewer.to_screen(1, 0)[0] - o[0];
    if (s) store.cursor.set({ x: (p.x - o[0]) / s, y: (p.y - o[1]) / s });
  }
  function onpointerleave() {
    if (store) store.hoverAt = null;
  }
  function onpointerup(e: PointerEvent) {
    pointer?.up(local(e));
    panning = false;
  }
  function onpointercancel() {
    pointer?.cancel();
    panning = false;
  }
  function onwheel(e: WheelEvent) {
    if (!pointer) return;
    e.preventDefault();
    const p = local(e);
    pointer.wheel(p.x, p.y, e.deltaY);
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.code === 'Space' && !(e.target as HTMLElement)?.matches?.('input, textarea, select, button')) {
      space = true;
      e.preventDefault();
    }
    if (store) handleKey(e, store);
  }
  function onkeyup(e: KeyboardEvent) {
    if (e.code === 'Space') space = false;
  }

  function size() {
    dpr = window.devicePixelRatio || 1;
    const r = host.getBoundingClientRect();
    width = r.width;
    height = r.height;
    canvas.width = Math.max(1, Math.round(r.width * dpr));
    canvas.height = Math.max(1, Math.round(r.height * dpr));
    viewer?.resize(canvas.width, canvas.height);
    store?.invalidate();
  }

  // The viewer is made after the canvas has its size, and sized again once it exists.
  $effect(() => {
    if (viewer) size();
  });

  // A change of the picture marks it dirty; the animation frame draws it.
  let dirty = true;
  $effect(() => {
    if (!frame) return;
    return frame.subscribe(() => (dirty = true));
  });

  onMount(() => {
    size();
    oncanvas(canvas);
    const observer = new ResizeObserver(size);
    observer.observe(host);
    // The time each render took, for measuring: window.__lfFrames.
    const times: number[] = ((window as unknown as { __lfFrames?: number[] }).__lfFrames = []);
    let raf = 0;
    function tick() {
      raf = requestAnimationFrame(tick);
      if (!dirty || !viewer) return;
      dirty = false;
      const t = performance.now();
      viewer.render();
      times.push(performance.now() - t);
      if (times.length > 600) times.shift();
    }
    raf = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(raf);
      observer.disconnect();
    };
  });
</script>

<svelte:window {onkeydown} {onkeyup} />

<div class="host" bind:this={host} class:grab={space} class:grabbing={panning}>
  <div
    class="surface"
    role="img"
    aria-label="Board view. Click an item to select it; drag a footprint or one of its pads to move the footprint."
  >
    <canvas
      bind:this={canvas}
      {onpointerdown}
      {onpointermove}
      {onpointerup}
      {onpointercancel}
      {onpointerleave}
      {onwheel}
      oncontextmenu={(e) => e.preventDefault()}
    ></canvas>
  </div>
  {#if store && viewer}
    <SelectionMarker {store} {viewer} {width} {height} {dpr} />
    <PickList {store} {dpr} {width} {height} />
  {/if}
</div>

<style>
  .host {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: var(--canvas-bg);
  }
  .surface {
    width: 100%;
    height: 100%;
  }
  canvas {
    display: block;
    width: 100%;
    height: 100%;
    touch-action: none;
    cursor: default;
  }
  .grab canvas {
    cursor: grab;
  }
  .grabbing canvas {
    cursor: grabbing;
  }
</style>
