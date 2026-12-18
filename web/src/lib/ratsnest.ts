// Ported from KiCad: pcbnew/tools/board_inspection_tool.cpp (LocalRatsnestTool: the click handler, pads first and then footprints, and the finalize handler), pcbnew/tools/pcb_picker_tool.cpp (PCB_PICKER_TOOL::Main: Esc and another tool end it, a drag does nothing) @ 2608f6001b
// Deliberate differences: the click finds the first pad under it, then the first footprint, from the viewer's hits, where KiCad's selection tool can ask which one; it leaves the selection alone, where KiCad's selects what it switched. No cursor shape of KiCad's bullseye: the board's crosshair stands in.
// SPDX-License-Identifier: GPL-3.0-or-later

// KiCad's Local Ratsnest tool: a click on a pad switches its ratsnest lines, a click on a
// footprint switches all its pads, and a click on nothing puts every pad back. Leaving the tool
// puts them back too; another tool starting leaves them as they are. The switches live in the
// viewer, which says what each one does. Also how the net list names a missing connection,
// and the status bar's count.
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

/** One end of a missing connection as the list names it: a pad as `REF.PAD`, anything else by
 * its kind and the start of its id. */
export function endLabel(end: UnconnectedEnd): string {
  return end.ref || `${end.kind} ${end.id.slice(0, 8)}`;
}

/** A missing connection as the list reads it: `U103.1 to SW202.2, 6.45 mm`. */
export function unconnectedLabel(item: UnconnectedItem): string {
  return `${endLabel(item.from)} to ${endLabel(item.to)}, ${item.length_mm.toFixed(2)} mm`;
}

/** The status bar's words for the count: none while it is unknown. */
export function unconnectedStatus(count: number | null): string {
  if (count === null) return '';
  return count > 0 ? `${count} unconnected` : 'No missing connections';
}
