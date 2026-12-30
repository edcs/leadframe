<script lang="ts">
  import { onMount } from 'svelte';

  import { PointerController } from '../lib/drag';
  import { FrameLoop } from '../lib/frameloop';
  import { handleKey, handleKeyUp } from '../lib/keys';
  import { watchPixelRatio } from '../lib/pixelratio';
  import { isMac, selectMode } from '../lib/selection';
  import MeasureOverlay from './MeasureOverlay.svelte';
  import PickList from './PickList.svelte';
  import SelectionBox from './SelectionBox.svelte';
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

  const redraw = $derived(store ? store.redraw : null);
  const measuring = $derived(store ? store.measure.active : null);
  const localRatsnest = $derived(store ? store.localRatsnest.active : null);

  let pointer: PointerController | null = null;
  $effect(() => {
    const made = store && viewer ? new PointerController(viewer, store) : null;
    pointer = made;
    return () => made?.dispose();
  });

  function local(e: PointerEvent | WheelEvent) {
    const r = canvas.getBoundingClientRect();
    return { x: (e.clientX - r.left) * dpr, y: (e.clientY - r.top) * dpr };
  }

  function onpointerdown(e: PointerEvent) {
    if (!pointer) return;
    // The press is prevented below, so the browser wouldn't move the focus: a control used
    // last (the frame picker, Y up) would keep the keys meant for the board, such as Space.
    if (document.activeElement instanceof HTMLElement && document.activeElement !== document.body) {
      document.activeElement.blur();
    }
    canvas.setPointerCapture(e.pointerId);
    store?.setShift(e.shiftKey);
    panning = e.button === 1 || (e.button === 0 && space);
    pointer.down({ ...local(e), button: e.button, space, mode: selectMode(e, isMac()) });
    e.preventDefault();
  }
  function onpointermove(e: PointerEvent) {
    if (!pointer || !store || !viewer) return;
    const p = local(e);
    store.setShift(e.shiftKey);
    pointer.move(p);
    store.pointerAt(p);
  }
  function onpointerleave() {
    store?.pointerAt(null);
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
    store?.setShift(e.shiftKey);
    // Esc during a drag abandons it and does nothing else.
    if (e.key === 'Escape' && pointer?.escape()) {
      e.preventDefault();
      return;
    }
    // R during a group drag does nothing: there is no turn for a group, and turning one
    // member alone would break the group apart.
    if (e.key.toLowerCase() === 'r' && !e.ctrlKey && !e.metaKey && pointer?.draggingGroup()) {
      e.preventDefault();
      return;
    }
    if (e.code === 'Space' && !(e.target as HTMLElement)?.matches?.('input, textarea, select, button')) {
      space = true;
      e.preventDefault();
    }
    if (store) handleKey(e, store);
  }
  function onwindowblur() {
    space = false;
    store?.windowBlurred();
  }
  function onkeyup(e: KeyboardEvent) {
    store?.setShift(e.shiftKey);
    if (e.code === 'Space') space = false;
    if (store) handleKeyUp(e, store);
  }

  function size() {
    dpr = window.devicePixelRatio || 1;
    const r = host.getBoundingClientRect();
    width = r.width;
    height = r.height;
    canvas.width = Math.max(1, Math.round(r.width * dpr));
    canvas.height = Math.max(1, Math.round(r.height * dpr));
    viewer?.set_pixel_ratio(dpr);
    viewer?.resize(canvas.width, canvas.height);
    loop.mark();
    store?.invalidate();
  }

  // The viewer is made after the canvas has its size, and sized again once it exists.
  $effect(() => {
    if (viewer) size();
  });
  // The snap and hit reaches are in CSS pixels; the canvas's are device pixels.
  $effect(() => {
    if (store) store.pixelRatio = dpr;
  });

  /** The time the frame loop gives the net-name layout each frame, in milliseconds. */
  const NAME_BUDGET_MS = 4;

  // A change of the picture marks it dirty and leaves name layout pending; the animation
  // frame draws it and steps the layout. Zoom, pan, resize and fit each invalidate the store,
  // and a change set applied from the server does too, so each reaches here.
  const loop = new FrameLoop(() => viewer, NAME_BUDGET_MS);
  $effect(() => {
    if (!redraw) return;
    return redraw.subscribe(() => loop.mark());
  });

  onMount(() => {
    size();
    oncanvas(canvas);
    const observer = new ResizeObserver(size);
    observer.observe(host);
    // A move to a display with another pixel ratio resizes nothing in CSS pixels.
    const unwatch = watchPixelRatio(window, size);
    // The time each render took, for measuring: window.__lfFrames.
    const times: number[] = ((window as unknown as { __lfFrames?: number[] }).__lfFrames = []);
    loop.onRender = (ms: number) => {
      times.push(ms);
      if (times.length > 600) times.shift();
    };
    let raf = 0;
    function tick() {
      raf = requestAnimationFrame(tick);
      loop.tick();
    }
    raf = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(raf);
      observer.disconnect();
      unwatch();
    };
  });
</script>

<svelte:window {onkeydown} {onkeyup} onblur={onwindowblur} />

<div
  class="host"
  bind:this={host}
  class:grab={space}
  class:grabbing={panning}
  class:measure={(measuring && $measuring) || (localRatsnest && $localRatsnest)}
>
  <div
    class="surface"
    role="img"
    aria-label="Board view. Click an item to select it, with Shift to add, Ctrl to toggle or Ctrl+Shift to remove; drag from empty board to select with a box; drag a footprint or one of its pads to move the footprint, or a grouped item to move its whole group. Ctrl+Shift+M measures between two clicks; with the Local ratsnest tool on, a click on a pad or footprint switches its ratsnest lines; Space sets the local origin at the pointer."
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
    <SelectionBox {store} {viewer} {width} {height} {dpr} />
    <PickList {store} {dpr} {width} {height} />
    <MeasureOverlay {store} {viewer} {width} {height} {dpr} />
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
  .measure canvas {
    cursor: crosshair;
  }
  .grab canvas {
    cursor: grab;
  }
  .grabbing canvas {
    cursor: grabbing;
  }
</style>
