<!-- Ported from KiCad: common/widgets/unit_binder.cpp (UNIT_BINDER: GetValue, SetValue) @ 97647cd -->
<!-- Deliberate differences: those of fields/Field.svelte. Text the box refuses stops OK. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  // A box holding one of a page's numbers.
  import { onDestroy, untrack } from 'svelte';
  import type { HTMLInputAttributes } from 'svelte/elements';

  import { formatNumber, parseValue, UNIT_OF, type ValueKind } from '../../lib/units';
  import Field from '../fields/Field.svelte';

  let {
    value,
    kind = 'length',
    nullable = false,
    onvalue,
    onproblem,
    ...rest
  }: HTMLInputAttributes & {
    value: number | null;
    kind?: ValueKind;
    /** Whether an empty box is no value, and not zero. */
    nullable?: boolean;
    onvalue: (value: number | null) => void;
    onproblem: (message: string | null) => void;
  } = $props();

  const show = (v: number | null) => (v === null ? '' : formatNumber(v, kind));
  /** The box's value, or undefined for text it refuses. */
  const read = (text: string): number | null | undefined =>
    nullable && text.trim() === '' ? null : (parseValue(text, kind, UNIT_OF[kind]) ?? undefined);

  let text = $state(untrack(() => show(value)));
  // Changes only when the number does, not with every change to the page that holds it.
  const current = $derived(value);
  // A value set from elsewhere takes the box over.
  $effect(() => {
    const now = current;
    untrack(() => {
      if (read(text) === now) return;
      text = show(now);
      onproblem(null);
    });
  });

  // A box that goes takes what it refused with it.
  onDestroy(() => onproblem(null));

  function typed(e: Event & { currentTarget: HTMLInputElement }) {
    const wanted = read(e.currentTarget.value);
    if (wanted === undefined) {
      onproblem(`“${e.currentTarget.value}” is not a number.`);
      return;
    }
    onproblem(null);
    if (wanted !== value) onvalue(wanted);
  }
</script>

<Field {...rest} {kind} bind:text oninput={typed} />
