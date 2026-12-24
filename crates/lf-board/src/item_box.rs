// Ported from KiCad: pcbnew/footprint.cpp (FOOTPRINT::GetBoundingBox( bool )), pcbnew/pcb_group.cpp (PCB_GROUP::GetBoundingBox), pcbnew/pcb_shape.cpp (PCB_SHAPE::rebakeFromTransform, for a footprint's shape under a unit-scale transform) @ 717864d
// Deliberate differences: a box lf-board can't work out (text, a text box, a zone, a point, a barcode, a table, an image, a dimension, a shape under a scaled transform, an ellipse in a footprint) comes from the caller (`other`). A footprint's reference and value count as visible whenever their own flag says so, as the board's layer visibility isn't known here. A footprint with no drawings, pads or zones has its box from `other`. A group or footprint with no boxes at all has none, where KiCad gives an empty box.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `GetBoundingBox()` of footprints and groups, built from their children's own boxes.

use lf_geom::{Box2I, TransformTrs, Vector2I};

use crate::bounding_box::bounding_box;
use crate::pcb_field::FieldId;
use crate::pcb_shape::ShapeKind;
use crate::{Board, BoardItem, Footprint, ItemId, PcbLayerId, Shape};

/// `pcbIUScale.mmToIU( 0.25 )`.
const QUARTER_MM: i64 = 250_000;

/// Left, top, right and bottom, in 64 bits.
#[derive(Clone, Copy)]
struct Edges(i64, i64, i64, i64);

impl Edges {
    fn of(b: &Box2I) -> Edges {
        let (x, y) = (i64::from(b.origin.x), i64::from(b.origin.y));
        Edges(x, y, x + i64::from(b.size.x), y + i64::from(b.size.y))
    }

    fn merge(self, o: Edges) -> Edges {
        Edges(
            self.0.min(o.0),
            self.1.min(o.1),
            self.2.max(o.2),
            self.3.max(o.3),
        )
    }

    fn inflate(self, by: i64) -> Edges {
        Edges(self.0 - by, self.1 - by, self.2 + by, self.3 + by)
    }

    fn into_box(self) -> Box2I {
        let c = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        Box2I::new(
            Vector2I::new(c(self.0), c(self.1)),
            Vector2I::new(c(self.2 - self.0), c(self.3 - self.1)),
        )
    }
}

fn merge(a: Option<Edges>, b: Option<Box2I>) -> Option<Edges> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.merge(Edges::of(&b))),
        (None, Some(b)) => Some(Edges::of(&b)),
        (a, None) => a,
    }
}

