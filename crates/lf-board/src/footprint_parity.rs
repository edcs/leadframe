// Ported from KiCad: pcbnew/drc/drc_provider_library_parity.cpp (FOOTPRINT::FootprintNeedsUpdate, getBoardNormalizedLayerSet, boardLayersMatchWithInnerLayerExpansion, primitiveNeedsUpdate, padOrientationDiffers, padNeedsUpdate, barcodeNeedsUpdate, shapeNeedsUpdate, zoneNeedsUpdate, zonesNeedUpdate, stackupNeedsUpdate), pcbnew/footprint_utils.cpp (ComparePads), pcbnew/footprint.cpp (FOOTPRINT::cmp_drawings for shapes and barcodes, cmp_pads, cmp_points_opt), pcbnew/pcb_shape.cpp (PCB_SHAPE::NormalizeForCompare, Normalize), pcbnew/pad.cpp (PAD::IsRound, IsRoundDrill), libs/kimath/src/geometry/shape_line_chain.cpp (SHAPE_LINE_CHAIN::CompareGeometry), common/string_utils.cpp (StrNumCmp, StrNumCmpStrict) @ 717864d
// Deliberate differences: only the comparison is ported, with no reporter: the library parity check of the design rule checks will reuse it, and the messages come with it. `footprintVsBoardStackup` only reports, so it isn't ported. The footprint compared against a library copy is read, never copied, and the library copy is placed on a scratch board with the board's layers to be flipped and turned. Shapes are normalised and compared by their library-frame values, as KiCad compares them; a polygon of four square sides becomes a rectangle in the library frame, where KiCad looks at it in the board frame, which differs only for a footprint turned off the quarter turns. An ellipse is compared by its library-frame values, where KiCad bakes it into the board frame first. `CompareGeometry` doesn't simplify the outlines first (`SHAPE_LINE_CHAIN::Simplify` isn't ported), so two outlines that differ only by points along a straight side differ here. Where KiCad's sorted sets fall back to the items' addresses, and for barcodes, which sort by their UUIDs only, this sorts by arena key.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether a footprint on the board differs from its library footprint
//! (`FOOTPRINT::FootprintNeedsUpdate`), and how an exchange would change its pads
//! (`ComparePads`).

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::{Box2I, EdaAngle, FlipDirection, ShapeLineChain, TransformTrs, Vector2I, mm_to_iu};

use crate::footprint::{
    FP_BOARD_ONLY, FP_DNP, FP_EXCLUDE_FROM_BOM, FP_EXCLUDE_FROM_POS_FILES, FP_EXCLUDE_FROM_SIM,
    FP_SMD, FP_THROUGH_HOLE,
};
use crate::padstack::{DrillShape, PadShape};
use crate::pcb_barcode::Barcode;
use crate::pcb_shape::{Shape, ShapeKind, scaled_width, total_vertices};
use crate::{
    Board, BoardItem, Footprint, FootprintStackup, ItemId, LayerSet, Pad, PcbLayerId, Zone,
};

/// `EPSILON` of the `TEST_PT` macro, in internal units.
const EPSILON: i32 = 10;

/// `EPSILON_D` of the `TEST_D` macro.
const EPSILON_D: f64 = 0.000_010;

/// `BOARD_ITEM::COMPARE_FLAGS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CompareFlags {
    /// `DRC`: leaves out the attributes and overrides that relate to one design.
    pub drc: bool,
    /// `INSTANCE_TO_INSTANCE`: both footprints are placed, so the second isn't flipped or
    /// turned to match the first.
    pub instance_to_instance: bool,
}

/// `PAD_CHANGE_SUMMARY`: the pads an exchange would move, add or remove.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PadChangeSummary {
    pub moved: usize,
    pub added: usize,
    pub removed: usize,
}

impl PadChangeSummary {
    /// `Any`.
    pub fn any(&self) -> bool {
        self.moved != 0 || self.added != 0 || self.removed != 0
    }
}

/// `TEST_PT`: two points further apart than `EPSILON` on either axis.
fn pt_differs(a: Vector2I, b: Vector2I) -> bool {
    (i64::from(a.x) - i64::from(b.x)).abs() > i64::from(EPSILON)
        || (i64::from(a.y) - i64::from(b.y)).abs() > i64::from(EPSILON)
}

/// `TEST_D`: two numbers further apart than `EPSILON_D`.
fn d_differs(a: f64, b: f64) -> bool {
    (a - b).abs() > EPSILON_D
}

/// `MIRROR( pos.y, 0 )`.
fn mirrored_y(p: Vector2I) -> Vector2I {
    Vector2I::new(p.x, -p.y)
}

/// The footprint with key `id`, if `board` has one there.
fn footprint<'a>(board: &'a Board, id: &ItemId) -> Option<&'a Footprint> {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => Some(fp),
        _ => None,
    }
}

