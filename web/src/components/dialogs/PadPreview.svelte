<!-- Ported from KiCad: pcbnew/dialogs/dialog_pad_properties.cpp (DIALOG_PAD_PROPERTIES::redraw: the pad from the dialog's values on each of its copper layers, the edit layer on top, the hole over them and the origin in the middle) @ 97647cd -->
<!-- Deliberate differences: the shapes are the renderer's pad polygons drawn as SVG, the other layers in outline, with no mask or paste openings, pad number, net name or sketch mode, and no custom primitives editing. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { hasHole, padStack, type PadForm } from '../../lib/pad';
  import type { PadPreviewShapes } from '../../lib/stores';
  import type { BoardStore } from '../../lib/stores';
  import { parseValue, UNIT_OF } from '../../lib/units';

  let { store, form, was }: { store: BoardStore; form: PadForm; was: PadForm } = $props();

  // What can't be drawn yet, such as a number half typed, leaves the last picture.
  let kept: PadPreviewShapes | null = null;
  const shapes = $derived.by(() => {
    const stack = padStack(form);
    if (!('error' in stack)) {
      try {
        kept = store.viewer.preview_pad(form.id, JSON.stringify(stack));
      } catch {
        // Refused: keep the last picture.
      }
    }
    return kept;
  });

  const number = (text: string) => parseValue(text, 'length', UNIT_OF.length) ?? 0;
  const angle = (text: string) => parseValue(text, 'angle', UNIT_OF.angle) ?? 0;

  const layers = $derived.by(() => {
    if (!shapes) return [];
    const { x, y } = shapes.position;
    const colors = new Map(store.viewer.layers().map((l) => [l.canonical, l.color]));
    const out = shapes.layers.map(({ layer, polygons }) => ({
      layer,
      color: colors.get(layer) ?? 'currentColor',
      active: layer === form.editLayer,
      rings: polygons.map((ring) => ring.map((p) => [p.x - x, p.y - y])),
    }));
    // The edit layer on top.
    return out.sort((a, b) => Number(a.active) - Number(b.active));
  });

  const hole = $derived.by(() => {
    if (!hasHole(form.type)) return null;
    const width = number(form.holeX);
    const height = form.holeShape === 'Oblong' ? number(form.holeY) : width;
    return width > 0 && height > 0 ? { width, height } : null;
  });

  // The picture turns with the orientation being typed; the shapes have the pad's own.
  const turn = $derived(angle(form.orientation) - angle(was.orientation));

  const extent = $derived.by(() => {
    let most = hole ? Math.max(hole.width, hole.height) / 2 : 0;
    for (const { rings } of layers) {
      for (const ring of rings) {
        for (const [x, y] of ring) most = Math.max(most, Math.hypot(x, y));
      }
    }
    return (most || 1) * 1.2;
  });

  const points = (ring: number[][]) => ring.map(([x, y]) => `${x},${y}`).join(' ');
  const pose = $derived(angle(was.orientation) + turn);
</script>

<svg
  role="img"
  aria-label="Pad preview"
  viewBox="{-extent} {-extent} {2 * extent} {2 * extent}"
>
  <g transform="rotate({-turn})">
    {#each layers as { layer, color, active, rings } (layer)}
      <g data-layer={layer} fill={color} stroke={color} class:other={!active}>
        {#each rings as ring, i (i)}<polygon points={points(ring)} />{/each}
      </g>
    {/each}
  </g>
  {#if hole}
    <rect
      class="hole"
      x={-hole.width / 2}
      y={-hole.height / 2}
      width={hole.width}
      height={hole.height}
      rx={Math.min(hole.width, hole.height) / 2}
      transform="rotate({-pose})"
    />
  {/if}
  <path class="origin" d="M {-extent / 8} 0 H {extent / 8} M 0 {-extent / 8} V {extent / 8}" />
</svg>

<style>
  svg {
    width: 100%;
    aspect-ratio: 4 / 3;
    background: var(--canvas-bg);
    border: 1px solid var(--line);
  }
  polygon {
    stroke-width: 0;
  }
  .other polygon {
    fill: none;
    stroke-width: 1px;
    vector-effect: non-scaling-stroke;
  }
  .hole {
    fill: var(--canvas-bg);
  }
  .origin {
    fill: none;
    stroke: var(--text);
    stroke-width: 1px;
    vector-effect: non-scaling-stroke;
  }
</style>
