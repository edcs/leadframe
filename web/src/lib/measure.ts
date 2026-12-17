// SPDX-License-Identifier: GPL-3.0-or-later
// The measure tool, KiCad's (pcb_viewer_tools.cpp, MeasureTool): a click sets the start, the
// end follows the pointer, and a second click fixes it. Both ends snap to item anchors. The
// numbers are the core's `measure`, in the frame the user chose.
import { get, writable, type Readable } from 'svelte/store';

import type { Delta, Frame, Measured } from './api';
import { frameJson, type Point } from './frame';

/** KiCad's snap reach, `SNAP_SCREEN_RADIUS`, in CSS pixels. */
export const SNAP_RADIUS_PX = 25;

/** What the tool needs from the viewer. */
export interface MeasureViewer {
  snap(px: number, py: number, radiusPx: number): { x: number; y: number; id: string } | undefined;
  cursor(px: number, py: number, frameJson: string): Point;
  to_frame(x: number, y: number, frameJson: string): Point;
  measure(fromJson: string, toJson: string, frameJson: string): Measured;
}

export interface Ruler {
  /** The ends, in page millimetres. */
  from: Point;
  to: Point;
  /** False while the end follows the pointer. */
  fixed: boolean;
  /** Between the ends, in the frame; null if the core couldn't measure. */
  delta: Delta | null;
}

export class MeasureTool {
  readonly active = writable(false);
  readonly ruler = writable<Ruler | null>(null);

  constructor(
    private readonly viewer: MeasureViewer,
    private readonly frame: Readable<Frame>,
    /** Device pixels per CSS pixel, for the snap reach. */
    private readonly pixelRatio: () => number,
  ) {
    // The readout follows a change of frame.
    frame.subscribe(() => {
      const r = get(this.ruler);
      if (r) this.ruler.set(this.measured(r.from, r.to, r.fixed));
    });
  }

  start(): void {
    this.active.set(true);
  }

  /** Leaves the tool, and its ruler with it. */
  leave(): void {
    this.ruler.set(null);
    this.active.set(false);
  }

  toggle(): void {
    if (get(this.active)) this.leave();
    else this.start();
  }

  /** Esc, as KiCad's tool takes it: a ruler being drawn is dropped, else the tool is left.
   * False when the tool is off, so the key goes on to the selection. */
  escape(): boolean {
    if (!get(this.active)) return false;
    const r = get(this.ruler);
    if (r && !r.fixed) this.ruler.set(null);
    else this.leave();
    return true;
  }

  /** A click at a canvas pixel: the start of a ruler, or the end of the one being drawn. */
  click(px: number, py: number): void {
    if (!get(this.active)) return;
    const p = this.point(px, py);
    if (!p) return;
    const r = get(this.ruler);
    if (r && !r.fixed) this.ruler.set(this.measured(r.from, p, true));
    else this.ruler.set(this.measured(p, p, false));
  }

  /** The pointer moved: the end of a ruler being drawn follows it. */
  move(px: number, py: number): void {
    const r = get(this.ruler);
    if (!get(this.active) || !r || r.fixed) return;
    const p = this.point(px, py);
    if (p) this.ruler.set(this.measured(r.from, p, false));
  }

  /** The anchor near a pixel, or the board point under it, in page millimetres. */
  private point(px: number, py: number): Point | null {
    try {
      const snapped = this.viewer.snap(px, py, SNAP_RADIUS_PX * this.pixelRatio());
      if (snapped) return { x: snapped.x, y: snapped.y };
      const at = this.viewer.cursor(px, py, '');
      return { x: at.x, y: at.y };
    } catch {
      return null;
    }
  }

  private measured(from: Point, to: Point, fixed: boolean): Ruler {
    const frame = frameJson(get(this.frame));
    let delta: Delta | null = null;
    try {
      const end = (p: Point) => {
        const f = this.viewer.to_frame(p.x, p.y, frame);
        return JSON.stringify([f.x, f.y]);
      };
      delta = this.viewer.measure(end(from), end(to), frame).anchors;
    } catch {
      // A frame the board can't place a point in: no numbers.
    }
    return { from, to, fixed, delta };
  }
}

/** The readout's rows, as KiCad's ruler lists them: the offsets, the length, the angle. */
export function formatDelta(d: Delta): { name: string; value: string }[] {
  // A value that rounds to nothing shows no sign.
  const fixed = (v: number, digits: number) => (Math.abs(v) < 0.5 * 10 ** -digits ? 0 : v).toFixed(digits);
  const mm = (v: number) => `${fixed(v, 4)} mm`;
  return [
    { name: 'dx', value: mm(d.dx) },
    { name: 'dy', value: mm(d.dy) },
    { name: 'Distance', value: mm(d.distance) },
    { name: 'Angle', value: `${fixed(d.angle_deg, 2)}°` },
  ];
}