/// The footprint's pads, with their keys, in its order.
fn pads<'a>(board: &'a Board, fp: &Footprint) -> Vec<(&'a Pad, ItemId)> {
    fp.pads
        .iter()
        .filter_map(|k| match board.item(k) {
            Some(BoardItem::Pad(p)) => Some((&**p, *k)),
            _ => None,
        })
        .collect()
}

/// `ComparePads`: the pads an exchange of `placed` for `library` would move, add or remove.
/// Positions are compared in the library frame, so where the footprint sits doesn't count;
/// pads match by number, and pads that share a number pair up by position first.
pub fn compare_pads(
    placed_board: &Board,
    placed: &ItemId,
    library_board: &Board,
    library: &ItemId,
) -> PadChangeSummary {
    let (Some(placed_fp), Some(library_fp)) = (
        footprint(placed_board, placed),
        footprint(library_board, library),
    ) else {
        return PadChangeSummary::default();
    };
    // Absorbs the rounding of library positions in footprints placed at arbitrary angles.
    let tolerance = mm_to_iu(0.001);

    #[derive(Default)]
    struct PadGroup {
        library_positions: Vec<Vector2I>,
        unmatched_placed: usize,
    }
    let mut groups: BTreeMap<String, PadGroup> = BTreeMap::new();
    for (pad, _) in pads(library_board, library_fp) {
        let mut pos = pad.lib_pos;
        // A back-side footprint's library frame is mirrored.
        if placed_fp.is_flipped() != library_fp.is_flipped() {
            pos = mirrored_y(pos);
        }
        groups
            .entry(pad.number.clone())
            .or_default()
            .library_positions
            .push(pos);
    }
    for (pad, _) in pads(placed_board, placed_fp) {
        let group = groups.entry(pad.number.clone()).or_default();
        let placed_pos = pad.lib_pos;
        let found = group.library_positions.iter().position(|p| {
            (i64::from(p.x) - i64::from(placed_pos.x)).abs() <= i64::from(tolerance)
                && (i64::from(p.y) - i64::from(placed_pos.y)).abs() <= i64::from(tolerance)
        });
        match found {
            Some(at) => {
                group.library_positions.remove(at);
            }
            None => group.unmatched_placed += 1,
        }
    }
    let mut summary = PadChangeSummary::default();
    for group in groups.values() {
        let unmatched_library = group.library_positions.len();
        let moved = unmatched_library.min(group.unmatched_placed);
        summary.moved += moved;
        summary.added += unmatched_library - moved;
        summary.removed += group.unmatched_placed - moved;
    }
    summary
}

/// `FOOTPRINT::FootprintNeedsUpdate( aLibFP )` with no flags: whether the footprint `existing`
/// on `board` differs from the footprint that `library` holds, a library footprint read on a
/// board of its own. Text is left out, as KiCad leaves it out.
pub fn footprint_needs_update(board: &Board, existing: ItemId, library: &Board) -> bool {
    let Some(lib_id) = library
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Footprint(_)).then_some(*id))
    else {
        return true;
    };
    needs_update(board, &existing, library, &lib_id, CompareFlags::default())
}

