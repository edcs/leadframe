<!-- Ported from KiCad: pcbnew/dialogs/panel_zone_properties_base.cpp and dialog_non_copper_zones_properties_base.cpp (the hatched fill controls) @ 97647cd -->
<!-- Deliberate differences: none. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { ZoneForm } from '../../lib/zone';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';

  let { form }: { form: ZoneForm } = $props();
</script>

<label for="zone-orientation">Orientation:</label>
<Angle id="zone-orientation" zeroIfEmpty bind:text={form.orientation} />
<span>deg</span>
<label for="zone-hatch-width">Hatch width:</label>
<Length id="zone-hatch-width" bind:text={form.hatchWidth} />
<span>mm</span>
<label for="zone-hatch-gap">Hatch gap:</label>
<Length id="zone-hatch-gap" bind:text={form.hatchGap} />
<span>mm</span>
<label for="zone-level">Smoothing effort:</label>
<input id="zone-level" type="number" min="0" max="3" step="1" bind:value={() => form.level, (v) => (form.level = String(v ?? ''))} />
<span></span>
<label for="zone-amount">Smoothing amount:</label>
<input id="zone-amount" type="number" min="0" max="1" step="0.1" bind:value={() => form.amount, (v) => (form.amount = String(v ?? ''))} />
<span></span>
