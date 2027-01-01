<!-- Ported from KiCad: pcbnew/dialogs/dialog_move_exact_base.cpp and dialog_position_relative_base.cpp (the two rows of fields with their Reset buttons), dialog_move_exact.cpp (updateDialogControls) @ 97647cd -->
<!-- Deliberate differences: none beyond those of lib/dialogs.ts. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import type { PolarPair } from '../../lib/dialogs';
  import Angle from '../fields/Angle.svelte';
  import Length from '../fields/Length.svelte';

  let {
    form = $bindable(),
    names,
    onreset,
    resetTitles = ['', ''],
    children,
  }: {
    form: PolarPair;
    /** The labels of X and Y when the fields aren't polar. */
    names: [string, string];
    onreset: (field: 'x' | 'y') => void;
    resetTitles?: [string, string];
    /** More rows of the same grid. */
    children?: Snippet;
  } = $props();
</script>

<div class="fields">
  <label for="dialog-x">{form.polar ? 'Distance:' : names[0]}</label>
  <Length id="dialog-x" data-initial zeroIfEmpty bind:text={form.x} />
  <span>mm</span>
  <button type="button" title={resetTitles[0]} onclick={() => onreset('x')}>Reset</button>
  <label for="dialog-y">{form.polar ? 'Angle:' : names[1]}</label>
  {#if form.polar}
    <Angle id="dialog-y" zeroIfEmpty bind:text={form.y} />
  {:else}
    <Length id="dialog-y" zeroIfEmpty bind:text={form.y} />
  {/if}
  <span>{form.polar ? 'deg' : 'mm'}</span>
  <button type="button" title={resetTitles[1]} onclick={() => onreset('y')}>Reset</button>
  {@render children?.()}
</div>

<style>
  .fields {
    display: grid;
    grid-template-columns: auto 1fr auto auto;
    align-items: center;
    gap: var(--sp-3) var(--sp-4);
  }
  .fields :global(input) {
    width: 12em;
    padding: var(--sp-1) var(--sp-3);
    background: var(--bg-input);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-sm);
  }
</style>
