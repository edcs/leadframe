<!-- Ported from KiCad: common/widgets/unit_binder.cpp and pcbnew/dialogs/dialog_track_via_properties.cpp (a list shows no choice for a value the selected items don't share) @ 97647cd -->
<!-- Deliberate differences: none. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { HTMLSelectAttributes } from 'svelte/elements';

  import { MIXED } from '../../lib/panel';

  let {
    value = $bindable(),
    choices,
    ...rest
  }: HTMLSelectAttributes & {
    value: string;
    choices: readonly (string | { value: string; label: string })[];
  } = $props();

  const options = $derived(
    choices.map((c) => (typeof c === 'string' ? { value: c, label: c } : c)),
  );
</script>

<select {...rest} bind:value>
  <!-- What the list can show but not offer. -->
  {#if !options.some((o) => o.value === value)}
    <option {value} hidden>{value === MIXED ? MIXED : value}</option>
  {/if}
  {#each options as o (o.value)}<option value={o.value}>{o.label}</option>{/each}
</select>
