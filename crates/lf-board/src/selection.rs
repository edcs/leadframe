// Ported from KiCad: pcbnew/tools/edit_tool.cpp (EDIT_TOOL::updateModificationPoint; the points EDIT_TOOL::Rotate, Flip and Mirror turn about), common/tool/selection.cpp (SELECTION::GetCenter), pcbnew/tools/pcb_selection_tool.cpp (FilterCollectorForHierarchy: a member of a selected group, or a child of a selected footprint, is not selected itself, and a generator's member stands for its generator unless its `ChildrenAreIndividuallySelectable`; FilterCollectorForFreePads), common/tool/grid_helper.cpp (GRID_HELPER::AlignGrid, computeNearest), common/eda_shape.cpp (EDA_SHAPE::getPosition, getCenter), the items' GetPosition: pcbnew/pcb_track.cpp, zone.cpp, pcb_text.h, pcb_table.cpp, pcb_dimension.h, pcb_generator.h, pcb_group.cpp, pcb_drill_map.h @ 97647cd
// Deliberate differences: the edit tool snaps the selection's centre to the cursor grid of the editor's settings; Leadframe has no grid, so the caller gives one, and without it nothing snaps. Magnetic snapping to items isn't ported: the reference harness runs KiCad with it off. The boxes come from the caller (`boxes`), as each item's `GetBoundingBox` needs text layout that lives with the query index. A generator has no box, as `PCB_GENERATOR::GetBoundingBox`; a tuning pattern's own box isn't ported. A group's member named alone stands for itself, as in a group the editor has entered; with no group entered, the editor selects the top-level group. A footprint that stands for its pads joins the selection in the order its pads were named, where KiCad appends them in pointer order.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The points the edit tool works a selection about: its centre, snapped to the grid, and the
//! exceptions rotate and flip make for a lone item.

use std::collections::HashSet;

use lf_geom::{Box2I, Vector2I};

use crate::pcb_generator::GeneratorKind;
use crate::pcb_shape::ShapeKind;
use crate::{Board, BoardItem, ItemId, Shape};

/// `BOX2I::Merge` of normalised boxes: the box around both.
fn merge(a: Option<Box2I>, b: Box2I) -> Box2I {
    let Some(a) = a else {
        return b;
    };
    let lo = |p: i32, q: i32| p.min(q);
    let x0 = lo(a.origin.x, b.origin.x);
    let y0 = lo(a.origin.y, b.origin.y);
    let x1 = a.right().max(b.right());
    let y1 = a.bottom().max(b.bottom());
    let size = |lo: i32, hi: i32| (i64::from(hi) - i64::from(lo)).min(i64::from(i32::MAX)) as i32;
    Box2I::new(
        Vector2I::new(x0, y0),
        Vector2I::new(size(x0, x1), size(y0, y1)),
    )
}

/// The box around some points.
fn box_of(points: impl IntoIterator<Item = Vector2I>) -> Option<Box2I> {
    points.into_iter().fold(None, |b, p| {
        Some(merge(b, Box2I::new(p, Vector2I::default())))
    })
}

/// The item the edit tool selects for `id` (`FilterCollectorForHierarchy`): a member of a
/// generator stands for the generator, through nested generators, unless the generator's
/// children are selectable on their own (`ChildrenAreIndividuallySelectable`: a via stitch's).
/// A member of a group stands for itself, as in a group the editor has entered.
pub fn selected_item(board: &Board, id: &ItemId) -> ItemId {
    let index = board.index();
    let mut id = *id;
    let mut seen = HashSet::from([id]);
    while let Some(parent) = index.named_by_key(&id).first().copied() {
        match board.item(&parent) {
            Some(BoardItem::Generator(g)) if g.kind != GeneratorKind::ViaStitch => {
                if !seen.insert(parent) {
                    break;
                }
                id = parent;
            }
            _ => break,
        }
    }
    id
}

/// The selection the edit tool sees for `ids`: each item once, in the order named, a
/// generator's member standing for its generator ([`selected_item`]), without a member of a
/// group or generator that is named too, through nested groups, nor a child of a footprint
/// that is named too, or held by a named group (`FilterCollectorForHierarchy`).
pub fn selection(board: &Board, ids: &[ItemId]) -> Vec<ItemId> {
    filtered(board, ids, true)
}