/// `FOOTPRINT::FootprintNeedsUpdate`: whether the footprint `a` on `a_board` differs from the
/// footprint `b` on `b_board`, its library copy, or with `instance_to_instance` another placed
/// footprint.
pub fn needs_update(
    a_board: &Board,
    a: &ItemId,
    b_board: &Board,
    b: &ItemId,
    flags: CompareFlags,
) -> bool {
    let Some(a_fp) = footprint(a_board, a) else {
        return true;
    };
    // The library footprint is cloned onto the board's layers, then flipped and turned to
    // match, unless both are placed footprints.
    let mut temp = scratch_with(a_board, b_board, b);
    if !flags.instance_to_instance {
        let Some(t) = footprint(&temp, b) else {
            return true;
        };
        let (flipped, orientation) = (t.is_flipped(), t.orientation());
        if a_fp.is_flipped() != flipped
            && temp
                .flip_footprint(b, Vector2I::default(), FlipDirection::TopBottom)
                .is_err()
        {
            return true;
        }
        if a_fp.orientation() != orientation
            && temp
                .set_footprint_orientation(b, a_fp.orientation())
                .is_err()
        {
            return true;
        }
    }
    let Some(b_fp) = footprint(&temp, b) else {
        return true;
    };

    let attr = |mask: u32| (a_fp.attributes & mask) != (b_fp.attributes & mask);
    if attr(FP_THROUGH_HOLE | FP_SMD) {
        return true;
    }
    if a_fp.allow_soldermask_bridges != b_fp.allow_soldermask_bridges {
        return true;
    }
    if !flags.drc
        && (attr(FP_BOARD_ONLY)
            || attr(FP_EXCLUDE_FROM_POS_FILES)
            || attr(FP_EXCLUDE_FROM_BOM)
            || attr(FP_EXCLUDE_FROM_SIM)
            || attr(FP_DNP))
    {
        return true;
    }
    if stackup_needs_update(a_fp, b_fp) {
        return true;
    }
    if !flags.drc {
        // Overrides set on the board count, as likely to be set there as in the library.
        let overridden = (a_fp.local_clearance.is_some()
            && a_fp.local_clearance != b_fp.local_clearance)
            || (a_fp.local_solder_mask_margin.is_some()
                && a_fp.local_solder_mask_margin != b_fp.local_solder_mask_margin)
            || (a_fp.local_solder_paste_margin.is_some()
                && a_fp.local_solder_paste_margin != b_fp.local_solder_paste_margin)
            || (a_fp.local_solder_paste_margin_ratio.is_some()
                && a_fp.local_solder_paste_margin_ratio != b_fp.local_solder_paste_margin_ratio)
            // `ZONE_CONNECTION::INHERITED` is -1.
            || (a_fp.zone_connection != -1 && a_fp.zone_connection != b_fp.zone_connection);
        if overridden {
            return true;
        }
    }
    if a_fp.net_tie_pad_groups != b_fp.net_tie_pad_groups {
        return true;
    }

    // Text is left out. Shapes and barcodes pair up in `cmp_drawings` order, normalised.
    let a_shapes = sorted_shapes(a_board, a_fp);
    let b_shapes = sorted_shapes(&temp, b_fp);
    if a_shapes.len() != b_shapes.len()
        || a_shapes
            .iter()
            .zip(&b_shapes)
            .any(|((x, _), (y, _))| shape_needs_update(x, y))
    {
        return true;
    }
    let a_codes = sorted_barcodes(a_board, a_fp);
    let b_codes = sorted_barcodes(&temp, b_fp);
    if a_codes.len() != b_codes.len()
        || a_codes
            .iter()
            .zip(&b_codes)
            .any(|((x, _), (y, _))| barcode_needs_update(x, &a_fp.transform, y, &b_fp.transform))
    {
        return true;
    }

    let enabled = enabled_layers(a_board);
    let mut a_pads = pads(a_board, a_fp);
    let mut b_pads = pads(&temp, b_fp);
    a_pads.sort_by(|x, y| cmp_pads(x, y, &a_fp.transform));
    b_pads.sort_by(|x, y| cmp_pads(x, y, &b_fp.transform));
    if a_pads.len() != b_pads.len() {
        return true;
    }
    let expand = a_fp.stackup_mode == FootprintStackup::ExpandInnerLayers;
    let a_side = PadSide {
        transform: &a_fp.transform,
        enabled,
        expand,
    };
    for ((x, _), (y, _)) in a_pads.iter().zip(&b_pads) {
        if pad_needs_update(x, y, &a_side, &b_fp.transform) {
            return true;
        }
    }

    let a_zones = zones(a_board, a_fp);
    let b_zones = zones(&temp, b_fp);
    if a_zones.len() != b_zones.len() {
        return true;
    }
    zones_need_update(&a_zones, &b_zones, enabled)
}

/// A board with `board`'s header and layers holding the footprint `id` of `from` and what it
/// owns, under the same keys.
fn scratch_with(board: &Board, from: &Board, id: &ItemId) -> Board {
    let mut scratch = Board::new(board.header.clone());
    scratch.layers = board.layers.clone();
    if let Some(item) = from.item(id) {
        let owned = Board::referenced_ids(item);
        let _ = scratch.add_item(*id, item.clone());
        for key in owned {
            if let Some(child) = from.item(&key) {
                let _ = scratch.add_owned_item(key, child.clone());
            }
        }
    }
    scratch
}

/// `GetEnabledLayers`.
fn enabled_layers(board: &Board) -> LayerSet {
    board
        .layers
        .iter()
        .map(|(id, _)| id)
        .filter(|id| board.layers.is_enabled(*id))
        .collect()
}

/// `stackupNeedsUpdate`: the stackup mode, then the footprint's layer.
fn stackup_needs_update(a: &Footprint, b: &Footprint) -> bool {
    a.stackup_mode != b.stackup_mode || a.layer != b.layer
}

/// `PCB_SHAPE::NormalizeForCompare` on the library-frame values: a segment runs from its left
/// end (the lower one when upright), a rectangle starts at its top left corner, and a
/// four-sided square polygon becomes a rectangle.
pub fn normalized_for_compare(shape: &Shape) -> Shape {
    let mut s = shape.clone();
    if s.kind == ShapeKind::Segment {
        if s.start.x > s.end.x || (s.start.x == s.end.x && s.start.y < s.end.y) {
            std::mem::swap(&mut s.start, &mut s.end);
        }
    } else {
        s.normalize();
    }
    s
}

