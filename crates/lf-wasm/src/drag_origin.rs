// Ported from KiCad: pcbnew/tools/pcb_grid_helper.cpp (PCB_GRID_HELPER::BestDragOrigin, computeAnchors with aFrom: the anchors a move picks its items up by, and their ORIGIN, CORNER and OUTLINE kinds), pcbnew/tools/pcb_selection_tool.cpp (FilterCollectorForLockedItems, HasLockedDescendant, through lf_inspect's port) @ 97647cd
// Deliberate differences: KiCad's grid isn't ported, so the drag origin isn't rounded to it (setLayoutReference), and a footprint's centre anchor counts whenever it is away from the anchor, not only when more than a grid step away. A footprint's pads count by their box. A dimension is picked up by its two measured points, not its crossbar or its text, and a leader's or radial dimension's knee and text aren't anchors. A table, a drill map or chart, a barcode and a reference image are picked up by the corners, edge middles and centre of their boxes. A generator is picked up by its members, as a group is. KiCad's selection filter and high-contrast filter aren't ported: an item is picked up when one of its layers is shown, and a footprint always by its anchor.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where a move picks its items up, and whether it may move them.

use std::collections::HashSet;

use lf_board::{BoardItem, ItemId, ShapeKind};
use lf_geom::Vector2I;

use crate::inspect::{ids_of, shape_anchors};
use crate::replica::Replica;

/// How far, in CSS pixels, an origin or a corner must be from the pointer for a point of an
/// outline to take its place: `ToWorld( 50 )`.
const OUTLINE_MIN_PX: f64 = 50.0;

/// The anchors of the moving items: KiCad's origins and corners, and its points of outlines.
#[derive(Default)]
struct Anchors {
    near: Vec<Vector2I>,
    outline: Vec<Vector2I>,
}

