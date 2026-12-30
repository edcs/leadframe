// Ported from KiCad: pcbnew/tools/pcb_selection_tool.cpp (Main: a drag from empty board, from a zone's fill or with a modifier draws a box; selectPoint and DragSelectionArea) @ 97647cd
// Deliberate differences: only footprints and groups move, one at a time even when several items are selected; a drag on any other item does nothing and the release selects it. A drag moves the selection when the press is on one of its items, not anywhere in its bounding box. With Ctrl+Shift, the items not selected are left out after the narrowing, where KiCad leaves them out before it.
// SPDX-License-Identifier: GPL-3.0-or-later
// Pointer handling for the board: select any item, by click or by box, drag a footprint (a pad
// or other child drags its footprint, as KiCad promotes it) or a group (a press on a grouped
// item drags the whole group, as PCB_GROUP::Move moves every member), pan and zoom.
import { get } from 'svelte/store';

import { footprintOf, isCrossing, type Candidates, type SelectMode } from './selection';
import type { BoardStore, ViewerLike } from './stores';

/** Pixels the pointer must travel before a press becomes a drag. */
const DRAG_THRESHOLD = 3;

export interface PressEvent {
  x: number;
  y: number;
  button: number;
  space: boolean;
  /** What the modifiers held do to the selection; `replace` when left out. */
  mode?: SelectMode;
}

type Mode =
  | { kind: 'idle' }
  | { kind: 'pan'; x: number; y: number }
  | {
      kind: 'item';
      /** What a click here selects. */
      candidates: Candidates;
      /** The item the press was on when it was already selected: a drag moves it. */
      onSelection: string | null;
      startPx: { x: number; y: number };
      dragging: boolean;
      /** The footprint a drag moves, if any. */
      footprint: {
        id: string;
        /** Where the pointer is from the footprint's anchor, in mm, at the press. */
        grab: { x: number; y: number };
        /** The revision the user saw at the press; the move is conditional on it. */
        revision: number;
        last: { x: number; y: number } | null;
      } | null;
      /** The group a drag moves, if any: a press on a grouped item drags the group. */
      group: {
        id: string;
        /** The board point under the press, in mm; the drag moves the group by the
         * pointer's offset from it. */
        start: { x: number; y: number };
        /** The revision the user saw at the press; the move is conditional on it. */
        revision: number;
        last: { x: number; y: number } | null;
      } | null;
    }
  /** A press whose drag draws a selection box. */
  | {
      kind: 'box';
      candidates: Candidates;
      mode: SelectMode;
      /** The board point under the press, in mm. */
      start: { x: number; y: number };
      startPx: { x: number; y: number };
      dragging: boolean;
    }
  /** A press with the measure tool on: a drag from it ends the ruler where it is let go. */
  | { kind: 'measure'; startPx: { x: number; y: number }; dragging: boolean }
  /** A press with the local ratsnest tool on: a release without a drag is its click. */
  | { kind: 'localRatsnest'; startPx: { x: number; y: number }; dragging: boolean };

/** Rounds to 0.001 mm (a micrometre), which is finer than any grid and drops float noise. */
const round = (v: number) => Math.round(v * 1000) / 1000;

export class PointerController {
  private mode: Mode = { kind: 'idle' };
  private readonly unsubscribe: () => void;

  constructor(
    private readonly viewer: ViewerLike,
    private readonly store: BoardStore,
  ) {
    // A change set for the dragged footprint (a rotation with R, an agent's edit) ends its
    // preview in the viewer; the drag draws it again from the board as it now is.
    this.unsubscribe = store.revision.subscribe(() => this.boardChanged());
  }

  /** Stops following the board. */
  dispose(): void {
    this.store.selectionBox.set(null);
    this.unsubscribe();
  }

