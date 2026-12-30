<!-- Ported from KiCad: common/widgets/unit_binder.cpp (UNIT_BINDER: onKillFocus, onSetFocus), pcbnew/dialogs/dialog_move_exact.cpp (OnTextFocusLost) and common/dialog_shim.cpp (DIALOG_SHIM: Enter and Esc in a dialog) @ 97647cd -->
<!-- Deliberate differences: Enter commits as losing the focus does. Outside a dialog Esc puts back the last committed text. A field reached by Tab keeps everything selected when its expression comes back, where KiCad puts back the selection it was left with. A refused value is left as typed. Those of lib/units.ts too. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';

  import { MIXED } from '../../lib/panel';
  import { commitText, parseValue, UNIT_OF, type ValueKind } from '../../lib/units';

  let {
    kind,
    text = $bindable(),
    zeroIfEmpty = false,
    oncommit,
    onrefuse,
    onrevert,
    unchanged,
    oninput,
    ...rest
  }: HTMLInputAttributes & {
    kind: ValueKind;
    /** What the field holds, as typed until it is committed. */
    text: string;
    /** Whether a field left empty reads 0. */
    zeroIfEmpty?: boolean;
    /** A changed value was committed; null for a field cleared, unless `zeroIfEmpty`. */
    oncommit?: (value: number | null) => void;
    /** A typed value the field refuses, which stays in the field. */
    onrefuse?: (text: string) => void;
    /** Esc put the field back. */
    onrevert?: () => void;
    /** Whether a committed text is what the board shows, so there is nothing to give; by
     * default, the text at the focus or the last commit. */
    unchanged?: (text: string) => boolean;
  } = $props();

  /** The text at the focus or the last commit, which Esc puts back. */
  let kept = '';
  /** The expression last committed and its value, which the focus brings back. */
  let formula: { typed: string; value: number } | null = null;
  /** The text the focus replaced with the expression, while nothing is typed over it. */
  let restored: string | null = null;
  /** Something was typed since the last commit. */
  let dirty = false;
  /** What was selected when the field was last left. */
  let selection: [number, number] = [0, 0];

  function focus(e: FocusEvent & { currentTarget: HTMLInputElement }) {
    const input = e.currentTarget;
    const all =
      input.value !== '' && input.selectionStart === 0 && input.selectionEnd === input.value.length;
    kept = text;
    if (!dirty && formula && text !== '' && parseValue(text, kind, UNIT_OF[kind]) === formula.value) {
      restored = text;
      text = formula.typed;
      input.value = text;
      if (all) input.select();
      else input.setSelectionRange(...selection);
    }
    // Mixed values are a token to type over.
    if (input.value === MIXED) input.select();
  }

  function commit() {
    if (!dirty) {
      if (restored !== null) text = restored;
      restored = null;
      return;
    }
    dirty = false;
    if (!zeroIfEmpty && text.trim() === '') {
      if (unchanged ? unchanged('') : kept === '') return;
      kept = '';
      oncommit?.(null);
      return;
    }
    const typed = text.trim() === '' ? '0' : text;
    // The placeholder for mixed values, put back by an undo, is no value to read or send.
    if (typed === MIXED) return;
    const done = commitText(typed, kind);
    if (done.value === null) {
      onrefuse?.(typed);
      return;
    }
    if (done.text !== typed) formula = { typed, value: done.value };
    text = done.text;
    if (unchanged ? unchanged(done.text) : done.text === kept) return;
    kept = done.text;
    oncommit?.(done.value);
  }

  function blur(e: FocusEvent & { currentTarget: HTMLInputElement }) {
    selection = [e.currentTarget.selectionStart ?? 0, e.currentTarget.selectionEnd ?? 0];
    commit();
  }

  function input(e: Event & { currentTarget: HTMLInputElement }) {
    dirty = true;
    restored = null;
    oninput?.(e);
  }

  // The keys go on to the dialog, where Enter is its OK and Esc its Cancel.
  function key(e: KeyboardEvent & { currentTarget: HTMLInputElement }) {
    if (e.isComposing) return;
    if (e.key === 'Enter') commit();
    else if (e.key === 'Escape' && !e.currentTarget.closest('dialog')) {
      text = kept;
      dirty = false;
      restored = null;
      onrevert?.();
    }
  }
</script>

<input {...rest} bind:value={text} onfocus={focus} onblur={blur} onkeydown={key} oninput={input} />