/// `cmp_points_opt`, as an ordering.
fn cmp_points(a: Vector2I, b: Vector2I) -> Ordering {
    a.x.cmp(&b.x).then(a.y.cmp(&b.y))
}

/// Every vertex of a polygon set in `CVertex` order.
fn vertices(poly: &lf_geom::ShapePolySet) -> impl Iterator<Item = Vector2I> + '_ {
    poly.polys
        .iter()
        .flat_map(|p| p.iter().flat_map(|c| c.points.iter().copied()))
}

/// `FOOTPRINT::cmp_drawings` for two shapes, after the type: the layer, the kind, the library
/// points, the width, then the key.
fn cmp_shapes(a: &(Shape, ItemId), b: &(Shape, ItemId), fp: &TransformTrs) -> Ordering {
    let ((x, xk), (y, yk)) = (a, b);
    let tenths = |e: EdaAngle| lf_geom::ki_round(e.0 * 10.0);
    let ord = x
        .layer
        .cmp(&y.layer)
        .then((x.kind as i32).cmp(&(y.kind as i32)));
    if ord != Ordering::Equal {
        return ord;
    }
    let mut ord = Ordering::Equal;
    if x.kind != ShapeKind::Poly {
        ord = cmp_points(x.start, y.start).then(cmp_points(x.end, y.end));
    }
    if ord == Ordering::Equal {
        ord = match x.kind {
            ShapeKind::Arc => cmp_points(x.arc_mid, y.arc_mid),
            ShapeKind::Bezier => {
                cmp_points(x.bezier_c1, y.bezier_c1).then(cmp_points(x.bezier_c2, y.bezier_c2))
            }
            ShapeKind::Poly => total_vertices(&x.poly)
                .cmp(&total_vertices(&y.poly))
                .then_with(|| {
                    vertices(&x.poly)
                        .zip(vertices(&y.poly))
                        .map(|(p, q)| cmp_points(p, q))
                        .find(|o| *o != Ordering::Equal)
                        .unwrap_or(Ordering::Equal)
                }),
            ShapeKind::Ellipse | ShapeKind::EllipseArc => {
                let (e, f) = (&x.ellipse, &y.ellipse);
                let mut o = cmp_points(e.center, f.center)
                    .then(e.major_radius.cmp(&f.major_radius))
                    .then(e.minor_radius.cmp(&f.minor_radius))
                    .then(tenths(e.rotation).cmp(&tenths(f.rotation)));
                if x.kind == ShapeKind::EllipseArc {
                    o = o
                        .then(tenths(e.start_angle).cmp(&tenths(f.start_angle)))
                        .then(tenths(e.end_angle).cmp(&tenths(f.end_angle)));
                }
                o
            }
            _ => Ordering::Equal,
        };
    }
    ord.then_with(|| {
        scaled_width(x.stroke.width, Some(fp)).cmp(&scaled_width(y.stroke.width, Some(fp)))
    })
    .then(xk.cmp(yk))
}

/// The footprint's shapes, normalised for the comparison, in `cmp_drawings` order.
fn sorted_shapes(board: &Board, fp: &Footprint) -> Vec<(Shape, ItemId)> {
    let mut shapes: Vec<(Shape, ItemId)> = fp
        .drawings
        .iter()
        .filter_map(|k| match board.item(k) {
            Some(BoardItem::Shape(s)) => Some((normalized_for_compare(s), *k)),
            _ => None,
        })
        .collect();
    shapes.sort_by(|a, b| cmp_shapes(a, b, &fp.transform));
    shapes
}

/// The footprint's barcodes in `cmp_drawings` order: by layer, then by key.
fn sorted_barcodes<'a>(board: &'a Board, fp: &Footprint) -> Vec<(&'a Barcode, ItemId)> {
    let mut codes: Vec<(&Barcode, ItemId)> = fp
        .drawings
        .iter()
        .filter_map(|k| match board.item(k) {
            Some(BoardItem::Barcode(b)) => Some((&**b, *k)),
            _ => None,
        })
        .collect();
    codes.sort_by(|(x, xk), (y, yk)| x.layer.cmp(&y.layer).then(xk.cmp(yk)));
    codes
}

/// The footprint's zones, in its order.
fn zones<'a>(board: &'a Board, fp: &Footprint) -> Vec<&'a Zone> {
    fp.zones
        .iter()
        .filter_map(|k| match board.item(k) {
            Some(BoardItem::Zone(z)) => Some(&**z),
            _ => None,
        })
        .collect()
}