  down(e: PressEvent): void {
    // A press with the pick list open closes it, as a press outside a menu does; a left
    // press does nothing else, so the click doesn't also select.
    const choosing = get(this.store.pickChoices) !== null;
    if (choosing) this.store.closeChoices();
    if (e.button === 1 || (e.button === 0 && e.space)) {
      // Space held for this pan doesn't also set the local origin when it comes up.
      if (e.space) this.store.spacePanned();
      this.mode = { kind: 'pan', x: e.x, y: e.y };
      return;
    }
    if (e.button !== 0) return;
    if (get(this.store.measure.active)) {
      // The tool takes the click, as KiCad's does: nothing is selected or dragged.
      this.store.measure.click(e.x, e.y);
      this.mode = { kind: 'measure', startPx: { x: e.x, y: e.y }, dragging: false };
      return;
    }
    if (get(this.store.localRatsnest.active)) {
      // The tool takes the click too, at the release, as KiCad's picker does.
      this.mode = { kind: 'localRatsnest', startPx: { x: e.x, y: e.y }, dragging: false };
      return;
    }
    if (choosing) {
      this.mode = { kind: 'idle' };
      return;
    }
    const mode = e.mode ?? 'replace';
    const candidates = this.viewer.selection_candidates(e.x, e.y);
    const startPx = { x: e.x, y: e.y };
    // A drag that starts on the selection moves it, without choosing again. With a modifier,
    // every drag draws a box, as KiCad's does.
    const onSelection = mode === 'replace' ? this.selectedUnder(e, candidates) : null;
    const empty = candidates.items.every((c) => c.fill);
    if (mode !== 'replace' || (onSelection === null && empty)) {
      const start = this.toMm(e.x, e.y);
      this.mode = { kind: 'box', candidates, mode, start, startPx, dragging: false };
      return;
    }
    // What a drag moves: the selection under the press, or the one item a click here selects
    // (for a group, the item under the press it stands for, as a grouped footprint).
    const single = candidates.items.length === 1 ? candidates.items[0] : null;
    const groupId =
      onSelection !== null
        ? this.isGroup(onSelection)
          ? onSelection
          : null
        : single?.kind === 'group'
          ? single.id
          : null;
    const target = onSelection ?? (single ? (single.from ?? single.id) : null);
    const fpId = target === null || groupId !== null ? null : footprintOf(this.viewer, target);
    const fp = fpId === null ? undefined : this.viewer.footprints().find((f) => f.id === fpId);
    const at = this.toMm(e.x, e.y);
    this.mode = {
      kind: 'item',
      candidates,
      onSelection,
      startPx: { x: e.x, y: e.y },
      dragging: false,
      footprint: fp
        ? {
            id: fp.id,
            grab: { x: at.x - fp.x, y: at.y - fp.y },
            revision: this.store.pressRevision(),
            last: null,
          }
        : null,
      group:
        groupId !== null
          ? { id: groupId, start: at, revision: this.store.pressRevision(), last: null }
          : null,
    };
  }

  /** The selected item the press is on, if any. */
  private selectedUnder(e: { x: number; y: number }, candidates: Candidates): string | null {
    const selected = new Set(get(this.store.selection));
    if (selected.size === 0) return null;
    // A group is never a hit itself, only the promotion of one: the press is on a selected
    // group when the click here would pick it again.
    const hit =
      this.viewer.hits(e.x, e.y).find((h) => selected.has(h.id)) ??
      candidates.items.find((c) => c.kind === 'group' && selected.has(c.id));
    return hit?.id ?? null;
  }

  private isGroup(id: string): boolean {
    try {
      return this.viewer.describe(id, '').kind === 'group';
    } catch {
      return false;
    }
  }

  /** Whether a group is being dragged: R then does nothing, as there is no turn for a group
   * and turning one member alone would break the group apart. */
  draggingGroup(): boolean {
    return this.mode.kind === 'item' && this.mode.dragging && this.mode.group !== null;
  }

  /** The board point under a pixel, with the camera as it is now (it can zoom mid-drag). */
  private toMm(px: number, py: number): { x: number; y: number } {
    const o = this.viewer.to_screen(0, 0);
    // Seen from the back, x runs the other way.
    const sx = this.viewer.to_screen(1, 0)[0] - o[0] || 1;
    const sy = this.viewer.to_screen(0, 1)[1] - o[1] || 1;
    return { x: (px - o[0]) / sx, y: (py - o[1]) / sy };
  }

