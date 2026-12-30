<!-- Ported from KiCad: none (no property Leadframe lists takes a set of layers yet) -->
<!-- Deliberate differences: none -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  // A set of layers, typed as `set_properties` takes it.
  import type { ComponentProps } from 'svelte';

  import Text from './Text.svelte';

  let { text = $bindable(), ...rest }: ComponentProps<typeof Text> = $props();
</script>

<Text {...rest} bind:text />
