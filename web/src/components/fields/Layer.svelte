<!-- Ported from KiCad: pcbnew/widgets/pcb_properties_panel.cpp (createPGProperty: a layer's list, with the layer's colour) @ 97647cd -->
<!-- Deliberate differences: the colour is beside the list, not in its entries, and layers go by their canonical names. Those of Choice.svelte. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { ComponentProps } from 'svelte';

  import Choice from './Choice.svelte';

  let { color, ...rest }: ComponentProps<typeof Choice> & { color: string | undefined } = $props();
</script>

<span class="layer">
  <span class="swatch" style:background={color ?? 'transparent'}></span>
  <Choice {...rest} />
</span>

<style>
  .layer {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .layer :global(select) {
    flex: 1;
    min-width: 0;
  }
  .swatch {
    flex: none;
    width: 0.75em;
    height: 0.75em;
  }
</style>
