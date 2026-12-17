<script lang="ts">
  import { FRAME_NAMES, choiceOf } from '../lib/frame';
  import { formatDelta } from '../lib/measure';
  import type { BoardStore, ViewerLike } from '../lib/stores';

  let {
    store,
    viewer,
    width,
    height,
    dpr,
  }: { store: BoardStore; viewer: ViewerLike; width: number; height: number; dpr: number } = $props();

  const active = store.measure.active;
  const ruler = store.measure.ruler;
  const redraw = store.redraw;
  const frame = store.frame;

  // The ends on screen, following pan and zoom.
  const line = $derived.by(() => {
    void $redraw;
    const r = $ruler;
    if (!r) return null;
    const a = viewer.to_screen(r.from.x, r.from.y);
    const b = viewer.to_screen(r.to.x, r.to.y);
    return { x1: a[0] / dpr, y1: a[1] / dpr, x2: b[0] / dpr, y2: b[1] / dpr };
  });

  const rows = $derived($ruler?.delta ? formatDelta($ruler.delta) : []);
  const frameName = $derived(
    `${FRAME_NAMES[choiceOf($frame)]}${$frame.y_up ? ', Y up' : ''}`,
  );
  /** What a screen reader hears: the result once the second click fixes it, not every move. */
  const spoken = $derived.by(() => {
    if (!$active) return '';
    const r = $ruler;
    if (!r) return 'Measure tool. Click the start point.';
    if (!r.fixed) return 'Click the end point.';
    if (!r.delta) return 'These points cannot be measured in this frame.';
    return `Measured in ${frameName}: ${rows.map((row) => `${row.name} ${row.value}`).join(', ')}.`;
  });
</script>

{#if $active}
  {#if line}
    <svg {width} {height} aria-hidden="true">
      <g class="halo">
        <line {...line} />
        <circle cx={line.x1} cy={line.y1} r="3" />
        <circle cx={line.x2} cy={line.y2} r="3" />
      </g>
      <g class="ruler">
        <line {...line} />
        <circle cx={line.x1} cy={line.y1} r="3" />
        <circle cx={line.x2} cy={line.y2} r="3" />
      </g>
    </svg>
  {/if}
  <section class="readout" aria-label="Measurement">
    <h2>Measure <span class="frame">{frameName}</span></h2>
    {#if rows.length}
      <dl>
        {#each rows as row (row.name)}
          <dt>{row.name}</dt>
          <dd class="mono" data-measure={row.name}>{row.value}</dd>
        {/each}
      </dl>
    {:else}
      <p>{$ruler ? 'No measurement in this frame.' : 'Click the start point, then the end.'}</p>
    {/if}
    <p class="hint">Snaps to pads and item anchors. <kbd>Esc</kbd> leaves.</p>
  </section>
{/if}
<p class="sr-only" role="status">{spoken}</p>

<style>
  svg {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  line,
  circle {
    fill: none;
  }
  .halo {
    stroke: var(--canvas-bg);
    stroke-width: 4;
    opacity: 0.75;
  }
  .ruler {
    stroke: var(--accent);
    stroke-width: 1.5;
  }
  .readout {
    position: absolute;
    top: var(--sp-4);
    left: var(--sp-4);
    min-width: 200px;
    padding: var(--sp-3) var(--sp-4);
    background: var(--bg-raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow);
    font-size: var(--text-sm);
    pointer-events: none;
  }
  h2 {
    display: flex;
    justify-content: space-between;
    gap: var(--sp-4);
    margin: 0 0 var(--sp-2);
    font-size: var(--text-sm);
    font-weight: 600;
  }
  .frame {
    color: var(--text-dim);
    font-weight: 400;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: var(--sp-1) var(--sp-4);
    margin: 0;
  }
  dt {
    color: var(--text-dim);
  }
  dd {
    margin: 0;
    text-align: right;
  }
  p {
    margin: 0;
    color: var(--text-dim);
  }
  .hint {
    margin-top: var(--sp-2);
    color: var(--text-faint);
    font-size: var(--text-xs);
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
</style>
