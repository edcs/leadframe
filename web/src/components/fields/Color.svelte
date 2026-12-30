<!-- Ported from KiCad: none (no property Leadframe lists takes a colour yet) -->
<!-- Deliberate differences: none -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  // A colour, typed as `set_properties` takes it, beside a swatch of it.
  import type { ComponentProps } from 'svelte';

  import Text from './Text.svelte';

  let { text = $bindable(), ...rest }: ComponentProps<typeof Text> = $props();
</script>

<span class="color">
  <span class="swatch" style:background={text}></span>
  <Text {...rest} bind:text />
</span>

<style>
  .color {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .swatch {
    flex: none;
    width: 0.75em;
    height: 0.75em;
  }
</style>
