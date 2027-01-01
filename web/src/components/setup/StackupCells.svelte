<!-- Ported from KiCad: pcbnew/board_stackup_manager/panel_board_stackup.cpp (PANEL_SETUP_BOARD_STACKUP::lazyBuildRowUI: a row's controls; normaliseFrequency), pcbnew/board_stackup_manager/stackup_predefined_prms.cpp (the colour names) @ 97647cd -->
<!-- Deliberate differences: those of PhysicalStackup.svelte. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  // A stackup row's cells from Material on: those its layer has.
  import { untrack } from 'svelte';

  import Value from './Value.svelte';

  let {
    cells,
    label,
    dielectric,
    onchange,
    onproblem,
  }: {
    cells: Record<string, any>;
    /** What names the row in its boxes' labels. */
    label: string;
    dielectric: boolean;
    onchange: (cells: Record<string, unknown>) => void;
    onproblem: (box: string, message: string | null) => void;
  } = $props();

  const MASK = ['Not specified', 'Green', 'Red', 'Blue', 'Purple', 'Black', 'White', 'Yellow'];
  const DIELECTRIC = [
    'Not specified',
    'FR4 natural',
    'PTFE natural',
    'Polyimide',
    'Phenolic natural',
    'Aluminum',
  ];
  const OWN = 'User defined';
  const colors = $derived(dielectric ? DIELECTRIC : MASK);
  const own = $derived(typeof cells.color === 'string' && cells.color.startsWith('#'));

  const UNITS = [
    { name: 'Hz', scale: 1 },
    { name: 'kHz', scale: 1e3 },
    { name: 'MHz', scale: 1e6 },
    { name: 'GHz', scale: 1e9 },
  ];
  let scale = $state(
    untrack(() => {
      const fits = UNITS.filter((u) => Math.abs(cells.spec_freq ?? 0) >= u.scale);
      return fits.at(-1)?.scale ?? 1;
    }),
  );

  function unit(e: Event & { currentTarget: HTMLSelectElement }) {
    const next = Number(e.currentTarget.value);
    const typed = cells.spec_freq / scale;
    scale = next;
    onchange({ spec_freq: typed * next });
  }

  const box = (cell: string) => `${label} ${cell}`;
</script>

<td>
  {#if cells.material !== undefined}
    <input
      aria-label={box('material')}
      size="12"
      value={cells.material}
      oninput={(e) => onchange({ material: e.currentTarget.value })}
    />
  {/if}
</td>
<td>
  {#if cells.thickness !== undefined}
    <Value
      aria-label={box('thickness')}
      size={7}
      value={cells.thickness}
      onvalue={(v) => onchange({ thickness: v })}
      onproblem={(m) => onproblem(box('thickness'), m)}
    /> mm
  {/if}
</td>
<td>
  {#if cells.locked !== undefined}
    <input
      type="checkbox"
      aria-label={box('locked')}
      checked={cells.locked}
      onchange={(e) => onchange({ locked: e.currentTarget.checked })}
    />
  {/if}
</td>
<td>
  {#if cells.color !== undefined}
    <select
      aria-label={box('color')}
      value={own ? OWN : cells.color}
      onchange={(e) =>
        onchange({ color: e.currentTarget.value === OWN ? '#808080FF' : e.currentTarget.value })}
    >
      {#each colors as c (c)}<option value={c}>{c}</option>{/each}
      <option value={OWN}>{OWN}</option>
    </select>
    {#if own}
      <input
        aria-label={box('color hex')}
        size="10"
        value={cells.color}
        oninput={(e) => onchange({ color: e.currentTarget.value })}
      />
    {/if}
  {/if}
</td>
<td>
  {#if cells.epsilon_r !== undefined}
    <Value
      aria-label={box('epsilon_r')}
      kind="number"
      size={5}
      value={cells.epsilon_r}
      onvalue={(v) => onchange({ epsilon_r: v })}
      onproblem={(m) => onproblem(box('epsilon_r'), m)}
    />
  {/if}
</td>
<td>
  {#if cells.loss_tan !== undefined}
    <Value
      aria-label={box('loss_tan')}
      kind="number"
      size={6}
      value={cells.loss_tan}
      onvalue={(v) => onchange({ loss_tan: v })}
      onproblem={(m) => onproblem(box('loss_tan'), m)}
    />
  {/if}
</td>
<td>
  {#if cells.spec_freq !== undefined}
    <Value
      aria-label={box('spec_freq')}
      kind="number"
      size={5}
      value={cells.spec_freq / scale}
      onvalue={(v) => onchange({ spec_freq: (v ?? 0) * scale })}
      onproblem={(m) => onproblem(box('spec_freq'), m)}
    />
    <select aria-label={box('spec_freq unit')} value={String(scale)} onchange={unit}>
      {#each UNITS as u (u.name)}<option value={String(u.scale)}>{u.name}</option>{/each}
    </select>
  {/if}
</td>
<td>
  {#if cells.dielectric_model !== undefined}
    <select
      aria-label={box('dielectric_model')}
      value={cells.dielectric_model}
      onchange={(e) => onchange({ dielectric_model: e.currentTarget.value })}
    >
      <option value="Constant">Constant</option>
      <option value="Djordjevic-Sarkar">Djordjevic-Sarkar</option>
    </select>
  {/if}
</td>