/// `SHAPE_LINE_CHAIN::CompareGeometry`: the same number of points, each within `epsilon`;
/// with `cyclical`, the points are sorted by their angle about their centroid first, so where
/// the outline starts doesn't count.
pub fn compare_geometry(
    a: &ShapeLineChain,
    b: &ShapeLineChain,
    cyclical: bool,
    epsilon: i32,
) -> bool {
    if a.points.len() != b.points.len() {
        return false;
    }
    let (mut av, mut bv) = (a.points.clone(), b.points.clone());
    if cyclical {
        let centroid = |pts: &[Vector2I]| {
            let (sx, sy) = pts.iter().fold((0.0, 0.0), |(x, y), p| {
                (x + f64::from(p.x), y + f64::from(p.y))
            });
            (sx / pts.len() as f64, sy / pts.len() as f64)
        };
        let by_angle = |c: (f64, f64)| {
            move |p: &Vector2I, q: &Vector2I| {
                let a1 = lf_geom::maths::atan2(f64::from(p.y) - c.1, f64::from(p.x) - c.0);
                let a2 = lf_geom::maths::atan2(f64::from(q.y) - c.1, f64::from(q.x) - c.0);
                a1.partial_cmp(&a2).unwrap_or(Ordering::Equal)
            }
        };
        let (ac, bc) = (centroid(&av), centroid(&bv));
        av.sort_by(by_angle(ac));
        bv.sort_by(by_angle(bc));
    }
    av.iter().zip(&bv).all(|(p, q)| {
        (i64::from(p.x) - i64::from(q.x)).abs() <= i64::from(epsilon)
            && (i64::from(p.y) - i64::from(q.y)).abs() <= i64::from(epsilon)
    })
}

/// The first outline of each polygon of `a` against `b`'s, as `shapeNeedsUpdate` and
/// `primitiveNeedsUpdate` compare a polygon's corners.
fn polygons_differ(a: &lf_geom::ShapePolySet, b: &lf_geom::ShapePolySet) -> bool {
    if total_vertices(a) != total_vertices(b) {
        return true;
    }
    for (i, pa) in a.polys.iter().enumerate() {
        let Some(pb) = b.polys.get(i) else {
            return true;
        };
        match (pa.first(), pb.first()) {
            (Some(x), Some(y)) if compare_geometry(x, y, true, EPSILON) => {}
            _ => return true,
        }
    }
    false
}

/// The geometry `shapeNeedsUpdate` and `primitiveNeedsUpdate` both compare, on the values
/// given.
fn geometry_differs(a: &Shape, b: &Shape) -> bool {
    if a.kind != b.kind {
        return true;
    }
    match a.kind {
        ShapeKind::Rectangle => {
            let mut ar = Box2I::new(a.start, a.end - a.start);
            let mut br = Box2I::new(b.start, b.end - b.start);
            ar.normalize();
            br.normalize();
            pt_differs(ar.origin, br.origin)
                || pt_differs(ar.end(), br.end())
                || a.corner_radius != b.corner_radius
        }
        ShapeKind::Segment | ShapeKind::Circle => {
            pt_differs(a.start, b.start) || pt_differs(a.end, b.end)
        }
        ShapeKind::Arc => {
            // The arc centre is worked out, so a differentially turned parent can round it.
            pt_differs(a.start, b.start)
                || pt_differs(a.end, b.end)
                || (a.arc_mid - b.arc_mid).euclidean_norm() > mm_to_iu(0.0005)
        }
        ShapeKind::Bezier => {
            pt_differs(a.start, b.start)
                || pt_differs(a.end, b.end)
                || pt_differs(a.bezier_c1, b.bezier_c1)
                || pt_differs(a.bezier_c2, b.bezier_c2)
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let (e, f) = (&a.ellipse, &b.ellipse);
            pt_differs(e.center, f.center)
                || e.major_radius != f.major_radius
                || e.minor_radius != f.minor_radius
                || e.rotation != f.rotation
                || (a.kind == ShapeKind::EllipseArc
                    && (e.start_angle != f.start_angle || e.end_angle != f.end_angle))
        }
        ShapeKind::Poly => polygons_differ(&a.poly, &b.poly),
    }
}

/// `primitiveNeedsUpdate`: a pad's custom shape primitive.
fn primitive_needs_update(a: &Shape, b: &Shape) -> bool {
    geometry_differs(a, b) || a.stroke != b.stroke || a.fill != b.fill
}

/// `shapeNeedsUpdate`: two shapes already normalised, by their library values.
fn shape_needs_update(curr: &Shape, reference: &Shape) -> bool {
    if geometry_differs(curr, reference) {
        return true;
    }
    if curr.layer.is_copper() && curr.stroke != reference.stroke {
        return true;
    }
    curr.fill != reference.fill || curr.layer != reference.layer
}

