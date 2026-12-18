// Ported from KiCad: pcbnew/tools/board_inspection_tool.cpp (LocalRatsnestTool: the click handler, pads first and then footprints, and the finalize handler), pcbnew/tools/pcb_picker_tool.cpp (PCB_PICKER_TOOL::Main: Esc and another tool end it, a drag does nothing) @ 2608f6001b
// Deliberate differences: the click finds the first pad under it, then the first footprint, from the viewer's hits, where KiCad's selection tool can ask which one; it leaves the selection alone, where KiCad's selects what it switched. No cursor shape of KiCad's bullseye: the board's crosshair stands in.
// SPDX-License-Identifier: GPL-3.0-or-later

// KiCad's Local Ratsnest tool: a click on a pad switches its ratsnest lines, a click on a
// footprint switches all its pads, and a click on nothing puts every pad back. Leaving the tool
// puts them back too; another tool starting leaves them as they are. The switches live in the
// viewer, which says what each one does. Also how the net list names a missing connection,
// and the box the view shows it in.
import { get, writable } from 'svelte/store';

import type { UnconnectedEnd, UnconnectedItem } from './api';
import type { HitSummary } from './selection';

/** What the tool needs from the viewer. */
export interface LocalRatsnestViewer {
  hits(px: number, py: number): HitSummary[];
  toggle_local_ratsnest(id: string | null): void;
}

export class LocalRatsnestTool {
  readonly active = writable(false);

  constructor(
    private readonly viewer: LocalRatsnestViewer,
    /** Called when the picture changed. */
    private readonly changed: () => void,
  ) {}

  start(): void {
    this.active.set(true);
  }

  /** Leaves the tool, as Esc or its button does: every pad goes back. */
  leave(): void {
    this.active.set(false);
    this.putBack();
  }

  /** Ends the tool for another, as KiCad's does when a tool is activated: the pads keep their
   * switches. */
  end(): void {
    this.active.set(false);
  }

  toggle(): void {
    if (get(this.active)) this.leave();
    else this.start();
  }

  /** Esc leaves the tool. False when it is off, so the key goes on to the selection. */
  escape(): boolean {
    if (!get(this.active)) return false;
    this.leave();
    return true;
  }

  /** A click at a canvas pixel: the pad under it switches, or failing that the footprint, or
   * on nothing every pad goes back. */
  click(px: number, py: number): void {
    if (!get(this.active)) return;
    let hits: HitSummary[];
    try {
      hits = this.viewer.hits(px, py);
    } catch {
      hits = [];
    }
    const hit = hits.find((h) => h.kind === 'pad') ?? hits.find((h) => h.kind === 'footprint');
    this.viewer.toggle_local_ratsnest(hit?.id ?? null);
    this.changed();
  }

  private putBack(): void {
    this.viewer.toggle_local_ratsnest(null);
    this.changed();
  }
}

/** The narrowest a missing connection's view is, in mm: one with both ends on one spot still
 * shows what is round it. */
export const MIN_BOX_MM = 5;

/** One end of a missing connection as the list names it: a pad as `REF.PAD`, anything else by
 * its kind and the start of its id. */
export function endLabel(end: UnconnectedEnd): string {
  return end.ref || `${end.kind} ${end.id.slice(0, 8)}`;
}

/** A missing connection as the list reads it: `U103.1 to SW202.2, 6.45 mm`. */
export function unconnectedLabel(item: UnconnectedItem): string {
  return `${endLabel(item.from)} to ${endLabel(item.to)}, ${item.length_mm.toFixed(2)} mm`;
}

/** The box round both ends of a missing connection, in page mm, as `[x1, y1, x2, y2]`, at
 * least `MIN_BOX_MM` across each way and centred on the ends. */
export function unconnectedBox(item: UnconnectedItem): [number, number, number, number] {
  const a = item.from.position_mm;
  const b = item.to.position_mm;
  const cx = (a.x + b.x) / 2;
  const cy = (a.y + b.y) / 2;
  const w = Math.max(Math.abs(b.x - a.x), MIN_BOX_MM) / 2;
  const h = Math.max(Math.abs(b.y - a.y), MIN_BOX_MM) / 2;
  return [cx - w, cy - h, cx + w, cy + h];
}
