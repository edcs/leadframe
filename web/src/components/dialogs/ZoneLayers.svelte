<!-- Ported from KiCad: pcbnew/dialogs/dialog_rule_area_properties.cpp (the layer list of the zone dialogs) @ 97647cd -->
<!-- Deliberate differences: none. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { ZoneForm } from '../../lib/zone';

  let { form }: { form: ZoneForm } = $props();

  function toggle(layer: string, on: boolean) {
    form.layers = on ? [...form.layers, layer] : form.layers.filter((l) => l !== layer);
  }
</script>

<fieldset aria-label="Layers">
  <legend>Layers</legend>
  {#each form.choices as l (l.value)}
    <label class="box">
      <input
        type="checkbox"
        checked={form.layers.includes(l.value)}
        onchange={(e) => toggle(l.value, e.currentTarget.checked)}
      />
      {l.label}
    </label>
  {/each}
</fieldset>
