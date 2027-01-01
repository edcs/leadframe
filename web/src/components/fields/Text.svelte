<!-- Ported from KiCad: common/properties/pg_properties.cpp (PGPROPERTY_STRING) and common/widgets/properties_panel.cpp (a string's editor) @ 97647cd -->
<!-- Deliberate differences: a text with line breaks is edited in a box of several lines, where Shift+Enter adds a line and KiCad's grid shows the breaks escaped. Leaving the field unchanged sends nothing. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { MIXED } from '../../lib/panel';

  let {
    label,
    text = $bindable(),
    oncommit,
    onrevert,
    unchanged,
    oninput,
  }: {
    label: string;
    text: string;
    oncommit: (value: string) => void;
    /** Esc put the field back. */
    onrevert?: () => void;
    /** Whether a committed text is the board's; by default, the text at the focus. */
    unchanged?: (text: string) => boolean;
    oninput?: () => void;
  } = $props();

  let kept = '';
  let dirty = false;

  function focus(e: FocusEvent & { currentTarget: HTMLInputElement | HTMLTextAreaElement }) {
    kept = text;
    if (e.currentTarget.value === MIXED) e.currentTarget.select();
  }

  function commit() {
    if (!dirty) return;
    dirty = false;
    if (text === MIXED) return;
    if (unchanged ? unchanged(text) : text === kept) return;
    kept = text;
    oncommit(text);
  }

  function input() {
    dirty = true;
    oninput?.();
  }

  function key(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      commit();
    } else if (e.key === 'Escape') {
      text = kept;
      dirty = false;
      onrevert?.();
    }
  }
</script>

{#if text.includes('\n')}
  <textarea
    aria-label={label}
    rows={Math.min(6, text.split('\n').length)}
    bind:value={text}
    onfocus={focus}
    onblur={commit}
    onkeydown={key}
    oninput={input}
  ></textarea>
{:else}
  <input
    aria-label={label}
    bind:value={text}
    onfocus={focus}
    onblur={commit}
    onkeydown={key}
    oninput={input}
  />
{/if}
