// SPDX-License-Identifier: GPL-3.0-or-later
// Keyboard shortcuts.
import { get } from 'svelte/store';

import type { BoardStore } from './stores';

export interface KeyLike {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  /** The element the key went to (an `EventTarget` in the browser). */
  target: unknown;
  preventDefault(): void;
}

/** True when typing should go to the element, not to a shortcut. */
function typing(raw: unknown): boolean {
  if (!raw) return false;
  const target = raw as { tagName?: string; isContentEditable?: boolean };
  if (target.isContentEditable) return true;
  return ['INPUT', 'TEXTAREA', 'SELECT'].includes((target.tagName ?? '').toUpperCase());
}

/** Runs the shortcut for a key press. True when it was one. */
export function handleKey(e: KeyLike, store: BoardStore): boolean {
  const mod = e.ctrlKey || e.metaKey;
  const key = e.key.toLowerCase();
  // Saving works from a text field too; the browser's own Save page dialog never helps.
  if (mod && key === 's') {
    e.preventDefault();
    void store.save(false);
    return true;
  }
  // In a text field, undo and every plain key belong to the field.
  if (typing(e.target)) return false;
  if (mod && key === 'z') {
    e.preventDefault();
    void (e.shiftKey ? store.redo() : store.undo());
    return true;
  }
  if (mod) return false;
  if (key === 'r') {
    e.preventDefault();
    void store.rotateSelected();
    return true;
  }
  if (key === 'f') {
    e.preventDefault();
    store.fit();
    return true;
  }
  if (key === '`') {
    e.preventDefault();
    store.highlightKey();
    return true;
  }
  if (key === '~') {
    e.preventDefault();
    store.clearHighlight();
    return true;
  }
  if (key === 'escape') {
    // KiCad's order: an open pick list closes; else the selection clears; else, with
    // nothing selected, the net highlight does.
    if (get(store.pickChoices) !== null) store.closeChoices();
    else if (get(store.selection) !== null) store.select(null);
    else store.clearHighlight();
    return true;
  }
  return false;
}
