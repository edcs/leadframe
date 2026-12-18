// SPDX-License-Identifier: GPL-3.0-or-later
// The measure tool, KiCad's (pcb_viewer_tools.cpp, MeasureTool): a click sets the start, the
// end follows the pointer, and a second click fixes it. Both ends snap to item anchors. The
// numbers are the core's `measure`, in the frame the user chose.
//
// Ported from KiCad: pcbnew/tools/pcb_viewer_tools.cpp (MeasureTool: Shift turns anchor snap
// off and sets the angle snap), include/preview_items/two_point_geom_manager.h (SetEnd),
// libs/kimath/include/geometry/geometry_utils.h (GetVectorSnapped45) @ 2608f6001b
// Deliberate differences: no grid snap; the second click takes the same constrained end the
// pointer shows, where KiCad's keeps the last motion's end.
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

/** KiCad's `GetVectorSnapped45`: the vector put onto the nearest 0, 45 or 90 degree line. The
 * length is not kept: a coordinate is zeroed, or set equal to the other's size, so a ruler
 * along 45 degrees is as long on each axis as the pointer's larger offset. */
export function snapped45(v: Point): Point {
  const ax = Math.abs(v.x);
  const ay = Math.abs(v.y);
  if (ax > ay * 2) return { x: v.x, y: 0 };
  if (ay > ax * 2) return { x: 0, y: v.y };
  if (ax > ay) return { x: v.x, y: Math.sign(v.y || 1) * ax };
  return { x: Math.sign(v.x || 1) * ay, y: v.y };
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
  /** Shift is held: the end is constrained to 45 degrees and nothing snaps to anchors. */
  private shift = false;
  /** The pointer's last canvas pixel, to redraw the ruler when Shift changes. */
  private last: { x: number; y: number } | null = null;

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

  /** Shift went down or up. The ruler being drawn follows at once, as KiCad's does on the
   * modifier change. */
  setShift(shift: boolean): void {
    if (shift === this.shift) return;
    this.shift = shift;
    if (this.last) this.move(this.last.x, this.last.y);
  }

  /** A click at a canvas pixel: the start of a ruler, or the end of the one being drawn. */
  click(px: number, py: number): void {
    if (!get(this.active)) return;
    this.last = { x: px, y: py };
    const p = this.point(px, py);
    if (!p) return;
    const r = get(this.ruler);
    if (r && !r.fixed) this.ruler.set(this.measured(r.from, this.constrained(r.from, p), true));
    else this.ruler.set(this.measured(p, p, false));
  }

  /** The pointer moved: the end of a ruler being drawn follows it. */
  move(px: number, py: number): void {
    this.last = { x: px, y: py };
    const r = get(this.ruler);
    if (!get(this.active) || !r || r.fixed) return;
    const p = this.point(px, py);
    if (p) this.ruler.set(this.measured(r.from, this.constrained(r.from, p), false));
  }

  /** With Shift held, the end on the nearest 45 degree line from the start. */
  private constrained(from: Point, to: Point): Point {
    if (!this.shift) return to;
    const v = snapped45({ x: to.x - from.x, y: to.y - from.y });
    return { x: from.x + v.x, y: from.y + v.y };
  }

  /** The point under a pixel: the anchor near it, or with Shift held (KiCad's snap off) the
   * board point itself, in page millimetres. Space puts the local origin here too. */
  snappedAt(px: number, py: number, shift = this.shift): Point | null {
    return this.point(px, py, shift);
  }

  private point(px: number, py: number, shift = this.shift): Point | null {
    try {
      const snapped = shift ? undefined : this.viewer.snap(px, py, SNAP_RADIUS_PX * this.pixelRatio());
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
