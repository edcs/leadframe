<!-- Ported from KiCad: common/widgets/properties_panel.cpp (a choice's editor: the property's choices, unspecified where the values differ) @ 97647cd -->
<!-- Deliberate differences: the list shows the board's value until the change comes back, and gives up the focus once a choice is made, so the keys go to the board again. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { MIXED } from '../../lib/panel';

  let {
    label,
    value,
    mixed,
    choices,
    oncommit,
  }: {
    label: string;
    value: string | undefined;
    mixed: boolean;
    choices: string[];
    oncommit: (value: string) => void;
  } = $props();

  const shown = $derived(mixed ? MIXED : (value ?? ''));

  function change(e: Event & { currentTarget: HTMLSelectElement }) {
    const list = e.currentTarget;
    const wanted = list.value;
    list.value = shown;
    list.blur();
    oncommit(wanted);
  }
</script>

<select aria-label={label} value={shown} onchange={change}>
  <!-- What the list can show but not offer. -->
  {#if !choices.includes(shown)}<option value={shown} hidden>{shown}</option>{/if}
  {#each choices as choice (choice)}<option value={choice}>{choice}</option>{/each}
</select>
