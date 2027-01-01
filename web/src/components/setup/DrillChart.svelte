<!-- Ported from KiCad: pcbnew/dialogs/panel_setup_drill_chart.cpp (PANEL_SETUP_DRILL_CHART::loadSettings, showTolerance, onApplyIpc6012), pcbnew/dialogs/panel_setup_drill_chart_base.cpp (the layout and labels), pcbnew/drill/drill_symbol_profile.cpp (DRILL_SYMBOL_PROFILE::ApplyIpc6012Class2) @ 97647cd -->
<!-- Deliberate differences: there is no "Close and Edit Drill Groups...". -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { untrack } from 'svelte';

  import type { PageFields } from './setup';
  import Value from './Value.svelte';
  import './setup.css';

  let {
    fields,
    onchange,
    onproblem,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
    onproblem: (box: string, message: string | null) => void;
  } = $props();

  const GROUPS = [
    ['hole_size', 'Hole size'],
    ['slot_shape', 'Slot shape'],
    ['plating', 'Plating'],
    ['layer_span', 'Layer span'],
    ['drill_operation', 'Drill operation'],
    ['hole_function', 'Hole function'],
    ['ipc_4761_protection', 'IPC-4761 protection'],
    ['post_machining', 'Post-machining'],
  ];
  const MARKS = ['Curated shapes', 'Letters', 'Curated shapes, then letters', 'Hole size text'];

  type Tolerance = { plus: number | null; minus: number | null };
  const boxes = (row: { plus: number; minus: number } | null): Tolerance =>
    row ? { ...row } : { plus: null, minus: null };
  /** The tolerance boxes, an empty one kept empty while the other is typed in. */
  let tolerances = $state<Record<string, Tolerance>>(
    untrack(() => ({
      plated_holes: boxes(fields.plated_holes),
      non_plated_holes: boxes(fields.non_plated_holes),
    })),
  );

  /** A class with both boxes empty is unspecified. */
  const row = (t: Tolerance) =>
    t.plus === null && t.minus === null ? null : { plus: t.plus ?? 0, minus: t.minus ?? 0 };

  function tolerance(name: string, side: 'plus' | 'minus', value: number | null) {
    tolerances[name][side] = value;
    onchange({ ...fields, [name]: row(tolerances[name]) });
  }

  function ipc6012() {
    tolerances.plated_holes = { plus: 0.076, minus: 0.076 };
    tolerances.non_plated_holes = { plus: 0.05, minus: 0.05 };
    onchange({
      ...fields,
      plated_holes: row(tolerances.plated_holes),
      non_plated_holes: row(tolerances.non_plated_holes),
    });
  }
</script>

<div class="panel">
  <h3>Symbols</h3>
  <div class="form">
    <span>Group holes by:</span>
    <span>
      {#each GROUPS as [name, label] (name)}
        <label class="group">
          <input
            type="checkbox"
            checked={fields.group_holes_by[name]}
            onchange={(e) =>
              onchange({
                ...fields,
                group_holes_by: { ...fields.group_holes_by, [name]: e.currentTarget.checked },
              })}
          />
          {label}
        </label>
      {/each}
    </span>
    <span></span>
    <label for="setup-marks">Default marks:</label>
    <select
      id="setup-marks"
      value={fields.default_marks}
      onchange={(e) => onchange({ ...fields, default_marks: e.currentTarget.value })}
    >
      {#each MARKS as m (m)}<option value={m}>{m}</option>{/each}
    </select>
    <span></span>
    <label for="setup-symbol-size">Symbol size:</label>
    <Value
      id="setup-symbol-size"
      value={fields.symbol_size}
      onvalue={(v) => onchange({ ...fields, symbol_size: v })}
      onproblem={(m) => onproblem('symbol_size', m)}
    />
    <span>mm</span>
    <label for="setup-symbol-width">Symbol line width:</label>
    <Value
      id="setup-symbol-width"
      value={fields.symbol_line_width}
      onvalue={(v) => onchange({ ...fields, symbol_line_width: v })}
      onproblem={(m) => onproblem('symbol_line_width', m)}
    />
    <span>mm</span>
    <label class="wide">
      <input
        type="checkbox"
        checked={fields.keep_existing_symbol_assignments_when_holes_change}
        onchange={(e) =>
          onchange({
            ...fields,
            keep_existing_symbol_assignments_when_holes_change: e.currentTarget.checked,
          })}
      />
      Keep existing symbol assignments when holes change
    </label>
  </div>
  <h3 title="Tolerance quoted for the drilled diameter on the drill chart and in the IPC-2581 and ODB++ exports. A class with both fields empty is reported as unspecified.">
    Hole diameter tolerance:
  </h3>
  <table>
    <thead><tr><th></th><th>Plus</th><th>Minus</th></tr></thead>
    <tbody>
      {#each [['plated_holes', 'Plated holes', 'Tolerance for plated holes and vias.'], ['non_plated_holes', 'Non-plated holes', 'Tolerance for non-plated holes.']] as [name, label, tip] (name)}
        <tr>
          <td title={tip}>{label}</td>
          {#each ['plus', 'minus'] as const as side (side)}
            <td>
              <Value
                aria-label="{label} {side}"
                title="Allowed {side === 'plus' ? 'growth' : 'shrink'} of the drilled diameter"
                nullable
                size={7}
                value={tolerances[name][side]}
                onvalue={(v) => tolerance(name, side, v)}
                onproblem={(m) => onproblem(`${name} ${side}`, m)}
              /> mm
            </td>
          {/each}
        </tr>
      {/each}
    </tbody>
  </table>
  <p>
    <button
      type="button"
      title="Fill both rows with IPC-6012 Class 2, 0.076 mm for plated and 0.05 mm for non-plated holes. Nothing is saved until the page is accepted."
      onclick={ipc6012}
    >
      Apply IPC-6012 Class 2
    </button>
  </p>
</div>

<style>
  .group {
    display: block;
  }
</style>