/// [`selection`] that keeps a footprint's child named with its footprint, as the align tool's
/// `GetSelections` runs no `FilterCollectorForHierarchy`. A member of a named group or
/// generator is still dropped, so its group moves it once; KiCad's Align would move it twice.
pub fn selection_keeping_children(board: &Board, ids: &[ItemId]) -> Vec<ItemId> {
    filtered(board, ids, false)
}

/// [`selection`], then each pad given to its footprint (`FilterCollectorForFreePads`, with
/// free pads off, as the board editor has them by default): the pad leaves the selection and
/// its footprint, unless already in it, joins the end, each footprint once, in the order its
/// pads come. KiCad appends them in pointer order.
pub fn selection_with_pads_promoted(board: &Board, ids: &[ItemId]) -> Vec<ItemId> {
    let kept = selection(board, ids);
    let index = board.index();
    let mut out: Vec<ItemId> = Vec::with_capacity(kept.len());
    let mut promoted: Vec<ItemId> = Vec::new();
    for id in &kept {
        match (board.item(id), index.listed_by(id).first()) {
            (Some(BoardItem::Pad(_)), Some(fp)) => {
                if !promoted.contains(fp) {
                    promoted.push(*fp);
                }
            }
            _ => out.push(*id),
        }
    }
    for fp in promoted {
        if !out.contains(&fp) {
            out.push(fp);
        }
    }
    out
}

fn filtered(board: &Board, ids: &[ItemId], drop_children: bool) -> Vec<ItemId> {
    let ids: Vec<ItemId> = ids.iter().map(|id| selected_item(board, id)).collect();
    let ids = &ids[..];
    let named: HashSet<ItemId> = ids.iter().copied().collect();
    let index = board.index();
    let has_named_parent = |id: &ItemId| {
        let mut seen = HashSet::new();
        // Its groups and generators, and a footprint's child its footprint ("Remove children
        // of selected items"), and their groups in turn.
        let mut stack: Vec<ItemId> = index.named_by_key(id).to_vec();
        if drop_children {
            stack.extend(index.listed_by(id));
        }
        while let Some(parent) = stack.pop() {
            if !seen.insert(parent) {
                continue;
            }
            if named.contains(&parent) {
                return true;
            }
            stack.extend(index.named_by_key(&parent));
        }
        false
    };
    let mut seen = HashSet::new();
    ids.iter()
        .filter(|id| seen.insert(**id) && !has_named_parent(id))
        .copied()
        .collect()
}

/// `EDA_SHAPE::getPosition`.
fn shape_position(shape: &Shape) -> Vector2I {
    match shape.kind {
        ShapeKind::Arc => lf_geom::arc::calc_arc_center(shape.start, shape.arc_mid, shape.end),
        ShapeKind::Ellipse | ShapeKind::EllipseArc => shape.ellipse.center,
        ShapeKind::Poly => poly_points(shape).next().unwrap_or_default(),
        _ => shape.start,
    }
}

fn poly_points(shape: &Shape) -> impl Iterator<Item = Vector2I> + '_ {
    shape
        .poly
        .polys
        .iter()
        .flatten()
        .flat_map(|chain| chain.points.iter().copied())
}

/// `EDA_SHAPE::getCenter` for the kinds whose centre isn't their position: a rectangle's and a
/// polygon's box centre (`getBoundingBox().Centre()`). `None` for any other kind.
fn shape_center(shape: &Shape) -> Option<Vector2I> {
    match shape.kind {
        ShapeKind::Rectangle => box_of([shape.start, shape.end]).map(|b| b.center()),
        ShapeKind::Poly => box_of(poly_points(shape)).map(|b| b.center()),
        _ => None,
    }
}

