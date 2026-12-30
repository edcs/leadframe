<!-- Ported from KiCad: pcbnew/dialogs/dialog_track_via_properties.cpp (the three-state check boxes for values the selected items don't share) @ 97647cd -->
<!-- Deliberate differences: a box the user has clicked stays checked or unchecked: there is no way back to the mixed state. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { Tri } from '../../lib/trackvia';

  let {
    label,
    value = $bindable(),
    disabled = false,
    onchange,
  }: { label: string; value: Tri; disabled?: boolean; onchange?: () => void } = $props();
</script>

<label class="box">
  <input
    type="checkbox"
    checked={value === 'on'}
    indeterminate={value === 'mixed'}
    {disabled}
    onchange={(e) => {
      value = e.currentTarget.checked ? 'on' : 'off';
      onchange?.();
    }}
  />
  {label}
</label>
