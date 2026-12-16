// Ported from KiCad: pcbnew/collectors.cpp (GENERAL_COLLECTOR::Inspect and Collect, through lf_inspect's hit test), pcbnew/tools/pcb_selection_tool.cpp (selectPoint: the footprints among the hits) @ 2608f6001b
// Deliberate differences: KiCad's selection tool may offer a disambiguation menu among the hits; this returns one answer: the footprint drawn last among those on the active F.Cu, or failing those, the one drawn last among the rest. The hit test is `lf_inspect`'s, with its own differences.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Picking the footprint under a point.

use lf_board::{Board, BoardItem, ItemId, PcbLayerId};
use lf_geom::Vector2I;
use lf_inspect::HitOptions;

use crate::layers::LayerMask;
use crate::scene::Scene;

/// The footprint under `at`, in board units, topmost first.
///
/// The scene's index hit tests the point with `F.Cu` active and `mask`'s layers shown. A
/// footprint is under the point inside its bounding box (without text) and its hull, as
/// `FOOTPRINT::HitTest` and `HitTestAccurate` read it. Footprints on `F.Cu` come before the
/// rest, as `GENERAL_COLLECTOR` lists items on the preferred layer first; among those the one
/// drawn last, the later one in the board, is on top. A footprint with children, none of them
/// on a layer `mask` shows, can't be picked; one with no children still can.
pub fn pick_footprint(
    scene: &Scene,
    board: &Board,
    at: Vector2I,
    mask: &LayerMask,
) -> Option<ItemId> {
    let opts = HitOptions {
        visible: mask.layers.seq().into_iter().collect(),
        active_layer: PcbLayerId::F_CU,
        tolerance_iu: 0,
    };
    scene
        .inspector(board)
        .hits(board, at, &opts)
        .into_iter()
        .filter(|hit| matches!(board.item(&hit.id), Some(BoardItem::Footprint(_))))
        .reduce(|top, hit| {
            if top.on_active_layer && !hit.on_active_layer {
                top
            } else {
                hit
            }
        })
        .map(|hit| hit.id)
}