/// An item's `GetPosition()`, on the board. A group's is its box's centre (`PCB_GROUP::GetPosition`),
/// from `boxes`; a constraint has none.
pub fn item_position(
    board: &Board,
    id: &ItemId,
    boxes: &dyn Fn(&ItemId) -> Option<Box2I>,
) -> Option<Vector2I> {
    // A footprint's children hold library-frame values, placed by the footprint's transform.
    let index = board.index();
    let placed_by = index
        .listed_by(id)
        .first()
        .and_then(|fp| match board.item(fp) {
            Some(BoardItem::Footprint(fp)) => Some(fp.transform),
            _ => None,
        });
    let placed_by = placed_by.as_ref();
    // A shape's position on the board: its placed copy's (`rebakeFromTransform`), or its
    // library position through the transform where lf-board can't place the shape.
    let shape_at = |shape: &Shape| match placed_by {
        None => shape_position(shape),
        Some(t) => crate::item_box::placed_shape(shape, t)
            .map_or_else(|| t.apply(shape_position(shape)), |s| shape_position(&s)),
    };
    let at = |p: Vector2I| placed_by.map_or(p, |t| t.apply(p));
    Some(match board.item(id)? {
        BoardItem::Footprint(fp) => fp.position(),
        BoardItem::Pad(pad) => pad.position(placed_by),
        BoardItem::Track(track) => track.start,
        // `PCB_ARC::GetPosition`: its centre.
        BoardItem::Arc(arc) => {
            lf_geom::arc::calc_arc_center(arc.track.start, arc.mid, arc.track.end)
        }
        BoardItem::Via(via) => via.position,
        BoardItem::Shape(shape) => shape_at(shape),
        BoardItem::TextBox(tb) => shape_at(&tb.shape),
        BoardItem::Text(text) => at(text.text.pos),
        BoardItem::Field(field) => at(field.text.text.pos),
        // `ZONE::GetPosition`: its first corner.
        BoardItem::Zone(zone) => at(zone
            .outline
            .polys
            .first()
            .and_then(|p| p.first())
            .and_then(|c| c.points.first().copied())
            .unwrap_or_default()),
        BoardItem::Point(point) => point.position(placed_by),
        BoardItem::Target(target) => target.pos,
        BoardItem::Barcode(barcode) => barcode.position(placed_by),
        BoardItem::ReferenceImage(image) => image.pos,
        BoardItem::Dimension(dim) => dim.board_start(placed_by),
        // `PCB_TABLE::GetPosition`: its first cell's.
        BoardItem::Table(table) => table
            .cells
            .first()
            .map(|c| shape_at(&c.text_box.shape))
            .unwrap_or_default(),
        BoardItem::DrillChart(chart) => chart
            .table
            .cells
            .first()
            .map(|c| shape_position(&c.text_box.shape))
            .unwrap_or_default(),
        // `PCB_DRILL_MAP::GetPosition`: its offset.
        BoardItem::DrillMap(map) => map.offset,
        // `PCB_GENERATOR::GetPosition`: its origin.
        BoardItem::Generator(g) => match g.properties.get("origin") {
            Some(crate::pcb_generator::GeneratorValue::Point(p)) => *p,
            _ => Vector2I::default(),
        },
        BoardItem::Group(_) => boxes(id)?.center(),
        BoardItem::Constraint(_) => return None,
    })
}

/// `SELECTION::GetCenter` on a board: the centre of the box around every item's
/// `GetBoundingBox`. An empty selection, or one with no boxes, is the origin.
pub fn selection_center(ids: &[ItemId], boxes: &dyn Fn(&ItemId) -> Option<Box2I>) -> Vector2I {
    let mut bbox = None;
    for id in ids {
        if let Some(b) = boxes(id) {
            bbox = Some(merge(bbox, b));
        }
    }
    bbox.map(|b| b.center()).unwrap_or_default()
}

/// `GRID_HELPER::AlignGrid` about the board's grid origin: `p` at the nearest grid point.
pub fn snap_to_grid(board: &Board, p: Vector2I, grid: i32) -> Vector2I {
    if grid <= 0 {
        return p;
    }
    let (ox, oy) = board.design_settings.grid_origin;
    let near = |v: i32, o: i32| {
        let steps = ((f64::from(v) - f64::from(o)) / f64::from(grid)).round();
        let out = steps * f64::from(grid) + f64::from(o);
        out.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    };
    Vector2I::new(near(p.x, ox), near(p.y, oy))
}