/// `barcodeNeedsUpdate`.
fn barcode_needs_update(
    curr: &Barcode,
    curr_fp: &TransformTrs,
    reference: &Barcode,
    reference_fp: &TransformTrs,
) -> bool {
    curr.text != reference.text
        || pt_differs(
            curr_fp.apply(curr.lib_pos),
            reference_fp.apply(reference.lib_pos),
        )
        || curr.width != reference.width
        || curr.height != reference.height
        || curr.text_height != reference.text_height
        || curr.kind != reference.kind
        || curr.ecc != reference.ecc
}

/// `FOOTPRINT::cmp_pads`: by number, position, the size and shape on each copper layer from
/// F.Cu down (the last difference decides), the layers, then the key.
fn cmp_pads(a: &(&Pad, ItemId), b: &(&Pad, ItemId), fp: &TransformTrs) -> Ordering {
    let ((x, xk), (y, yk)) = (a, b);
    let ord = str_num_cmp_strict(&x.number, &y.number).then_with(|| {
        cmp_points(
            x.fp_relative_position(Some(fp)),
            y.fp_relative_position(Some(fp)),
        )
    });
    if ord != Ordering::Equal {
        return ord;
    }
    let mut copper = Ordering::Equal;
    for layer in all_cu_stack() {
        let (xs, ys) = (x.size(layer, Some(fp)), y.size(layer, Some(fp)));
        if xs.x != ys.x {
            copper = xs.x.cmp(&ys.x);
        } else if xs.y != ys.y {
            copper = xs.y.cmp(&ys.y);
        } else if x.shape(layer) != y.shape(layer) {
            copper = (x.shape(layer) as i32).cmp(&(y.shape(layer) as i32));
        }
    }
    if copper != Ordering::Equal {
        return copper;
    }
    let (xl, yl) = (x.layer_set(), y.layer_set());
    if xl != yl {
        let ord = xl.seq().cmp(&yl.seq());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    xk.cmp(yk)
}

/// `LSET::AllCuMask().CuStack()`: F.Cu, In1.Cu to In30.Cu, then B.Cu.
fn all_cu_stack() -> impl Iterator<Item = PcbLayerId> {
    std::iter::once(PcbLayerId::F_CU)
        .chain((0..30).map(|i| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * i)))
        .chain(std::iter::once(PcbLayerId::B_CU))
}

/// `StrNumCmp` with case: runs of digits compare as numbers, everything else character by
/// character.
fn str_num_cmp(a: &str, b: &str) -> Ordering {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (mut c1, mut c2) = (a[i], b[j]);
        if c1.is_ascii_digit() && c2.is_ascii_digit() {
            let (mut nb1, mut nb2) = (0i32, 0i32);
            loop {
                nb1 = nb1.wrapping_mul(10).wrapping_add(a[i] as i32 - '0' as i32);
                i += 1;
                if i >= a.len() || !a[i].is_ascii_digit() {
                    break;
                }
            }
            loop {
                nb2 = nb2.wrapping_mul(10).wrapping_add(b[j] as i32 - '0' as i32);
                j += 1;
                if j >= b.len() || !b[j].is_ascii_digit() {
                    break;
                }
            }
            match nb1.cmp(&nb2) {
                Ordering::Equal => {}
                other => return other,
            }
            c1 = a.get(i).copied().unwrap_or('\0');
            c2 = b.get(j).copied().unwrap_or('\0');
        }
        match c1.cmp(&c2) {
            Ordering::Equal => {}
            other => return other,
        }
        if i < a.len() {
            i += 1;
        }
        if j < b.len() {
            j += 1;
        }
    }
    match (i >= a.len(), j >= b.len()) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

/// `StrNumCmpStrict`: `StrNumCmp`, then the plain comparison where it ties two different
/// strings.
fn str_num_cmp_strict(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    match str_num_cmp(a, b) {
        Ordering::Equal => a.cmp(b),
        other => other,
    }
}

/// `boardLayersMatchWithInnerLayerExpansion`.
fn layers_match_with_inner_expansion(
    a: LayerSet,
    b_lib: LayerSet,
    allow_cu_expansion: bool,
) -> bool {
    if !allow_cu_expansion {
        return a == b_lib;
    }
    let all_cu = LayerSet::all_cu_mask().0;
    let external = LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]).0;
    if (a.0 & !all_cu) != (b_lib.0 & !all_cu) {
        return false;
    }
    if (a.0 & external) != (b_lib.0 & external) {
        return false;
    }
    let a_inner = a.0 & all_cu & !external;
    let b_inner = b_lib.0 & all_cu & !external;
    b_inner & !a_inner == 0
}

/// The placed side of a pad comparison: its footprint's transform, the board's enabled layers
/// and whether the footprint expands its inner layers.
struct PadSide<'a> {
    transform: &'a TransformTrs,
    enabled: LayerSet,
    expand: bool,
}

