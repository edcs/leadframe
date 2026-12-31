// SPDX-License-Identifier: GPL-3.0-or-later
// The fixed set of items the paste timings copy, so the browser's figures and the server's are
// for the same paste: exactly PASTE_ITEMS top-level items, PASTE_FOOTPRINTS small footprints and
// the rest tracks and vias, each the nearest to the middle of the footprints' positions. A
// small footprint is a resistor, capacitor or inductor, by its reference (`R`, `C` or `L` and a
// number), which leaves out the board's large parts (on VCU118, the 2,104-pad FPGA U1), so one
// footprint doesn't stand for most of the paste. Tracks and vias are taken from the first 10000
// that `find` gives, in KiCad's order.
//
// Footprints come from `list_footprints` (over MCP) or the viewer's `footprints` (in the page),
// and tracks and vias from `find_items` or the viewer's `find`.

export const PASTE_ITEMS = 1000;
export const PASTE_FOOTPRINTS = 100;
export const SMALL = /^[RCL]\d+$/;

/**
 * The ids to copy and the point to copy them about, from every footprint (`{id, reference,
 * position_mm}`) and every track and via on the board.
 */
export function pasteSet(footprints, copper) {
  const xs = footprints.map((f) => f.position_mm.x);
  const ys = footprints.map((f) => f.position_mm.y);
  const middle = {
    x: (Math.min(...xs) + Math.max(...xs)) / 2,
    y: (Math.min(...ys) + Math.max(...ys)) / 2,
  };
  const near = (items, n) =>
    items
      .map((i) => ({ i, d: Math.hypot(i.position_mm.x - middle.x, i.position_mm.y - middle.y) }))
      .sort((a, b) => a.d - b.d || (a.i.id < b.i.id ? -1 : 1))
      .slice(0, n)
      .map(({ i }) => i.id);
  const small = footprints.filter((f) => SMALL.test(f.reference));
  const picked = near(small, PASTE_FOOTPRINTS);
  const tracks = near(copper, PASTE_ITEMS - picked.length);
  return { ids: [...picked, ...tracks], footprints: picked.length, copper: tracks.length, middle };
}

/** What a copy's text holds: footprints, their pads, and tracks, arcs and vias. */
export function described(text) {
  const count = (re) => (text.match(re) ?? []).length;
  return {
    bytes: text.length,
    footprints: count(/^\t\(footprint\b/gm),
    pads: count(/^\t\t\(pad\b/gm),
    tracks: count(/^\t\((segment|arc)\b/gm),
    vias: count(/^\t\(via\b/gm),
  };
}