/// `[x, y]` in page millimetres: the anchor of the items `ids` (a JSON array of IDs) that a
/// move picks up with the pointer at a canvas pixel, or the point under the pixel when they have
/// none.
pub fn drag_origin(replica: &Replica, ids: &str, px: f64, py: f64) -> Result<[f64; 2], String> {
    if !px.is_finite() || !py.is_finite() {
        return Err("a pixel was not finite".into());
    }
    let camera = replica.view_camera();
    let at = camera.viewport_to_board((px, py), replica.viewport());
    let mut anchors = Anchors::default();
    let mut seen = HashSet::new();
    for id in ids_of(replica.board(), ids)? {
        add(replica, &id, at, &mut anchors, &mut seen);
    }
    let distance =
        |p: &Vector2I| (f64::from(p.x) - f64::from(at.x)).hypot(f64::from(p.y) - f64::from(at.y));
    let nearest = |points: &[Vector2I]| {
        points
            .iter()
            .map(|p| (distance(p), *p))
            .min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let mut best = nearest(&anchors.near);
    let far = OUTLINE_MIN_PX * replica.pixel_ratio() * camera.iu_per_px;
    if let Some(outline) = nearest(&anchors.outline) {
        let min = best.map_or(f64::INFINITY, |b| b.0);
        if min > far && outline.0 < min {
            best = Some(outline);
        }
    }
    let p = best.map_or(at, |b| b.1);
    Ok([f64::from(p.x) / 1e6, f64::from(p.y) / 1e6])
}

/// Whether any of the items `ids` is one a move leaves alone for being locked.
pub fn holds_locked(replica: &Replica, ids: &str) -> Result<bool, String> {
    let board = replica.board();
    let inspector = replica.scene().inspector(board);
    Ok(ids_of(board, ids)?
        .iter()
        .any(|id| inspector.holds_locked(board, id)))
}

fn shown(replica: &Replica, id: &ItemId) -> bool {
    replica.board().item_layer_set(id).0 & replica.mask().layers.0 != 0
}

fn add(
    replica: &Replica,
    id: &ItemId,
    at: Vector2I,
    out: &mut Anchors,
    seen: &mut HashSet<ItemId>,
) {
    let board = replica.board();
    let Some(item) = board.item(id) else { return };
    if !seen.insert(*id) {
        return;
    }
    let inspector = replica.scene().inspector(board);
    let boxed = |id: &ItemId| inspector.fresh_bounding_box(board, id);
    match item {
        BoardItem::Footprint(fp) => {
            let position = fp.position();
            out.near.push(position);
            let other = |id: &ItemId| boxed(id).map(box_of);
            if let Some(body) = lf_board::item_box::footprint_box(board, fp, false, &other) {
                let centre = body.center();
                if centre != position {
                    out.near.push(centre);
                }
            }
            for pad in &fp.pads {
                if let Some(BoardItem::Pad(p)) = board.item(pad)
                    && shown(replica, pad)
                    && boxed(pad).is_some_and(|b| contains(b, at))
                {
                    out.near.push(p.position(Some(&fp.transform)));
                }
            }
            for point in &fp.points {
                if let Some(BoardItem::Point(p)) = board.item(point)
                    && shown(replica, point)
                {
                    out.near.push(p.position(Some(&fp.transform)));
                }
            }
        }
        BoardItem::Group(g) => {
            for member in &g.members {
                add(replica, member, at, out, seen);
            }
        }
        BoardItem::Generator(g) => {
            for member in &g.members {
                add(replica, member, at, out, seen);
            }
        }
        _ if !shown(replica, id) => {}
        BoardItem::Via(via) => out.near.push(via.position),
        BoardItem::Track(t) => {
            out.near.extend([t.start, t.end, middle(t.start, t.end)]);
        }
        BoardItem::Arc(a) => {
            let (start, end) = (a.track.start, a.track.end);
            let centre = lf_geom::arc::calc_arc_center(start, a.mid, end);
            out.near.extend([start, end, a.mid, centre]);
        }
        BoardItem::Shape(s) => shape(s, at, out),
        BoardItem::TextBox(t) => shape(&t.shape, at, out),
        BoardItem::Text(t) => out.near.push(t.text.pos),
        BoardItem::Point(p) => out.near.push(p.position(None)),
        BoardItem::Target(t) => out.near.push(t.pos),
        BoardItem::Dimension(d) => out.near.extend([d.start, d.end]),
        BoardItem::Zone(z) => {
            let chains = z.outline.polys.iter().flatten();
            for chain in chains {
                out.near.extend_from_slice(&chain.points);
                outline_point(&chain.points, at, out);
            }
        }
        BoardItem::Table(_)
        | BoardItem::DrillChart(_)
        | BoardItem::DrillMap(_)
        | BoardItem::Barcode(_)
        | BoardItem::ReferenceImage(_) => {
            if let Some(b) = boxed(id).map(box_of) {
                let (a, c) = (b.origin, b.end());
                let corners = [a, Vector2I::new(c.x, a.y), c, Vector2I::new(a.x, c.y)];
                out.near.push(b.center());
                for i in 0..4 {
                    out.near
                        .extend([corners[i], middle(corners[i], corners[(i + 1) % 4])]);
                }
            }
        }
        BoardItem::Pad(p) => {
            let transform = inspector.owner(id).and_then(|o| match board.item(o) {
                Some(BoardItem::Footprint(fp)) => Some(fp.transform),
                _ => None,
            });
            out.near.push(p.position(transform.as_ref()));
        }
        BoardItem::Field(_) | BoardItem::Constraint(_) => {}
    }
}

/// `handleShape`: a circle's and an ellipse's quadrants are outline points, as is the point of a
/// polygon's outline nearest the pointer; the rest are origins and corners.
fn shape(s: &lf_board::Shape, at: Vector2I, out: &mut Anchors) {
    let mut points = Vec::new();
    shape_anchors(&mut points, s, None);
    match s.kind {
        ShapeKind::Circle | ShapeKind::Ellipse if !points.is_empty() => {
            out.near.push(points.remove(0));
            out.outline.extend(points);
        }
        ShapeKind::Poly => {
            for i in 0..s.poly.outline_count() {
                outline_point(&s.poly.outline(i).points, at, out);
            }
            out.near.extend(points);
        }
        _ => out.near.extend(points),
    }
}

/// Adds the point of a closed outline nearest `at`.
fn outline_point(corners: &[Vector2I], at: Vector2I, out: &mut Anchors) {
    let nearest = (0..corners.len())
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % corners.len()]);
            let (ax, ay) = (f64::from(a.x), f64::from(a.y));
            let (dx, dy) = (f64::from(b.x) - ax, f64::from(b.y) - ay);
            let along = (f64::from(at.x) - ax) * dx + (f64::from(at.y) - ay) * dy;
            let t = (along / (dx * dx + dy * dy).max(1.0)).clamp(0.0, 1.0);
            let (x, y) = (ax + t * dx, ay + t * dy);
            let d = (x - f64::from(at.x)).hypot(y - f64::from(at.y));
            (d, Vector2I::new(x.round() as i32, y.round() as i32))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    out.outline.extend(nearest.map(|(_, p)| p));
}

fn middle(a: Vector2I, b: Vector2I) -> Vector2I {
    Vector2I::new(
        ((i64::from(a.x) + i64::from(b.x)) / 2) as i32,
        ((i64::from(a.y) + i64::from(b.y)) / 2) as i32,
    )
}

fn box_of([x0, y0, x1, y1]: [f64; 4]) -> lf_geom::Box2I {
    lf_geom::Box2I::new(
        Vector2I::new(x0 as i32, y0 as i32),
        Vector2I::new((x1 - x0) as i32, (y1 - y0) as i32),
    )
}

fn contains([x0, y0, x1, y1]: [f64; 4], p: Vector2I) -> bool {
    (x0..=x1).contains(&f64::from(p.x)) && (y0..=y1).contains(&f64::from(p.y))
}