/// `EDIT_TOOL::updateModificationPoint` without the cursor: the point a rotate, flip or mirror
/// of this selection turns about, snapped to `grid` when one is given. A lone item's is its
/// position, unsnapped; a lone table's, and a selection of several items', is the centre of
/// their box (`SELECTION::GetCenter`) snapped to the grid. `ids` is the selection as
/// [`selection`] gives it.
pub fn modification_point(
    board: &Board,
    ids: &[ItemId],
    grid: Option<i32>,
    boxes: &dyn Fn(&ItemId) -> Option<Box2I>,
) -> Vector2I {
    if let [one] = ids
        && !matches!(board.item(one), Some(BoardItem::Table(_)))
    {
        return item_position(board, one, boxes).unwrap_or_default();
    }
    let centre = selection_center(ids, boxes);
    match grid {
        Some(grid) => snap_to_grid(board, centre, grid),
        None => centre,
    }
}

/// The point `EDIT_TOOL::Rotate` turns the selection about: a lone rectangle or polygon
/// shape's centre, a lone text box's centre, or a lone table's box centre, so the item stays
/// in place; else [`modification_point`].
pub fn rotation_point(
    board: &Board,
    ids: &[ItemId],
    grid: Option<i32>,
    boxes: &dyn Fn(&ItemId) -> Option<Box2I>,
) -> Vector2I {
    if let [one] = ids {
        match board.item(one) {
            Some(BoardItem::Shape(shape)) => {
                if let Some(c) = shape_center(shape) {
                    return c;
                }
            }
            Some(BoardItem::TextBox(tb)) => {
                if let Some(c) = shape_center(&tb.shape) {
                    return c;
                }
            }
            // `GetCenter`: a table's box centre.
            Some(BoardItem::Table(_)) => {
                if let Some(b) = boxes(one) {
                    return b.center();
                }
            }
            _ => {}
        }
    }
    modification_point(board, ids, grid, boxes)
}

/// The point `EDIT_TOOL::Flip` flips the selection about: a lone item's position, but a lone
/// rectangle shape's, rectangular text box's or table's box centre (`SELECTION::GetCenter`); several items' box centre,
/// which flip doesn't snap to the grid.
pub fn flip_point(
    board: &Board,
    ids: &[ItemId],
    boxes: &dyn Fn(&ItemId) -> Option<Box2I>,
) -> Vector2I {
    if let [one] = ids
        && !flips_about_centre(board, one)
    {
        return item_position(board, one, boxes).unwrap_or_default();
    }
    selection_center(ids, boxes)
}

/// Whether `EDIT_TOOL::Flip` flips this item, alone, about the middle of its box rather than
/// about its reference point: a rectangle, a rectangular text box or a table, which would move
/// otherwise.
pub fn flips_about_centre(board: &Board, id: &ItemId) -> bool {
    match board.item(id) {
        Some(BoardItem::Shape(shape)) => shape.kind == ShapeKind::Rectangle,
        // `PCB_TEXTBOX` is a `PCB_SHAPE`, so Flip's `dynamic_cast` takes it too.
        Some(BoardItem::TextBox(tb)) => tb.shape.kind == ShapeKind::Rectangle,
        Some(BoardItem::Table(_)) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kiid;

    fn b(x0: i32, y0: i32, x1: i32, y1: i32) -> Box2I {
        Box2I::new(Vector2I::new(x0, y0), Vector2I::new(x1 - x0, y1 - y0))
    }

    #[test]
    fn the_centre_is_the_merged_box_centre_rounded_as_kicad_rounds() {
        let boxes = |id: &ItemId| match id.to_string().as_bytes()[0] {
            b'0' => Some(b(0, 0, 3, 3)),
            _ => Some(b(10, -5, 11, 4)),
        };
        let ids = [Kiid::from_bytes([0; 16]), Kiid::from_bytes([0x11; 16])];
        // The box is (0, -5) to (11, 4): size (11, 9), centre (0 + 5, -5 + 4).
        assert_eq!(selection_center(&ids, &boxes), Vector2I::new(5, -1));
    }

    #[test]
    fn a_grid_snaps_about_the_grid_origin() {
        let mut board = Board::new(crate::Header {
            version: 20240108,
            generator: "pcbnew".into(),
            generator_version: None,
        });
        assert_eq!(
            snap_to_grid(&board, Vector2I::new(149_999, -50_001), 100_000),
            Vector2I::new(100_000, -100_000)
        );
        board.design_settings.grid_origin = (25_000, 0);
        assert_eq!(
            snap_to_grid(&board, Vector2I::new(149_999, 0), 100_000),
            Vector2I::new(125_000, 0)
        );
    }
}
