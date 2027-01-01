<!-- Ported from KiCad: common/properties/pg_editors.cpp (PG_CHECKBOX_EDITOR: a box that is unspecified where the values differ) @ 97647cd -->
<!-- Deliberate differences: the box shows the board's value until the change comes back. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  let {
    label,
    checked,
    mixed,
    oncommit,
  }: { label: string; checked: boolean; mixed: boolean; oncommit: (value: boolean) => void } = $props();

  function change(e: Event & { currentTarget: HTMLInputElement }) {
    const box = e.currentTarget;
    const wanted = box.checked;
    box.checked = checked;
    box.indeterminate = mixed;
    box.blur();
    oncommit(wanted);
  }
</script>

<input type="checkbox" aria-label={label} {checked} indeterminate={mixed} onchange={change} />
