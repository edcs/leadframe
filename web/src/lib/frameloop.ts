// SPDX-License-Identifier: GPL-3.0-or-later
// The animation-frame work of the board canvas: draw when the picture changed, and give the
// net-name layout a slice of time while it has work pending.

export interface FrameViewer {
  render(): void;
  step(budgetMs: number): number;
}

export class FrameLoop {
  /** The picture changed: draw it on the next frame. */
  dirty = true;
  /** A view or board change may have left net names to lay out: keep stepping until idle. */
  pending = true;
  /** Told how long each render took. */
  onRender: (ms: number) => void = () => {};

  constructor(
    private readonly current: () => FrameViewer | null,
    private readonly budgetMs: number,
  ) {}

  /** The view or the board changed: draw, and step the name job. */
  mark(): void {
    this.dirty = true;
    this.pending = true;
  }

  tick(): void {
    const viewer = this.current();
    if (!viewer) return;
    if (this.dirty) {
      this.dirty = false;
      const t = performance.now();
      viewer.render();
      this.onRender(performance.now() - t);
    }
    if (this.pending) {
      // Called on the viewer itself, not a saved reference: the zoom sweep wraps
      // `viewer.step` to time it, and a bound copy would hide the calls from it.
      let r: number;
      try {
        r = viewer.step(this.budgetMs);
      } catch (e) {
        // Stop stepping, so one failure is logged once rather than thrown every frame.
        this.pending = false;
        console.error('step failed', e);
        return;
      }
      if (r === 0) this.pending = false;
      else if (r === 2) this.dirty = true;
    }
  }
}
