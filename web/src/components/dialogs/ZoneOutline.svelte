<!-- Ported from KiCad: pcbnew/dialogs/panel_zone_properties_base.cpp (the outline display controls every zone dialog has) @ 97647cd -->
<!-- Deliberate differences: an outline the file hides stays listed until another is picked. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { OUTLINE_CHOICES, type ZoneForm } from '../../lib/zone';
  import Length from '../fields/Length.svelte';
  import Select from './Select.svelte';

  let { form }: { form: ZoneForm } = $props();
</script>

<label for="zone-outline">Outline display:</label>
<Select id="zone-outline" choices={OUTLINE_CHOICES} bind:value={form.outline} />
<span></span>
<label for="zone-pitch">Outline hatch pitch:</label>
<Length id="zone-pitch" bind:text={form.pitch} />
<span>mm</span>
