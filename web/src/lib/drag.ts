// SPDX-License-Identifier: GPL-3.0-or-later
// Pointer handling for the board: select, drag a footprint, pan and zoom.
import type { BoardStore, ViewerLike } from './stores';

/** Pixels the pointer must travel before a press becomes a drag. */
const DRAG_THRESHOLD = 3;

export interface PressEvent {
  x: number;
  y: number;
  button: number;
  space: boolean;
}

type Mode =
  | { kind: 'idle' }
  | { kind: 'pan'; x: number; y: number }
  | {
      kind: 'footprint';
      id: string;
      startPx: { x: number; y: number };
      /** Where the pointer is from the footprint's anchor, in mm, at the press. */
      grab: { x: number; y: number };
      /** The revision the user saw at the press; the move is conditional on it. */
      revision: number;
      dragging: boolean;
      last: { x: number; y: number } | null;
    }
  | { kind: 'background'; startPx: { x: number; y: number }; dragging: boolean };

/** Rounds to 0.001 mm (a micrometre), which is finer than any grid and drops float noise. */
const round = (v: number) => Math.round(v * 1000) / 1000;

export class PointerController {
  private mode: Mode = { kind: 'idle' };

  constructor(
    private readonly viewer: ViewerLike,
    private readonly store: BoardStore,
  ) {}

  down(e: PressEvent): void {
    if (e.button === 1 || (e.button === 0 && e.space)) {
      this.mode = { kind: 'pan', x: e.x, y: e.y };
      return;
    }
    if (e.button !== 0) return;
    const id = this.viewer.pick(e.x, e.y);
    const fp = id === undefined ? undefined : this.viewer.footprints().find((f) => f.id === id);
    if (!fp) {
      this.mode = { kind: 'background', startPx: { x: e.x, y: e.y }, dragging: false };
      return;
    }
    const at = this.toMm(e.x, e.y);
    this.mode = {
      kind: 'footprint',
      id: fp.id,
      startPx: { x: e.x, y: e.y },
      grab: { x: at.x - fp.x, y: at.y - fp.y },
      revision: this.store.expectedRevision(),
      dragging: false,
      last: null,
    };
  }

  /** The board point under a pixel, with the camera as it is now (it can zoom mid-drag). */
  private toMm(px: number, py: number): { x: number; y: number } {
    const o = this.viewer.to_screen(0, 0);
    const scale = this.viewer.to_screen(1, 0)[0] - o[0] || 1;
    return { x: (px - o[0]) / scale, y: (py - o[1]) / scale };
  }

  move(e: { x: number; y: number }): void {
    const m = this.mode;
    if (m.kind === 'pan') {
      this.viewer.pan(e.x - m.x, e.y - m.y);
      m.x = e.x;
      m.y = e.y;
      this.store.invalidate();
    } else if (m.kind === 'footprint') {
      if (!m.dragging && Math.hypot(e.x - m.startPx.x, e.y - m.startPx.y) < DRAG_THRESHOLD) return;
      m.dragging = true;
      const at = this.toMm(e.x, e.y);
      const x = round(at.x - m.grab.x);
      const y = round(at.y - m.grab.y);
      m.last = { x, y };
      try {
        this.viewer.preview_move(m.id, x, y);
      } catch {
        // The footprint went away under the drag (an agent deleted it, or a snapshot replaced
        // the board): drop the drag.
        this.mode = { kind: 'idle' };
        this.rollBack();
        this.store.say('The footprint being dragged is gone.');
        return;
      }
      this.store.setPreview(x, y);
      this.store.invalidate();
    } else if (m.kind === 'background') {
      if (Math.hypot(e.x - m.startPx.x, e.y - m.startPx.y) >= DRAG_THRESHOLD) m.dragging = true;
    }
  }

  up(_e: { x: number; y: number }): void {
    const m = this.mode;
    this.mode = { kind: 'idle' };
    if (m.kind === 'background') {
      if (!m.dragging) this.store.select(null);
    } else if (m.kind === 'footprint') {
      if (!m.dragging || !m.last) {
        this.store.select(m.id);
        return;
      }
      this.store.select(m.id);
      this.store.setPreview(m.last.x, m.last.y);
      void this.commit(m.id, m.last.x, m.last.y, m.revision);
    }
  }

  /** Abandons a drag, as when the pointer is cancelled. */
  cancel(): void {
    if (this.mode.kind === 'footprint' && this.mode.dragging) this.rollBack();
    this.mode = { kind: 'idle' };
  }

  private async commit(id: string, x: number, y: number, revision: number): Promise<void> {
    try {
      const result = (await this.store.move(id, x, y, revision)) as { changed?: unknown[] } | undefined;
      // A move that changed nothing sends no change set to supersede the preview.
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
    this.viewer.zoom_at(x, y, Math.exp(-deltaY * 0.0015));
    this.store.invalidate();
  }
}
