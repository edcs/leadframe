<!-- Ported from KiCad: pcbnew/board_stackup_manager/panel_board_finish.cpp (PANEL_SETUP_BOARD_FINISH::enableViaProtection, onViaProtectionChanged), pcbnew/board_stackup_manager/panel_board_finish_base.cpp (the layout and labels), pcbnew/board_stackup_manager/stackup_predefined_prms.cpp (the finishes), pcbnew/via_protection_rules.h @ 97647cd -->
<!-- Deliberate differences: there is no via cross-section preview. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { PageFields } from './setup';
  import './setup.css';

  let { fields, onchange }: { fields: PageFields; onchange: (fields: PageFields) => void } = $props();

  const FINISHES = [
    'Not specified',
    'ENIG',
    'ENEPIG',
    'HAL SnPb',
    'HAL lead-free',
    'Hard gold',
    'Immersion tin',
    'Immersion nickel',
    'Immersion silver',
    'Immersion gold',
    'HT_OSP',
    'OSP',
    'None',
    'User defined',
  ];
  const EDGES = ['None', 'Yes', 'Yes, bevelled'];

  /** The boxes the others rule out. */
  function ruledOut(f: PageFields): string[] {
    const out: string[] = f.fill_vias ? ['plug_vias_front', 'plug_vias_back'] : ['cap_vias'];
    for (const side of ['front', 'back']) {
      if (!f.fill_vias && !f[`tent_vias_${side}`] && !f[`plug_vias_${side}`]) {
        out.push(`cover_vias_${side}`);
      }
    }
    return out;
  }

  const greyed = $derived(ruledOut(fields));

  /** A via box was clicked: what it rules out is cleared. */
  function via(name: string, checked: boolean) {
    let next: PageFields = { ...fields, [name]: checked };
    // Clearing a plug can rule out its cover, so the rules run again.
    for (let pass = 0; pass < 2; pass++) {
      next = { ...next, ...Object.fromEntries(ruledOut(next).map((box) => [box, false])) };
    }
    onchange(next);
  }

  const SIDED = [
    { label: 'Plug vias:', name: 'plug_vias', title: 'Plugged: the hole is partly filled from this side.' },
    { label: 'Tent vias:', name: 'tent_vias', title: "Tented: vias are covered with solder mask.\nNot tented: vias are not covered with solder mask." },
    { label: 'Cover vias:', name: 'cover_vias', title: 'Covered: a second coat is applied over the via on this side.' },
  ];
</script>

{#snippet box(name: string, label: string, title: string)}
  <input
    type="checkbox"
    aria-label={label}
    {title}
    disabled={greyed.includes(name)}
    checked={fields[name]}
    onchange={(e) => via(name, e.currentTarget.checked)}
  />
{/snippet}

<div class="panel">
  <div class="form">
    <label class="wide">
      <input
        type="checkbox"
        checked={fields.plated_board_edge}
        onchange={(e) => onchange({ ...fields, plated_board_edge: e.currentTarget.checked })}
      />
      Plated board edge
    </label>
    <label for="setup-finish">Copper finish:</label>
    <select
      id="setup-finish"
      value={fields.copper_finish}
      onchange={(e) => onchange({ ...fields, copper_finish: e.currentTarget.value })}
    >
      {#each FINISHES as f (f)}<option value={f}>{f}</option>{/each}
    </select>
    <span></span>
    <label for="setup-edge">Edge card connectors:</label>
    <select
      id="setup-edge"
      title="Options for edge card connectors."
      value={fields.edge_card_connectors}
      onchange={(e) => onchange({ ...fields, edge_card_connectors: e.currentTarget.value })}
    >
      {#each EDGES as e (e)}<option value={e}>{e}</option>{/each}
    </select>
    <span></span>
  </div>
  <h3>Settings for Vias with Protection Features Set to "From rules":</h3>
  <div class="form">
    <span>Fill vias:</span>
    <span>{@render box('fill_vias', 'Fill vias', 'Filled: the hole is completely filled.')}</span>
    <span></span>
    <span>Cap vias:</span>
    <span>
      {@render box('cap_vias', 'Cap vias', 'Capped: copper is plated over the filled hole, giving a flat solderable surface.')}
    </span>
    <span></span>
    {#each SIDED as s (s.name)}
      <span>{s.label}</span>
      <span>
        {#each ['front', 'back'] as side (side)}
          <label>{@render box(`${s.name}_${side}`, `${s.label.slice(0, -1)} ${side}`, s.title)} {side}</label>
          {' '}
        {/each}
      </span>
      <span></span>
    {/each}
  </div>
</div>
