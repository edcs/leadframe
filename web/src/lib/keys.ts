// SPDX-License-Identifier: GPL-3.0-or-later
// Keyboard shortcuts.
import { get } from 'svelte/store';

import type { BoardStore } from './stores';

export interface KeyLike {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  altKey?: boolean;
  /** True for the presses a held key repeats. */
  repeat?: boolean;
  /** The element the key went to (an `EventTarget` in the browser). */
  target: unknown;
  preventDefault(): void;
}

/** Inputs that take no typing: a key on one is the board's, Space aside. */
const UNTYPED = ['checkbox', 'radio', 'button', 'submit', 'reset', 'range', 'color'];

/** True when typing should go to the element, not to a shortcut. */
function typing(raw: unknown): boolean {
  if (!raw) return false;
  const target = raw as { tagName?: string; type?: string; isContentEditable?: boolean };
  if (target.isContentEditable) return true;
  const tag = (target.tagName ?? '').toUpperCase();
  if (tag === 'INPUT') return !UNTYPED.includes((target.type ?? 'text').toLowerCase());
  return tag === 'TEXTAREA' || tag === 'SELECT';
}

/** True when Space belongs to the element: a field, or a button or checkbox it presses. */
function spaceIsTheElements(raw: unknown): boolean {
  const tag = ((raw as { tagName?: string } | null)?.tagName ?? '').toUpperCase();
  return typing(raw) || tag === 'BUTTON' || tag === 'INPUT';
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
  // KiCad's Measure Tool key, Ctrl+Shift+M (Cmd on a Mac).
  if (mod && e.shiftKey && key === 'm') {
    e.preventDefault();
    store.measure.toggle();
    return true;
  }
  // KiCad 11's default key for Inactive Layer View Mode is H, which cycles normal, dimmed and
  // hidden. Ctrl+H is an alias.
  // Cmd+H hides the window on a Mac, so it is left alone.
  if (key === 'h' && !e.metaKey && !e.shiftKey && !(e.altKey ?? false)) {
    e.preventDefault();
    store.cycleHighContrast();
    return true;
  }
  // During a move Ctrl+Z puts the items back, as KiCad's move tool takes Undo, and redo does
  // nothing.
  const mover = store.mover;
  if (mod && key === 'z') {
    e.preventDefault();
    if (mover?.moving()) {
      if (!e.shiftKey) mover.escape();
      return true;
    }
    void (e.shiftKey ? store.redo() : store.undo());
    return true;
  }
  if (mod) return false;
  // KiCad's Move, and its Rotate (Shift for clockwise) and Flip while something is moving.
  if (key === 'm' && !e.shiftKey && !(e.altKey ?? false)) {
    e.preventDefault();
    if (!e.repeat) mover?.startMoveTool();
    return true;
  }
  if (mover?.moving() && (key === 'r' || (key === 'f' && !e.shiftKey))) {
    e.preventDefault();
    if (key === 'r') mover.turn(e.shiftKey);
    else mover.flip();
    return true;
  }
  if (key === 'r') {
    e.preventDefault();
    void store.rotateSelected();
    return true;
  }
  // KiCad's Select Connection. The measure and local ratsnest tools pass it on, as KiCad's do.
  if (key === 'u' && !e.shiftKey && !(e.altKey ?? false)) {
    e.preventDefault();
    store.expandConnection();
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
  if (key === ' ') {
    if (spaceIsTheElements(e.target)) return false;
    // The page doesn't scroll; the press sets the local origin, and a pan puts it back.
    e.preventDefault();
    if (!e.repeat) store.spacePressed();
    return true;
  }
  if (key === 'escape') {
    // KiCad's order: an open pick list closes; else the active tool takes it (the measure
    // tool drops its ruler, or ends; the local ratsnest tool ends); else the selection
    // clears; else, with nothing selected, the net highlight does.
    if (get(store.pickChoices) !== null) store.closeChoices();
    else if (store.measure.escape()) return true;
    else if (store.localRatsnest.escape()) return true;
    else if (get(store.selection).length > 0) store.select([]);
    else store.clearHighlight();
    return true;
  }
  return false;
}

/** Runs what a key's release does. Space's press already set the local origin, as KiCad's
 * Reset Local Coordinates does; the release only ends the press, which a pan may have taken. */
export function handleKeyUp(e: KeyLike, store: BoardStore): void {
  if (e.key !== ' ') return;
  // Whatever has the focus, the release only ends the press. A pan says so itself
  // (`spacePanned`, from the drag), so a release in a field doesn't undo the origin.
  store.spaceReleased();
}
