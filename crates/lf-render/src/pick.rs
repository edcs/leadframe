// Ported from KiCad: pcbnew/collectors.cpp (GENERAL_COLLECTOR::Inspect, the preferred-layer list and the second list appended after it), pcbnew/footprint.cpp (FOOTPRINT::HitTest, FOOTPRINT::GetCourtyard) @ 2608f6001b
// Deliberate differences: a footprint is picked only when something it drew is on a shown layer, where KiCad asks whether its layer and its side's footprint layer are visible. A footprint is hit inside its courtyard when it has a closed one, and inside the bounds of what it drew otherwise; KiCad tests the bounding box and then the convex hull. Among the hits, KiCad's selection tool may offer a disambiguation menu; this returns one answer: front footprints (on the active F.Cu) before back ones, and among those the one drawn last.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Picking the footprint under a point.

use lf_board::{Board, BoardChild, BoardItem, ItemId};
use lf_geom::Vector2I;

use crate::layers::LayerMask;
use crate::scene::{FootprintPick, Scene};
use crate::tessellate::Point;

/// The footprint under `at`, in board units, topmost first.
///
/// A footprint is under the point when the point is inside its courtyard (on its own side, or
/// the other side when its own has none), or, when it has no closed courtyard, inside the
/// bounds of everything the scene drew for it. With `F.Cu` the active layer, front footprints
/// come before back ones, as `GENERAL_COLLECTOR` lists items on the preferred layer first; on
/// the same side the footprint drawn last, the later one in the board, is on top. A footprint
/// that drew something, but nothing on a layer `mask` shows, can't be picked; one that drew
/// nothing at all has nothing to hide and still can.
pub fn pick_footprint(
    scene: &Scene,
    board: &Board,
    at: Vector2I,
    mask: &LayerMask,
) -> Option<ItemId> {
    let p = (f64::from(at.x), f64::from(at.y));
    let mut best: Option<(bool, ItemId)> = None;
    for child in &board.children {
        let BoardChild::Item(id) = child else {
            continue;
        };
        if !matches!(board.item(id), Some(BoardItem::Footprint(_))) {
            continue;
        }
        let Some(info) = scene.footprint_pick(id) else {
            continue;
        };
        if !hits(info, p) {
            continue;
        }
        let shown = scene
            .drawn_layers(id)
            .is_none_or(|layers| layers.is_empty() || layers.iter().any(|l| mask.shows(*l)));
        if !shown {
            continue;
        }
        // Later hits on the same side, or any front hit over a back one, take the lead.
        match best {
            Some((true, _)) if !info.front => {}
            _ => best = Some((info.front, *id)),
        }
    }
    best.map(|(_, id)| id)
}

fn hits(info: &FootprintPick, p: Point) -> bool {
    match &info.courtyard {
        Some(edges) => inside(edges, p),
        None => info
            .bounds
            .is_some_and(|[x0, y0, x1, y1]| p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1),
    }
}

/// Even-odd ray casting over a set of closed edges; points on an edge count as inside.
fn inside(edges: &[(Point, Point)], p: Point) -> bool {
    let mut odd = false;
    for &(a, b) in edges {
        if on_segment(a, b, p) {
            return true;
        }
        if (a.1 > p.1) != (b.1 > p.1) {
            let x = a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1);
            if p.0 < x {
                odd = !odd;
            }
        }
    }
    odd
}

fn on_segment(a: Point, b: Point, p: Point) -> bool {
    let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    let len = (b.0 - a.0).hypot(b.1 - a.1);
    cross.abs() <= 0.5 * len.max(1.0)
        && p.0 >= a.0.min(b.0) - 0.5
        && p.0 <= a.0.max(b.0) + 0.5
        && p.1 >= a.1.min(b.1) - 0.5
        && p.1 <= a.1.max(b.1) + 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_odd_leaves_a_hole() {
        let square = |x0: f64, s: f64| {
            let c = [(x0, x0), (x0 + s, x0), (x0 + s, x0 + s), (x0, x0 + s)];
            (0..4).map(move |k| (c[k], c[(k + 1) % 4]))
        };
        let edges: Vec<_> = square(0.0, 10.0).chain(square(4.0, 2.0)).collect();
        assert!(inside(&edges, (1.0, 1.0)));
        assert!(!inside(&edges, (5.0, 5.0)));
        assert!(!inside(&edges, (11.0, 5.0)));
        assert!(inside(&edges, (10.0, 5.0)));
    }
}