/// `PAD::IsRound`.
fn is_round(pad: &Pad, layer: PcbLayerId, fp: &TransformTrs) -> bool {
    let size = pad.size(layer, Some(fp));
    pad.shape(layer) == PadShape::Circle || (pad.shape(layer) == PadShape::Oval && size.x == size.y)
}

/// `PAD::IsRoundDrill`.
fn is_round_drill(pad: &Pad, fp: &TransformTrs) -> bool {
    let size = pad.drill_size(Some(fp));
    pad.padstack.drill.shape == DrillShape::Circle
        || (pad.padstack.drill.shape == DrillShape::Oblong && size.x == size.y)
}

/// `padOrientationDiffers`: a turn that a round, or half-turn symmetric, pad doesn't show
/// doesn't count.
fn pad_orientation_differs(a: &Pad, a_fp: &TransformTrs, b: &Pad, b_fp: &TransformTrs) -> bool {
    let mut delta =
        (a.lib_orientation.normalized().0 - b.lib_orientation.normalized().0).abs() % 360.0;
    if delta > 180.0 {
        delta = 360.0 - delta;
    }
    if delta <= EPSILON_D {
        return false;
    }
    if a.padstack.mode() != b.padstack.mode() || a.padstack.drill.shape != b.padstack.drill.shape {
        return true;
    }
    // A slot turns with the pad even when the copper doesn't.
    let mut circular = is_round_drill(a, a_fp) && is_round_drill(b, b_fp);
    let mut half_turn_symmetric = true;
    for layer in a.padstack.unique_layers() {
        let shape = a.shape(layer);
        if shape != b.shape(layer) {
            return true;
        }
        circular &= is_round(a, layer, a_fp);
        half_turn_symmetric &= matches!(
            shape,
            PadShape::Circle | PadShape::Rectangle | PadShape::Oval | PadShape::RoundRect
        );
        // An off-centre or skewed shape moves when the pad turns.
        let zero = Vector2I::default();
        if a.offset(layer, Some(a_fp)) != zero
            || b.offset(layer, Some(b_fp)) != zero
            || a.padstack.trapezoid_delta_size(layer) != zero
            || b.padstack.trapezoid_delta_size(layer) != zero
        {
            return true;
        }
    }
    !circular && !(half_turn_symmetric && (delta - 180.0).abs() <= EPSILON_D)
}

/// `padNeedsUpdate`, with no reporter.
fn pad_needs_update(a: &Pad, b: &Pad, side: &PadSide, b_fp: &TransformTrs) -> bool {
    let a_fp = side.transform;
    if a.length_pad_to_die != b.length_pad_to_die
        || pt_differs(
            a.fp_relative_position(Some(a_fp)),
            b.fp_relative_position(Some(b_fp)),
        )
        || a.number != b.number
    {
        return true;
    }
    // The pin function and type come from the schematic, not the library.
    let mut layer_settings_differ = a.remove_unconnected() != b.remove_unconnected();
    // `KeepTopBottom` means nothing unless `RemoveUnconnected` is set.
    if a.remove_unconnected() {
        layer_settings_differ |= a.keep_top_bottom() != b.keep_top_bottom();
    }
    let normalized = |l: LayerSet| LayerSet(l.0 & side.enabled.0);
    if layer_settings_differ
        || !layers_match_with_inner_expansion(
            normalized(a.layer_set()),
            normalized(b.layer_set()),
            side.expand,
        )
    {
        return true;
    }
    if a.attribute() != b.attribute() || a.property != b.property {
        return true;
    }
    if pad_orientation_differs(a, a_fp, b, b_fp) {
        return true;
    }
    for layer in a.padstack.unique_layers() {
        let shape = a.shape(layer);
        if shape != b.shape(layer)
            || a.size(layer, Some(a_fp)) != b.size(layer, Some(b_fp))
            || a.padstack.trapezoid_delta_size(layer) != b.padstack.trapezoid_delta_size(layer)
        {
            return true;
        }
        if matches!(shape, PadShape::RoundRect | PadShape::ChamferedRect)
            && d_differs(
                a.padstack.round_rect_radius_ratio(layer),
                b.padstack.round_rect_radius_ratio(layer),
            )
        {
            return true;
        }
        if shape == PadShape::ChamferedRect
            && (d_differs(
                a.padstack.chamfer_ratio(layer),
                b.padstack.chamfer_ratio(layer),
            ) || a.padstack.chamfer_positions(layer) != b.padstack.chamfer_positions(layer))
        {
            return true;
        }
        if pt_differs(a.offset(layer, Some(a_fp)), b.offset(layer, Some(b_fp))) {
            return true;
        }
    }
    if a.padstack.drill.shape != b.padstack.drill.shape
        || a.drill_size(Some(a_fp)) != b.drill_size(Some(b_fp))
    {
        return true;
    }
    a.padstack.unique_layers().into_iter().any(|layer| {
        let (pa, pb) = (a.padstack.primitives(layer), b.padstack.primitives(layer));
        pa.len() != pb.len()
            || pa
                .iter()
                .zip(pb)
                .any(|(x, y)| primitive_needs_update(&x.shape, &y.shape))
    })
}

