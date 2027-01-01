<!--
  Ported from KiCad: pcbnew/pcb_base_frame.cpp (PCB_BASE_FRAME::UpdateStatusBar)
  Deliberate differences: the relative `dx dy dist` shows only while a local origin is set
  (KiCad always shows it, from 0,0); the absolute x y is in the chosen frame. A note of the
  zone fills that are out of date, which selects those zones, is Leadframe's own: KiCad draws a
  stale fill as it is and only asks about refilling.
-->
<script lang="ts">
  import { choiceOf, FRAME_NAMES, type FrameChoice } from '../lib/frame';
  import { unconnectedStatus } from '../lib/ratsnest';
  import { staleFillsStatus } from '../lib/selection';
  import type { BoardStore } from '../lib/stores';

  let { store }: { store: BoardStore } = $props();
  const revision = store.revision;
  const label = store.originLabel;
  const cursor = store.cursor;
  const local = store.localCursor;
  const linkState = store.linkState;
  const board = store.board;
  const frame = store.frame;
  const choices = store.frameChoices;
  const unconnected = store.unconnected;
  const staleFills = store.staleFills;

  const connectionText = $derived(
    $linkState === 'open' ? 'Connected' : $linkState === 'connecting' ? 'Connecting' : 'Reconnecting',
  );
</script>

<footer>
  <span class="mono rev">rev {$revision}</span>
  {#if $label}<span class="mono origin">{$label}</span>{/if}
  <!-- Polite: the count is read out when it changes, after what is being read now. Empty
       until the board's counts are read, so nothing is claimed before then. -->
  <span class="unconnected" aria-live="polite">
    {#if $unconnected !== null && $unconnected > 0}
      <button
        class="quiet"
        title="List the nets with missing connections"
        onclick={() => store.browseUnconnected()}>{unconnectedStatus($unconnected)}</button>
    {:else}
      {unconnectedStatus($unconnected)}
    {/if}
  </span>
  <span class="stale-fills" aria-live="polite">
    {#if $staleFills.length > 0}
      <button class="quiet" title="Select these zones" onclick={() => store.selectStaleFills()}
        >{staleFillsStatus($staleFills.length)}</button>
    {/if}
  </span>
  <span class="grow"></span>
  {#if $cursor}
    <span class="mono cursor-x">x {$cursor.x.toFixed(3)}</span>
    <span class="mono cursor-y">y {$cursor.y.toFixed(3)}</span>
    <span class="unit">mm</span>
    {#if $local}
      <span class="mono local-dx">dx {$local.dx.toFixed(3)}</span>
      <span class="mono local-dy">dy {$local.dy.toFixed(3)}</span>
      <span class="mono local-dist">dist {$local.dist.toFixed(3)}</span>
      <span class="unit">mm</span>
    {/if}
  {/if}
  <label class="frame">
    <span>Origin</span>
    <select
      title="Where positions are measured from. Space sets the local origin at the pointer."
      value={choiceOf($frame)}
      onchange={(e) => store.setFrameChoice(e.currentTarget.value as FrameChoice)}
    >
      {#each $choices as choice (choice)}<option value={choice}>{FRAME_NAMES[choice]}</option>{/each}
    </select>
  </label>
  <label class="frame">
    <input
      type="checkbox"
      checked={$frame.y_up ?? false}
      onchange={(e) => store.setYUp(e.currentTarget.checked)}
    />
    <span>Y up</span>
  </label>
  {#if $board}<span class="board mono">{$board}</span>{/if}
  <span class="conn" class:open={$linkState === 'open'} role="status">
    <i></i>{connectionText}
  </span>
</footer>

<style>
  footer {
    display: flex;
    align-items: center;
    gap: var(--sp-6);
    height: var(--status-h);
    padding: 0 var(--sp-5);
    background: var(--bg-panel);
    border-top: 1px solid var(--line);
    color: var(--text-dim);
    font-size: var(--text-xs);
    white-space: nowrap;
  }
  .grow {
    flex: 1;
  }
  .rev {
    color: var(--text);
  }
  .origin {
    color: var(--accent);
  }
  .unconnected button,
  .stale-fills button {
    height: 18px;
    padding: 0 var(--sp-3);
    font-size: var(--text-xs);
    color: var(--warn);
  }
  .unit {
    margin-left: calc(-1 * var(--sp-4));
    color: var(--text-faint);
  }
  .frame {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .frame select {
    height: 18px;
    padding: 0 var(--sp-2);
    font-size: var(--text-xs);
  }
  .frame input {
    margin: 0;
  }
  .board {
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 280px;
  }
  .conn {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-3);
  }
  .conn i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--warn);
  }
  .conn.open i {
    background: var(--ok);
  }
</style>
