<script lang="ts">
  import type { BoardStore } from '../lib/stores';
  import { NET_LAYERS, PRESETS, ZONE_DISPLAYS, type PresetId, type ViewOptions } from '../lib/view';

  let { store }: { store: BoardStore } = $props();
  const options = store.viewOptions;
  const layers = store.layers;

  const names = new Set<string>(Object.values(NET_LAYERS));
  const boardLayers = $derived($layers.filter((l) => !names.has(l.name)));
  /** The top copper layer, the first in the list, stands for the unset active layer. */
  const active = $derived($options.activeLayer ?? boardLayers[0]?.name ?? '');

  function toggle(key: 'highContrast' | 'fromBack' | 'padNames' | 'viaNames' | 'trackNames') {
    return (e: Event & { currentTarget: HTMLInputElement }) =>
      store.setViewOptions({ [key]: e.currentTarget.checked } as Partial<ViewOptions>);
  }
</script>

<section aria-label="View options">
  <h2>View</h2>
  <div class="body">
    <label class="field">
      <span>Preset</span>
      <select
        aria-label="Layer preset"
        value=""
        onchange={(e) => {
          const id = e.currentTarget.value as PresetId;
          if (id) store.applyPreset(id);
          e.currentTarget.value = '';
        }}
      >
        <option value="" disabled>Show…</option>
        {#each PRESETS as p (p.id)}<option value={p.id}>{p.label}</option>{/each}
      </select>
    </label>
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
    <label class="check">
      <input type="checkbox" checked={$options.highContrast} onchange={toggle('highContrast')} />
      High contrast <kbd>Ctrl H</kbd>
    </label>
    <label class="check">
      <input type="checkbox" checked={$options.fromBack} onchange={toggle('fromBack')} />
      Back view
    </label>
    <label class="check">
      <input type="checkbox" checked={$options.padNames} onchange={toggle('padNames')} />
      Pad numbers and net names
    </label>
    <label class="check">
      <input type="checkbox" checked={$options.viaNames} onchange={toggle('viaNames')} />
      Via net names
    </label>
    <label class="check">
      <input type="checkbox" checked={$options.trackNames} onchange={toggle('trackNames')} />
      Track net names
    </label>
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
</style>
