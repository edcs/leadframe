<!-- Ported from KiCad: common/dialog_shim.cpp (DIALOG_SHIM: the modal dialog, Esc for Cancel and Enter for OK; OnCharHook: a box of several lines takes Enter, and Ctrl+Enter is OK) @ 97647cd -->
<!-- Deliberate differences: the look is Leadframe's own. The dialog can't be moved or resized. A refused OK says why above the buttons. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import { dialogKey } from '../lib/dialogs';

  let {
    title,
    open,
    error,
    onok,
    oncancel,
    okDisabled = false,
    okLabel = 'OK',
    cancelLabel = 'Cancel',
    children,
    options,
  }: {
    title: string;
    /** False hides the dialog, keeping what it holds, as while it waits for a pick. */
    open: boolean;
    /** The line above the buttons, or empty. */
    error: string;
    onok: () => void;
    oncancel: () => void;
    okDisabled?: boolean;
    /** The buttons' names, where KiCad's dialog names its own. */
    okLabel?: string;
    cancelLabel?: string;
    children: Snippet;
    /** What sits beside the buttons. */
    options?: Snippet;
  } = $props();

  let dialog: HTMLDialogElement;

  const ok = () => {
    if (!okDisabled) onok();
  };

  $effect(() => {
    if (!open) dialog.close();
    else if (!dialog.open) {
      dialog.showModal();
      const first = dialog.querySelector<HTMLInputElement>('[data-initial]');
      first?.focus();
      first?.select();
    }
  });
</script>

<!-- The browser's own cancel (a click-away assistive technology makes) is Cancel too. -->
<dialog
  bind:this={dialog}
  aria-label={title}
  onkeydown={(e) => dialogKey(e, { onok: ok, oncancel })}
  oncancel={(e) => {
    e.preventDefault();
    oncancel();
  }}
>
  <h2>{title}</h2>
  <div class="body">{@render children()}</div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <div class="foot">
    <div class="options">{@render options?.()}</div>
    <button type="button" class="primary" disabled={okDisabled} onclick={ok}>{okLabel}</button>
    <button type="button" onclick={oncancel}>{cancelLabel}</button>
  </div>
</dialog>

<style>
  dialog {
    min-width: 360px;
    max-width: 90vw;
    padding: 0;
    color: var(--text);
    background: var(--bg-panel);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.35);
  }
  h2 {
    margin: 0;
    padding: var(--sp-4) var(--sp-5);
    font-size: var(--text-sm);
    font-weight: 600;
    border-bottom: 1px solid var(--line);
  }
  .body {
    padding: var(--sp-5);
  }
  .error {
    margin: 0;
    padding: 0 var(--sp-5) var(--sp-4);
    max-width: 440px;
    color: var(--danger);
  }
  .foot {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    padding: var(--sp-4) var(--sp-5);
    border-top: 1px solid var(--line);
  }
  .options {
    flex: 1;
  }
</style>
