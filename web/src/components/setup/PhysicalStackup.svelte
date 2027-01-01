<!-- Ported from KiCad: pcbnew/board_stackup_manager/panel_board_stackup.cpp (PANEL_SETUP_BOARD_STACKUP::showOnlyActiveLayers, lazyBuildRowUI, synchronizeWithBoard, computeBoardThickness, onAddDielectricLayer, onRemoveDielectricLayer, normaliseFrequency), pcbnew/board_stackup_manager/panel_board_stackup_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: There is no list of known materials ("..."), no Adjust Dielectric Thickness and no Export to Clipboard. A colour of one's own is typed as hex, with no colour picker. Add and Remove Dielectric Layer are lists, not second dialogs. A colour swatch shows a solid colour, without the alpha, and the colour list has names only, no swatches; the Id column the file format's panel declares is left out, and Lock is a word where KiCad has an icon. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { formatNumber } from '../../lib/units';
  import { COPPER_CHOICES } from './pages';
  import StackupCells from './StackupCells.svelte';
  import { swatch } from './swatch';
  import type { PageFields } from './setup';
  import './setup.css';

  let {
    fields,
    onchange,
    onproblem,
    layers,
    oncopper,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
    onproblem: (box: string, message: string | null) => void;
    /** The layers page, whose copper count and enabled layers the grid follows. */
    layers: PageFields;
    oncopper: (count: number) => void;
  } = $props();

  type Row = Record<string, any> & { layer: string; sublayers?: Record<string, any>[] };

  const rows = $derived(fields.layers as Row[]);
  const enabled = $derived(
    new Map((layers.layers as Row[]).map((r) => [r.layer, r] as [string, Row])),
  );
  const shown = $derived(
    rows.filter((r) => r.layer.startsWith('Dielectric') || enabled.get(r.layer)?.enabled !== false),
  );
  const thickness = $derived(
    shown
      .flatMap((r) => [r, ...(r.sublayers ?? [])])
      .reduce((sum, r) => sum + (r.thickness ?? 0), 0),
  );
  const dielectrics = $derived(rows.filter((r) => r.layer.startsWith('Dielectric')));
  const removable = $derived(
    dielectrics.flatMap((r) =>
      r.sublayers?.length
        ? Array.from({ length: r.sublayers.length + 1 }, (_, sub) => ({
            value: `${r.layer}/${sub}`,
            label: `${r.layer} sublayer ${sub + 1}/${r.sublayers!.length + 1}`,
          }))
        : [],
    ),
  );

  const NEW_SUBLAYER = {
    material: 'Not specified',
    thickness: 0,
    locked: false,
    color: 'Not specified',
    epsilon_r: 1,
    loss_tan: 0,
    spec_freq: 0,
    dielectric_model: 'Constant',
  };

  function set(layer: string, cells: Record<string, unknown>) {
    onchange({ ...fields, layers: rows.map((r) => (r.layer === layer ? { ...r, ...cells } : r)) });
  }

  function setSub(row: Row, sub: number, cells: Record<string, unknown>) {
    set(row.layer, { sublayers: row.sublayers!.map((s, i) => (i === sub ? { ...s, ...cells } : s)) });
  }

  function add(list: HTMLSelectElement) {
    const row = rows.find((r) => r.layer === list.value)!;
    list.value = '';
    set(row.layer, { sublayers: [...(row.sublayers ?? []), { ...NEW_SUBLAYER }] });
  }

  function remove(list: HTMLSelectElement) {
    const [layer, at] = list.value.split('/');
    list.value = '';
    const row = rows.find((r) => r.layer === layer)!;
    const sub = Number(at);
    const rest = row.sublayers!.filter((_, i) => i !== Math.max(sub - 1, 0));
    // The first sub-layer is the row's own cells, so the second takes its place.
    set(layer, { ...(sub === 0 ? row.sublayers![0] : {}), sublayers: rest });
  }

  const name = (row: Row) => (enabled.get(row.layer)?.name as string | undefined) ?? row.layer;
</script>

<div class="panel">
  <div class="bar">
    <label title="Select the number of copper layers in the stackup">
      Copper layers:
      <select
        value={String(layers.copper_layers)}
        onchange={(e) => oncopper(Number(e.currentTarget.value))}
      >
        {#each COPPER_CHOICES as n (n)}<option value={String(n)}>{n}</option>{/each}
      </select>
    </label>
    <label
      title="If Impedance Controlled option is set,&#10;Loss tangent and EpsilonR will be added to constraints."
    >
      <input
        type="checkbox"
        checked={fields.impedance_controlled}
        onchange={(e) => onchange({ ...fields, impedance_controlled: e.currentTarget.checked })}
      />
      Impedance controlled
    </label>
    <select aria-label="Add Dielectric Layer" onchange={(e) => add(e.currentTarget)}>
      <option value="">Add Dielectric Layer...</option>
      {#each dielectrics as row (row.layer)}<option value={row.layer}>{row.layer}</option>{/each}
    </select>
    <select
      aria-label="Remove Dielectric Layer"
      disabled={removable.length === 0}
      onchange={(e) => remove(e.currentTarget)}
    >
      <option value="">Remove Dielectric Layer...</option>
      {#each removable as r (r.value)}<option value={r.value}>{r.label}</option>{/each}
    </select>
  </div>
    <table aria-label="Stackup">
      <thead>
        <tr>
          <th aria-label="Colour swatch"></th>
          <th>Layer</th><th>Type</th><th>Material</th><th>Thickness</th><th title="Locked">Lock</th>
          <th>Color</th><th>Epsilon R</th><th>Loss Tan</th><th>Spec Freq</th><th>Dielectric Model</th>
        </tr>
      </thead>
      <tbody>
        {#each shown as row (row.layer)}
          <tr data-layer={row.layer}>
            <td><span class="swatch" style:background={swatch(row)}></span></td>
            <td>
              {row.layer.startsWith('Dielectric') ? row.layer : name(row)}
              {#if row.sublayers?.length}(1/{row.sublayers.length + 1}){/if}
            </td>
            <td>
              {#if row.layer.startsWith('Dielectric')}
                <select
                  aria-label="{row.layer} type"
                  value={row.type}
                  onchange={(e) => set(row.layer, { type: e.currentTarget.value })}
                >
                  <option value="Core">Core</option>
                  <option value="PrePreg">PrePreg</option>
                </select>
              {:else}
                {row.type}
              {/if}
            </td>
            <StackupCells
              cells={row}
              label={row.layer}
              dielectric={row.layer.startsWith('Dielectric')}
              onchange={(cells) => set(row.layer, cells)}
              {onproblem}
            />
          </tr>
          {#each row.sublayers ?? [] as sub, i (i)}
            <tr data-layer="{row.layer}/{i + 1}">
              <td><span class="swatch" style:background={swatch({ ...sub, layer: row.layer })}></span></td>
              <td>{row.layer} ({i + 2}/{row.sublayers!.length + 1})</td>
              <td></td>
              <StackupCells
                cells={sub}
                label="{row.layer} sublayer {i + 2}"
                dielectric
                onchange={(cells) => setSub(row, i, cells)}
                {onproblem}
              />
            </tr>
          {/each}
        {/each}
      </tbody>
    </table>
  <p>Board thickness from stackup: <output>{formatNumber(thickness, 'length')} mm</output></p>
</div>

<style>
  .swatch {
    display: block;
    width: 1.5em;
    height: 0.75em;
  }
</style>
