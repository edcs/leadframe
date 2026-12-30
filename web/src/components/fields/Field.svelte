<!-- Ported from KiCad: common/widgets/unit_binder.cpp (UNIT_BINDER: onKillFocus, onSetFocus), pcbnew/dialogs/dialog_move_exact.cpp (OnTextFocusLost) and common/dialog_shim.cpp (DIALOG_SHIM: Enter and Esc in a dialog) @ 97647cd -->
<!-- Deliberate differences: Enter commits as losing the focus does. Outside a dialog Esc puts back the last committed text. Those of lib/units.ts too. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';

  import { commitText, type ValueKind } from '../../lib/units';

  let {
    kind,
    text = $bindable(),
    zeroIfEmpty = false,
    oncommit,
    ...rest
  }: HTMLInputAttributes & {
    kind: ValueKind;
    /** What the field holds, as typed until it is committed. */
    text: string;
    /** Whether a field left empty reads 0. */
    zeroIfEmpty?: boolean;
    /** A changed value was committed. A refused one stays in the field and isn't given. */
    oncommit?: (value: number) => void;
  } = $props();

  /** The text at the focus or the last commit, which Esc puts back. */
  let kept = '';
  /** The expression last committed and its result, which the focus brings back. */
  let formula: { typed: string; result: string } | null = null;

  function focus() {
    kept = text;
    if (formula?.result === text) text = formula.typed;
  }

  function commit() {
    const typed = zeroIfEmpty && text.trim() === '' ? '0' : text;
    const done = commitText(typed, kind);
    if (done.text !== typed) formula = { typed, result: done.text };
    text = done.text;
    if (done.text === kept || done.value === null) return;
    kept = done.text;
    oncommit?.(done.value);
  }

  // The keys go on to the dialog, where Enter is its OK and Esc its Cancel.
  function key(e: KeyboardEvent & { currentTarget: HTMLInputElement }) {
    if (e.isComposing) return;
    if (e.key === 'Enter') commit();
    else if (e.key === 'Escape' && !e.currentTarget.closest('dialog')) text = kept;
  }
</script>

<input {...rest} bind:value={text} onfocus={focus} onblur={commit} onkeydown={key} />
