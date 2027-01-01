<!-- Ported from KiCad: common/widgets/unit_binder.cpp (UNIT_BINDER: the data type a field is bound with) @ 97647cd -->
<!-- Deliberate differences: those of Field.svelte. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  // An angle, in degrees unless it names a unit.
  import type { ComponentProps } from 'svelte';

  import Field from './Field.svelte';

  let { text = $bindable(), ...rest }: Omit<ComponentProps<typeof Field>, 'kind'> = $props();
</script>

<Field kind="angle" {...rest} bind:text />