  move(e: { x: number; y: number }): void {
    const m = this.mode;
    if (m.kind === 'pan') {
      this.viewer.pan(e.x - m.x, e.y - m.y);
      m.x = e.x;
      m.y = e.y;
      this.store.invalidate();
    } else if (m.kind === 'item') {
      if (!m.dragging && Math.hypot(e.x - m.startPx.x, e.y - m.startPx.y) < DRAG_THRESHOLD) return;
      m.dragging = true;
      const g = m.group;
      if (g) {
        const at = this.toMm(e.x, e.y);
        g.last = { x: round(at.x - g.start.x), y: round(at.y - g.start.y) };
        this.previewGroup(g.id, g.last.x, g.last.y);
        return;
      }
      const f = m.footprint;
      // Only footprints move; a drag on anything else does nothing until the release.
      if (!f) return;
      const at = this.toMm(e.x, e.y);
      const x = round(at.x - f.grab.x);
      const y = round(at.y - f.grab.y);
      f.last = { x, y };
      this.preview(f.id, x, y);
    } else if (m.kind === 'box') {
      if (!m.dragging) {
        if (Math.hypot(e.x - m.startPx.x, e.y - m.startPx.y) < DRAG_THRESHOLD) return;
        m.dragging = true;
        // Without a modifier the box starts from nothing, as KiCad's does.
        if (m.mode === 'replace') this.store.select([]);
      }
      this.store.selectionBox.set({ from: m.start, to: this.toMm(e.x, e.y), crossing: isCrossing(m.startPx, e) });
    } else if (m.kind === 'measure' || m.kind === 'localRatsnest') {
      if (Math.hypot(e.x - m.startPx.x, e.y - m.startPx.y) >= DRAG_THRESHOLD) m.dragging = true;
    }
  }

  /** Draws the dragged footprint with its anchor at `(x, y)` mm, over the board as it is. */
  private preview(id: string, x: number, y: number): void {
    try {
      this.viewer.preview_move(id, x, y);
    } catch {
      // The footprint went away under the drag (an agent deleted it, or a snapshot replaced
      // the board), or the board refuses the move (off its range): drop the drag.
      const there = this.viewer.footprints().some((f) => f.id === id);
      this.mode = { kind: 'idle' };
      this.rollBack();
      this.store.say(there ? 'The footprint can’t move there.' : 'The footprint being dragged is gone.');
      return;
    }
    if (this.isOnlySelected(id)) this.store.setPreview(x, y);
    this.store.invalidate();
  }

  /** Draws the group and every member moved by `(dx, dy)` mm over the board as it is. The
   * viewer expands the group as `move_group` does, so the preview is what the drop commits. */
  private previewGroup(id: string, dx: number, dy: number): void {
    try {
      this.viewer.preview_items(JSON.stringify([id]), dx, dy);
    } catch {
      const there = this.isGroup(id);
      this.mode = { kind: 'idle' };
      this.rollBack();
      this.store.say(there ? 'The group can’t move there.' : 'The group being dragged is gone.');
      return;
    }
    this.store.invalidate();
  }

  /** The board changed under a drag: the preview is drawn again where the pointer has it. */
  private boardChanged(): void {
    const m = this.mode;
    if (m.kind !== 'item' || !m.dragging) return;
    if (m.group?.last) this.previewGroup(m.group.id, m.group.last.x, m.group.last.y);
    else if (m.footprint?.last) this.preview(m.footprint.id, m.footprint.last.x, m.footprint.last.y);
  }

  /** Whether the item mode has a drag with somewhere to drop. */
  private static moving(m: Mode): boolean {
    return m.kind === 'item' && m.dragging && Boolean(m.group?.last ?? m.footprint?.last);
  }

