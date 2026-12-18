<script lang="ts">
  import type { BoardStore } from '../lib/stores';
  import {
    NET_LAYERS,
    NET_NAME_MODES,
    netNameMode,
    netNameSwitches,
    HIGH_CONTRASTS,
    PRESETS,
    RATSNEST_MODES,
    ZONE_DISPLAYS,
    type HighContrast,
    type NetNameMode,
    type RatsnestMode,
    type ViewOptions,
  } from '../lib/view';

  let { store }: { store: BoardStore } = $props();
  const options = store.viewOptions;
  const layers = store.layers;
  const localRatsnest = store.localRatsnest.active;

  const names = new Set<string>(Object.values(NET_LAYERS));
  const boardLayers = $derived($layers.filter((l) => !names.has(l.name)));
  /** The top copper layer, the first in the list, stands for an active layer that is unset or
   * that this board lacks. */
  const active = $derived(
    boardLayers.some((l) => l.name === $options.activeLayer)
      ? $options.activeLayer!
      : (boardLayers[0]?.name ?? ''),
  );
  const netMode = $derived(netNameMode($options));

  function setNetMode(id: NetNameMode) {
    store.setViewOptions(netNameSwitches(id));
  }

  function toggle(key: 'fromBack' | 'padNumbers' | 'ratsnestCurved') {
    return (e: Event & { currentTarget: HTMLInputElement }) =>
      store.setViewOptions({ [key]: e.currentTarget.checked } as Partial<ViewOptions>);
  }
</script>

<section aria-label="View options">
  <h2>View</h2>
  <div class="body">
    <div class="presets" role="group" aria-label="Layer presets">
      {#each PRESETS as p (p.id)}
        <button type="button" onclick={() => store.applyPreset(p.id)}>{p.label}</button>
      {/each}
    </div>
    <fieldset>
      <legend>Zone display</legend>
      {#each ZONE_DISPLAYS as z (z.id)}
        <label class="radio">
          <input
            type="radio"
            name="zone-display"
            value={z.id}
            checked={$options.zoneDisplay === z.id}
            onchange={() => store.setViewOptions({ zoneDisplay: z.id })}
          />
          {z.label}
        </label>
      {/each}
    </fieldset>
    <label class="field">
      <span>Active layer</span>
      <select
        aria-label="Active layer"
        value={active}
        onchange={(e) => store.setViewOptions({ activeLayer: e.currentTarget.value })}
      >
        {#each boardLayers as l (l.name)}<option value={l.name}>{l.name}</option>{/each}
      </select>
    </label>
    <label class="field">
      <span>High contrast <kbd aria-hidden="true">H</kbd></span>
      <select
        aria-label="High contrast"
        aria-keyshortcuts="H"
        value={$options.highContrast}
        onchange={(e) => store.setViewOptions({ highContrast: e.currentTarget.value as HighContrast })}
      >
        {#each HIGH_CONTRASTS as m (m.id)}<option value={m.id}>{m.label}</option>{/each}
      </select>
    </label>
    <label class="check">
      <input type="checkbox" checked={$options.fromBack} onchange={toggle('fromBack')} />
      Back view
    </label>
    <label class="check">
      <input type="checkbox" checked={$options.padNumbers} onchange={toggle('padNumbers')} />
      Pad numbers
    </label>
    <label class="field">
      <span>Net names</span>
      <select
        aria-label="Net names"
        value={netMode}
        onchange={(e) => setNetMode(e.currentTarget.value as NetNameMode)}
      >
        {#each NET_NAME_MODES as m (m.id)}<option value={m.id}>{m.label}</option>{/each}
      </select>
    </label>
    <label class="field">
      <span>Ratsnest</span>
      <select
        aria-label="Ratsnest"
        value={$options.ratsnest}
        onchange={(e) => store.setViewOptions({ ratsnest: e.currentTarget.value as RatsnestMode })}
      >
        {#each RATSNEST_MODES as m (m.id)}<option value={m.id}>{m.label}</option>{/each}
      </select>
    </label>
    <label class="check">
      <input type="checkbox" checked={$options.ratsnestCurved} onchange={toggle('ratsnestCurved')} />
      Curved lines
    </label>
    <button
      type="button"
      class="tool"
      aria-pressed={$localRatsnest}
      title="Click a pad or footprint to switch its ratsnest lines; click empty board to put them all back. Esc leaves the tool."
      onclick={() => store.localRatsnest.toggle()}
    >
      Local ratsnest
    </button>
  </div>
</section>

<style>
  section {
    border-top: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    padding: var(--sp-4) var(--sp-5);
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-dim);
    border-bottom: 1px solid var(--line);
  }
  .body {
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
    padding: var(--sp-4) var(--sp-5);
    font-size: var(--text-sm);
  }
  .field {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-4);
  }
  .field select {
    min-width: 0;
    flex: 1;
    max-width: 60%;
  }
  fieldset {
    margin: 0;
    padding: 0;
    border: 0;
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-2) var(--sp-4);
  }
  legend {
    padding: 0;
    margin-bottom: var(--sp-2);
    color: var(--text-dim);
  }
  .radio,
  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    cursor: pointer;
  }
  kbd {
    margin-left: auto;
  }
  .tool {
    align-self: flex-start;
  }
  .tool[aria-pressed='true'] {
    background: var(--accent-soft);
    border-color: var(--accent);
  }
  .tool[aria-pressed='true']:hover {
    background: var(--accent-soft);
  }
  .presets {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-2);
  }
</style>