/// A footprint's shape as the board holds it (`rebakeFromTransform`), for a transform of unit
/// scale: each point through the transform, a rectangle only when the turn is a multiple of
/// 90°. `None` for anything else, and for an ellipse or a polygon with arcs.
pub fn placed_shape(shape: &Shape, t: &TransformTrs) -> Option<Shape> {
    if !t.has_unit_scale() {
        return None;
    }
    let mut s = shape.clone();
    match shape.kind {
        ShapeKind::Segment | ShapeKind::Circle => {
            s.start = t.apply(shape.start);
            s.end = t.apply(shape.end);
        }
        ShapeKind::Bezier => {
            s.start = t.apply(shape.start);
            s.end = t.apply(shape.end);
            s.bezier_c1 = t.apply(shape.bezier_c1);
            s.bezier_c2 = t.apply(shape.bezier_c2);
        }
        ShapeKind::Arc => {
            s.set_arc_geometry(
                t.apply(shape.start),
                t.apply(shape.arc_mid),
                t.apply(shape.end),
            );
        }
        ShapeKind::Rectangle => {
            if t.rotate.0.rem_euclid(90.0) != 0.0 {
                return None;
            }
            let (a, b) = (shape.start, shape.end);
            let corners =
                [a, Vector2I::new(b.x, a.y), b, Vector2I::new(a.x, b.y)].map(|p| t.apply(p));
            let x0 = corners.iter().map(|p| p.x).min()?;
            let y0 = corners.iter().map(|p| p.y).min()?;
            let x1 = corners.iter().map(|p| p.x).max()?;
            let y1 = corners.iter().map(|p| p.y).max()?;
            s.start = Vector2I::new(x0, y0);
            s.end = Vector2I::new(x1, y1);
        }
        ShapeKind::Poly => {
            for chain in s.poly.polys.iter_mut().flatten() {
                if !chain.arcs.is_empty() {
                    return None;
                }
                for p in &mut chain.points {
                    *p = t.apply(*p);
                }
            }
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => return None,
    }
    Some(s)
}

/// The first layer of an item, as `GetLayer` gives it.
fn layer_of(board: &Board, id: &ItemId) -> Option<PcbLayerId> {
    board.item_layer_set(id).seq().first().copied()
}

/// The box of a footprint's child: a pad's and a placed shape's ported, any other from
/// `other`.
fn child_box(
    board: &Board,
    fp: &Footprint,
    id: &ItemId,
    other: &dyn Fn(&ItemId) -> Option<Box2I>,
) -> Option<Box2I> {
    match board.item(id)? {
        item @ BoardItem::Pad(_) => bounding_box(board, item, Some(fp)),
        BoardItem::Shape(s) => match placed_shape(s, &fp.transform) {
            Some(placed) => bounding_box(board, &BoardItem::Shape(Box::new(placed)), None),
            None => other(id),
        },
        _ => other(id),
    }
}

/// `FOOTPRINT::GetBoundingBox( aIncludeText )` on a board.
pub fn footprint_box(
    board: &Board,
    fp: &Footprint,
    include_text: bool,
    other: &dyn Fn(&ItemId) -> Option<Box2I>,
) -> Option<Box2I> {
    let private = |id: &ItemId| layer_of(board, id).is_some_and(|l| fp.private_layers.contains(l));
    let p = fp.position();
    let seed = Box2I::new(p, Vector2I::default());
    let mut bbox = Some(Edges::of(&seed).inflate(QUARTER_MM));
    let mut texts: Vec<ItemId> = Vec::new();
    for id in &fp.drawings {
        let Some(item) = board.item(id) else { continue };
        if private(id) {
            continue;
        }
        match item {
            BoardItem::ReferenceImage(_) => continue,
            BoardItem::Text(_) => {
                texts.push(*id);
                continue;
            }
            BoardItem::Dimension(_) if !include_text => continue,
            _ => {}
        }
        if !include_text
            && matches!(
                layer_of(board, id),
                Some(
                    PcbLayerId::CMTS_USER
                        | PcbLayerId::DWGS_USER
                        | PcbLayerId::ECO1_USER
                        | PcbLayerId::ECO2_USER
                )
            )
        {
            continue;
        }
        bbox = merge(bbox, child_box(board, fp, id, other));
    }
    let mut reference = None;
    let mut value = None;
    for id in &fp.fields {
        match board.item(id) {
            Some(BoardItem::Field(f)) if f.id == FieldId::Reference => reference = Some(*id),
            Some(BoardItem::Field(f)) if f.id == FieldId::Value => value = Some(*id),
            Some(BoardItem::Field(_)) => texts.push(*id),
            _ => {}
        }
    }
    for id in fp.pads.iter().chain(&fp.zones).chain(&fp.points) {
        bbox = merge(bbox, child_box(board, fp, id, other));
    }
    let no_draw_items = fp.drawings.is_empty() && fp.pads.is_empty() && fp.zones.is_empty();
    if no_draw_items {
        return None;
    }
    if include_text {
        let visible = |id: &ItemId| match board.item(id) {
            Some(BoardItem::Field(f)) => f.text.text.visible,
            _ => true,
        };
        for id in &texts {
            if private(id) || !visible(id) {
                continue;
            }
            bbox = merge(bbox, other(id));
        }
        for id in [value, reference].into_iter().flatten() {
            if visible(&id) {
                bbox = merge(bbox, other(&id));
            }
        }
    }
    bbox.map(Edges::into_box)
}

/// `GetBoundingBox()` of a board item, from the ported boxes where lf-board has them: a track,
/// arc, via or shape, a pad (with its footprint), a footprint (`GetBoundingBox( !without_text )`)
/// and a group (`PCB_GROUP::GetBoundingBox`: its members' boxes, footprints with their text,
/// grown by 0.25 mm). Anything else, and what these hold that lf-board can't box, comes from
/// `other`.
pub fn item_box(
    board: &Board,
    id: &ItemId,
    without_text: bool,
    other: &dyn Fn(&ItemId) -> Option<Box2I>,
) -> Option<Box2I> {
    let mut seen = std::collections::HashSet::new();
    item_box_in(board, id, without_text, other, &mut seen)
}

fn item_box_in(
    board: &Board,
    id: &ItemId,
    without_text: bool,
    other: &dyn Fn(&ItemId) -> Option<Box2I>,
    seen: &mut std::collections::HashSet<ItemId>,
) -> Option<Box2I> {
    if !seen.insert(*id) {
        return None;
    }
    let owner = board.index().listed_by(id).first().copied();
    let item = board.item(id)?;
    match (item, owner) {
        (BoardItem::Footprint(fp), _) => {
            footprint_box(board, fp, !without_text, other).or_else(|| other(id))
        }
        (BoardItem::Group(g), _) => {
            let mut bbox = None;
            for member in &g.members {
                bbox = merge(bbox, item_box_in(board, member, false, other, seen));
            }
            bbox.map(|b| b.inflate(QUARTER_MM).into_box())
        }
        (
            BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) | BoardItem::Shape(_),
            None,
        ) => bounding_box(board, item, None).or_else(|| other(id)),
        (_, Some(fp_id)) => match board.item(&fp_id) {
            Some(BoardItem::Footprint(fp)) => child_box(board, fp, id, other),
            _ => other(id),
        },
        _ => other(id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf_geom::EdaAngle;

    #[test]
    fn a_footprint_segment_goes_through_the_transform() {
        let s = Shape {
            start: Vector2I::new(0, 0),
            end: Vector2I::new(1000, 0),
            ..Shape::default()
        };
        let t = TransformTrs {
            translate: Vector2I::new(10, 20),
            rotate: EdaAngle(90.0),
            ..TransformTrs::default()
        };
        let placed = placed_shape(&s, &t).unwrap();
        assert_eq!(placed.start, Vector2I::new(10, 20));
        assert_eq!(placed.end, t.apply(Vector2I::new(1000, 0)));
        let scaled = TransformTrs { scale_x: 2.0, ..t };
        assert!(placed_shape(&s, &scaled).is_none());
    }
}