  up(e: { x: number; y: number }): void {
    const m = this.mode;
    this.mode = { kind: 'idle' };
    if (m.kind === 'measure') {
      // KiCad's tool takes a drag as well as two clicks: the release ends the ruler.
      if (m.dragging && get(this.store.measure.ruler)?.fixed === false) this.store.measure.click(e.x, e.y);
    } else if (m.kind === 'localRatsnest') {
      if (!m.dragging) this.store.localRatsnest.click(m.startPx.x, m.startPx.y);
    } else if (m.kind === 'box') {
      if (!m.dragging) {
        this.click(m.candidates, m.startPx, m.mode);
        return;
      }
      this.store.selectionBox.set(null);
      const to = this.toMm(e.x, e.y);
      const crossing = isCrossing(m.startPx, e);
      this.store.select(this.viewer.items_in_box(m.start.x, m.start.y, to.x, to.y, crossing), m.mode);
    } else if (m.kind === 'item') {
      const g = m.group;
      if (m.dragging && g?.last) {
        // The group stays selected, as the click on its member selected it.
        if (!get(this.store.selection).includes(g.id)) {
          this.store.select([g.id], 'replace', m.candidates.items[0]?.from ?? null);
        }
        void this.commitGroup(g.id, g.last.x, g.last.y, g.revision);
        return;
      }
      const f = m.footprint;
      if (m.dragging && f?.last) {
        // The item dragged stays selected: the pad, when a pad's footprint was moved.
        const first = m.candidates.items[0];
        const moved = m.onSelection ?? first.id;
        if (!get(this.store.selection).includes(moved)) {
          this.store.select([moved], 'replace', first.from ?? null);
        }
        if (this.isOnlySelected(f.id)) this.store.setPreview(f.last.x, f.last.y);
        void this.commit(f.id, f.last.x, f.last.y, f.revision);
        return;
      }
      this.click(m.candidates, m.startPx);
    }
  }

  private isOnlySelected(id: string): boolean {
    const selected = get(this.store.selection);
    return selected.length === 1 && selected[0] === id;
  }

  /** A click selects the one item KiCad would, or opens the pick list where it would ask; the
   * modifiers say what that does to the selection. */
  private click(candidates: Candidates, at: { x: number; y: number }, mode: SelectMode = 'replace'): void {
    let { items, more } = candidates;
    if (mode === 'remove') {
      // Only what is selected can go.
      const selected = new Set(get(this.store.selection));
      const chosen = items.filter((c) => selected.has(c.id));
      items = chosen.length > 0 ? chosen : more.filter((c) => selected.has(c.id));
      more = [];
    }
    if (items.length > 1) this.store.offerChoices({ items, more }, at, mode);
    else if (items.length === 1) this.store.select([items[0].id], mode, items[0].from ?? null);
    // A click on nothing with a modifier leaves the selection.
    else if (mode === 'replace') this.store.select([]);
  }

  /** Abandons a drag, as when the pointer is cancelled. */
  cancel(): void {
    if (PointerController.moving(this.mode)) this.rollBack();
    this.store.selectionBox.set(null);
    this.mode = { kind: 'idle' };
  }

  /** Esc: abandons a footprint or group drag, as KiCad's move tool does, or a selection box,
   * and gives whether there was one. Without either the key is left to the rest of the app. */
  escape(): boolean {
    const boxing = this.mode.kind === 'box' && this.mode.dragging;
    if (!boxing && !PointerController.moving(this.mode)) return false;
    this.cancel();
    return true;
  }

  private async commit(id: string, x: number, y: number, revision: number): Promise<void> {
    try {
      // An R during the drag made a revision of this client's own: the drop expects it.
      const expected = await this.store.revisionAfterOwn(revision);
      const result = (await this.store.move(id, x, y, expected)) as { changed?: unknown[] } | undefined;
      // A move that changed nothing sends no change set to supersede the preview.
      if (result?.changed && result.changed.length === 0) this.rollBack();
    } catch (e) {
      this.rollBack();
      this.store.fail(e);
    }
  }

  private async commitGroup(id: string, dx: number, dy: number, revision: number): Promise<void> {
    try {
      const expected = await this.store.revisionAfterOwn(revision);
      const result = (await this.store.moveGroup(id, dx, dy, expected)) as { changed?: unknown[] } | undefined;
      if (result?.changed && result.changed.length === 0) this.rollBack();
    } catch (e) {
      this.rollBack();
      this.store.fail(e);
    }
  }

  private rollBack(): void {
    this.viewer.end_preview();
    this.store.refresh();
  }

  /** The wheel zooms at the cursor. */
  wheel(x: number, y: number, deltaY: number): void {
    // The pick list belongs to the point clicked, which the zoom moves.
    this.store.closeChoices();
    this.viewer.zoom_at(x, y, Math.exp(-deltaY * 0.0015));
    this.store.invalidate();
  }
}