/// `zoneNeedsUpdate`, with no reporter.
fn zone_needs_update(a: &Zone, b: &Zone, enabled: LayerSet) -> bool {
    if a.corner_smoothing != b.corner_smoothing
        || a.corner_radius != b.corner_radius
        || a.name != b.name
        || a.priority != b.priority
        || a.is_rule_area != b.is_rule_area
        || a.do_not_allow_zone_fills != b.do_not_allow_zone_fills
        || a.do_not_allow_footprints != b.do_not_allow_footprints
        || a.do_not_allow_pads != b.do_not_allow_pads
        || a.do_not_allow_tracks != b.do_not_allow_tracks
        || a.do_not_allow_vias != b.do_not_allow_vias
        || a.placement_area_enabled != b.placement_area_enabled
    {
        return true;
    }
    if a.placement_area_enabled
        && b.placement_area_enabled
        && (a.placement_area_source_type != b.placement_area_source_type
            || a.placement_area_source != b.placement_area_source)
    {
        return true;
    }
    // In1.Cu on a rule area says whether its inner layers may expand.
    let inner_expansion = b.layer_set().contains(PcbLayerId::IN1_CU);
    if !layers_match_with_inner_expansion(
        a.layer_set(),
        LayerSet(b.layer_set().0 & enabled.0),
        inner_expansion,
    ) {
        return true;
    }
    if a.pad_connection != b.pad_connection
        || a.local_clearance() != b.local_clearance()
        || a.thermal_relief_gap != b.thermal_relief_gap
        || a.thermal_relief_spoke_width != b.thermal_relief_spoke_width
        || a.min_thickness != b.min_thickness
        || a.island_removal_mode != b.island_removal_mode
        || a.min_island_area != b.min_island_area
        || a.fill_mode() != b.fill_mode()
        || a.hatch_thickness != b.hatch_thickness
        || a.hatch_gap != b.hatch_gap
        || d_differs(a.hatch_orientation.0, b.hatch_orientation.0)
        || a.hatch_smoothing_level != b.hatch_smoothing_level
        || a.hatch_smoothing_value != b.hatch_smoothing_value
        || a.hatch_hole_min_area != b.hatch_hole_min_area
    {
        return true;
    }
    // The hatch border algorithm is only shown, so it isn't compared.
    let (ao, bo) = (&a.outline, &b.outline);
    if total_vertices(ao) != total_vertices(bo) || ao.outline_count() != bo.outline_count() {
        return true;
    }
    ao.polys.iter().zip(&bo.polys).any(|(pa, pb)| {
        pa.len() != pb.len()
            || pa
                .iter()
                .zip(pb)
                .any(|(x, y)| !compare_geometry(x, y, true, EPSILON))
    })
}

/// `zonesNeedUpdate`: the zones in order, else a full bipartite matching, since inner layer
/// expansion lets a board zone match a library zone in any position.
fn zones_need_update(a: &[&Zone], b: &[&Zone], enabled: LayerSet) -> bool {
    let count = a.len();
    if b.len() != count {
        return true;
    }
    if a.iter()
        .zip(b)
        .all(|(x, y)| !zone_needs_update(x, y, enabled))
    {
        return false;
    }
    let compatible: Vec<Vec<bool>> = a
        .iter()
        .map(|x| {
            b.iter()
                .map(|y| !zone_needs_update(x, y, enabled))
                .collect()
        })
        .collect();
    let mut board_for_lib: Vec<Option<usize>> = vec![None; count];
    fn augment(
        zone: usize,
        compatible: &[Vec<bool>],
        visited: &mut [bool],
        board_for_lib: &mut [Option<usize>],
    ) -> bool {
        for lib in 0..compatible.len() {
            if !compatible[zone][lib] || visited[lib] {
                continue;
            }
            visited[lib] = true;
            let free = match board_for_lib[lib] {
                None => true,
                Some(other) => augment(other, compatible, visited, board_for_lib),
            };
            if free {
                board_for_lib[lib] = Some(zone);
                return true;
            }
        }
        false
    }
    let mut unmatched = false;
    for zone in 0..count {
        let mut visited = vec![false; count];
        if !augment(zone, &compatible, &mut visited, &mut board_for_lib) {
            unmatched = true;
        }
    }
    unmatched
}
