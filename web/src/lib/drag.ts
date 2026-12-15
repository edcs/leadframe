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
      startMm: { x: number; y: number };
      /** Pixels per millimetre, read once at the press. */
      scale: number;
      dragging: boolean;
      last: { x: number; y: number } | null;
    }
  | { kind: 'background'; startPx: { x: number; y: number }; dragging: boolean };

/** Millimetres to two decimals of a micrometre: enough, and free of float noise. */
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
    const origin = this.viewer.to_screen(0, 0);
    const unit = this.viewer.to_screen(1, 0);
    this.mode = {
      kind: 'footprint',
      id: fp.id,
      startPx: { x: e.x, y: e.y },
      startMm: { x: fp.x, y: fp.y },
      scale: unit[0] - origin[0] || 1,
      dragging: false,
      last: null,
    };
  }

  move(e: { x: number; y: number }): void {
    const m = this.mode;
    if (m.kind === 'pan') {
      this.viewer.pan(e.x - m.x, e.y - m.y);
      m.x = e.x;
      m.y = e.y;
      this.store.invalidate();
    } else if (m.kind === 'footprint') {
      const dx = e.x - m.startPx.x;
      const dy = e.y - m.startPx.y;
      if (!m.dragging && Math.hypot(dx, dy) < DRAG_THRESHOLD) return;
      m.dragging = true;
      const x = round(m.startMm.x + dx / m.scale);
      const y = round(m.startMm.y + dy / m.scale);
      m.last = { x, y };
      this.viewer.preview_move(m.id, x, y);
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
      void this.commit(m.id, m.last.x, m.last.y);
    }
  }

  /** Abandons a drag, as when the pointer is cancelled. */
  cancel(): void {
    if (this.mode.kind === 'footprint' && this.mode.dragging) this.rollBack();
    this.mode = { kind: 'idle' };
  }

  private async commit(id: string, x: number, y: number): Promise<void> {
    try {
      const result = (await this.store.move(id, x, y)) as { changed?: unknown[] } | undefined;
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
