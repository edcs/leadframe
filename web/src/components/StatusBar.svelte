<script lang="ts">
  import type { BoardStore } from '../lib/stores';

  let { store }: { store: BoardStore } = $props();
  const revision = store.revision;
  const label = store.originLabel;
  const cursor = store.cursor;
  const connection = store.connection;
  const board = store.board;

  const connectionText = $derived(
    $connection === 'open' ? 'Connected' : $connection === 'connecting' ? 'Connecting' : 'Reconnecting',
  );
</script>

<footer>
  <span class="mono rev">rev {$revision}</span>
  {#if $label}<span class="mono origin">{$label}</span>{/if}
  <span class="grow"></span>
  {#if $cursor}
    <span class="mono">x {$cursor.x.toFixed(3)}</span>
    <span class="mono">y {$cursor.y.toFixed(3)}</span>
    <span class="unit">mm</span>
  {/if}
  {#if $board}<span class="board mono">{$board}</span>{/if}
  <span class="conn" class:open={$connection === 'open'} role="status">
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
  .unit {
    margin-left: calc(-1 * var(--sp-4));
    color: var(--text-faint);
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
