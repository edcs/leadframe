// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_SHAPE) @ 97647cd
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A shape holds the values the file gave, which are the library-frame values inside a footprint: the work that bakes them into the board frame (`OverrideLibCoords`, `RebakeFromLib`, the stroke width scale) belongs to the footprint family. A bezier curve's flattened points and an ellipse's computed end points are derived data and aren't built. `gr_bbox` and `gr_vector` are read as `gr_rect` and `gr_line`, as KiCad does, though the board reader only sends it the heads `parseBOARD_unchecked` hands to this function.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `gr_line`, `gr_rect`, `gr_arc`, `gr_circle`, `gr_poly`, `gr_curve`, `gr_ellipse` and
//! `gr_ellipse_arc`, and their `fp_` forms.

use lf_board::{FillMode, PcbLayerId, Shape, ShapeKind, Stroke};
use lf_geom::{EdaAngle, Vector2I, ki_round};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{bad, child_list, double, end, units};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_board_item_layers_as_mask,
    parse_custom_property, parse_net, parse_outline_points, parse_point, parse_uuid, parse_xy,
};
use super::stroke_params::{parse_line_ending, parse_stroke};
use crate::reader::ReadError;

/// `LEGACY_ARC_FORMATTING`: the last version with the old arc layout.
const LEGACY_ARC_FORMATTING: u32 = 20210925;

/// `DEFAULT_LINE_WIDTH` in millimetres.
const DEFAULT_LINE_WIDTH: f64 = 0.10;

/// The width the parser gives an unfilled shape that has none.
pub(crate) fn default_line_width() -> i32 {
    ki_round(DEFAULT_LINE_WIDTH * lf_geom::IU_PER_MM)
}

/// What an item is parsed under: the `aParent` of KiCad's item parsers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Parent {
    Board,
    Footprint,
}

/// The shape a head such as `gr_arc` or `fp_line` stands for.
fn shape_kind(head: &str) -> Option<ShapeKind> {
    let name = head
        .strip_prefix("gr_")
        .or_else(|| head.strip_prefix("fp_"))?;
    Some(match name {
        "arc" => ShapeKind::Arc,
        "circle" => ShapeKind::Circle,
        "curve" => ShapeKind::Bezier,
        "rect" | "bbox" => ShapeKind::Rectangle,
        "line" | "vector" => ShapeKind::Segment,
        "poly" => ShapeKind::Poly,
        "ellipse" => ShapeKind::Ellipse,
        "ellipse_arc" => ShapeKind::EllipseArc,
        _ => return None,
    })
}

/// The next child as a list with this head, `NeedLEFT` and the head check in one.
fn next_list<'a>(
    children: &'a [Node],
    at: &mut usize,
    head: &str,
    section: &str,
) -> Result<&'a [Node], ReadError> {
    match children.get(*at) {
        Some(n) if n.head() == Some(head) => {
            *at += 1;
            Ok(n.children())
        }
        _ => Err(bad(section, format!("expecting ({head}"))),
    }
}

/// `parsePCB_SHAPE`.
pub(crate) fn parse_pcb_shape(
    node: &Node,
    ctx: &mut ReadContext,
    parent: Parent,
) -> Result<Shape, ReadError> {
    let section = node.head().unwrap_or("gr_line");
    let kind = shape_kind(section).ok_or_else(|| {
        bad(
            section,
            if parent == Parent::Footprint {
                "expecting fp_arc, fp_circle, fp_curve, fp_ellipse, fp_ellipse_arc, fp_line, fp_poly or fp_rect"
            } else {
                "expecting gr_arc, gr_circle, gr_curve, gr_ellipse, gr_ellipse_arc, gr_vector, gr_line, gr_poly, gr_rect or gr_bbox"
            },
        )
    })?;

    let mut shape = Shape {
        kind,
        ..Shape::default()
    };
    let mut stroke = Stroke::new(0, lf_board::LineStyle::Solid);
    let children = node.children();
    let mut at = 0;

    // Ellipses carry their values in the loop below.
    if !matches!(kind, ShapeKind::Ellipse | ShapeKind::EllipseArc) {
        if matches!(children.first(), Some(Node::Symbol(s)) if s == "locked") {
            shape.locked = true;
            at = 1;
        }
        parse_geometry(
            &mut shape,
            kind,
            children,
            &mut at,
            ctx.version,
            parent,
            section,
        )?;
    }

    let mut found_fill = false;
    let mut ellipse = shape.ellipse;

    for child in &children[at..] {
        let (head, a) = child_list(child, section)?;
        match head {
            // Legacy token; ignore the value.
            "angle" => {
                double(a.first(), section, "arc angle")?;
                end(a, 1, section)?;
            }
            "layer" => shape.layer = parse_board_item_layer(a, ctx, section)?,
            "layers" => {
                let mask = parse_board_item_layers_as_mask(a, section)?;
                set_layer_set(&mut shape, mask);
            }
            "solder_mask_margin" => {
                shape.solder_mask_margin =
                    Some(units(a.first(), section, "local solder mask margin value")?);
                end(a, 1, section)?;
            }
            // Legacy token.
            "width" => {
                stroke.width = units(a.first(), section, "width")?;
                end(a, 1, section)?;
            }
            "radius" => {
                shape.corner_radius = units(a.first(), section, "corner radius")?;
                end(a, 1, section)?;
            }
            "stroke" => parse_stroke(a, &mut stroke, section)?,
            "tstamp" | "uuid" => shape.uuid = parse_uuid(a, section)?,
            "fill" => {
                found_fill = true;
                for arg in a {
                    let token = match arg {
                        Node::Symbol(s) | Node::Str(s) => s.as_str(),
                        other => other.head().unwrap_or(""),
                    };
                    shape.fill = match token {
                        // `yes` was used to indicate filling when first introduced, so it
                        // is a solid fill.
                        "yes" | "solid" => FillMode::FilledShape,
                        "none" | "no" => FillMode::NoFill,
                        "hatch" => FillMode::Hatch,
                        "reverse_hatch" => FillMode::ReverseHatch,
                        "cross_hatch" => FillMode::CrossHatch,
                        _ => {
                            return Err(bad(
                                section,
                                "expecting yes, no, solid, none, hatch, reverse_hatch or cross_hatch",
                            ));
                        }
                    };
                }
            }
            // Legacy token; ignore the value.
            "status" => {
                match a.first() {
                    Some(Node::Number(_) | Node::Symbol(_)) => {}
                    _ => return Err(bad(section, "expecting a number")),
                }
                end(a, 1, section)?;
            }
            // "(locked)" from 5.99 development, and "(locked yes)" from modern times.
            "locked" => shape.locked = maybe_absent_bool(child, true, section)?,
            "net" => shape.net = parse_net(a, ctx, section)?,
            "center" => {
                ellipse.center = parse_point(a, section)?;
            }
            "major_radius" => {
                ellipse.major_radius = units(a.first(), section, "major radius")?;
                end(a, 1, section)?;
            }
            "minor_radius" => {
                ellipse.minor_radius = units(a.first(), section, "minor radius")?;
                end(a, 1, section)?;
            }
            "rotation_angle" => {
                ellipse.rotation = EdaAngle(double(a.first(), section, "rotation angle")?);
                end(a, 1, section)?;
            }
            "start_angle" => {
                ellipse.start_angle = EdaAngle(double(a.first(), section, "start angle")?);
                end(a, 1, section)?;
            }
            "end_angle" => {
                ellipse.end_angle = EdaAngle(double(a.first(), section, "end angle")?);
                end(a, 1, section)?;
            }
            "start_shape" => shape.start_ending = parse_line_ending(a, section)?,
            "end_shape" => shape.end_ending = parse_line_ending(a, section)?,
            "custom_property" => {
                parse_custom_property(a, &mut shape.custom_properties, section)?;
            }
            _ => {
                return Err(bad(
                    section,
                    "expecting layer, width, fill, tstamp, uuid, locked, net, status, solder_mask_margin, center, major_radius, minor_radius, rotation_angle, start_angle, end_angle, start_shape, end_shape, or custom_property",
                ));
            }
        }
    }

    if !found_fill {
        // Legacy versions didn't have a filled flag but allowed some shapes to indicate they
        // should be filled by specifying a 0 stroke-width.
        if stroke.width == 0 && matches!(shape.kind, ShapeKind::Rectangle | ShapeKind::Circle) {
            shape.fill = FillMode::FilledShape;
        } else if shape.kind == ShapeKind::Poly && shape.layer != PcbLayerId::EDGE_CUTS {
            // Polygons on non-Edge_Cuts layers were always filled.
            shape.fill = FillMode::FilledShape;
        }
    }

    // Only filled shapes may have a zero line-width. This is not permitted in KiCad but some
    // external tools can generate invalid files.
    if stroke.width <= 0 && !shape.is_any_fill() {
        stroke.width = ki_round(DEFAULT_LINE_WIDTH * lf_geom::IU_PER_MM);
    }
    shape.stroke = stroke;

    if matches!(shape.kind, ShapeKind::Ellipse | ShapeKind::EllipseArc) {
        shape.ellipse = ellipse;
    }
    Ok(shape)
}

/// `PCB_SHAPE::SetLayerSet`: the copper layer a shape sits on, and whether it is open on the
/// solder mask.
fn set_layer_set(shape: &mut Shape, mask: lf_board::LayerSet) {
    for id in 0..PcbLayerId::COUNT {
        let layer = PcbLayerId(id);
        if !mask.contains(layer) {
            continue;
        }
        if layer.is_copper() {
            shape.layer = layer;
        } else if layer == PcbLayerId::F_MASK || layer == PcbLayerId::B_MASK {
            shape.has_solder_mask = true;
        }
    }
}

/// The geometry children that come first, in the order each shape needs them.
fn parse_geometry(
    shape: &mut Shape,
    kind: ShapeKind,
    children: &[Node],
    at: &mut usize,
    version: u32,
    parent: Parent,
    section: &str,
) -> Result<(), ReadError> {
    match kind {
        ShapeKind::Arc => {
            if version <= LEGACY_ARC_FORMATTING {
                // In legacy files the start keyword actually gives the arc centre...
                let center = parse_point(next_list(children, at, "start", section)?, section)?;
                // ... and the end keyword gives the start point of the arc.
                shape.start = parse_point(next_list(children, at, "end", section)?, section)?;
                let a = next_list(children, at, "angle", section)?;
                let angle = double(a.first(), section, "arc angle")?;
                end(a, 1, section)?;
                set_arc_angle_and_end(shape, center, EdaAngle(angle));
            } else {
                let start = parse_point(next_list(children, at, "start", section)?, section)?;
                let mid = parse_point(next_list(children, at, "mid", section)?, section)?;
                let arc_end = parse_point(next_list(children, at, "end", section)?, section)?;
                shape.set_arc_or_segment(start, mid, arc_end);
            }
        }
        ShapeKind::Circle => {
            shape.start = parse_point(next_list(children, at, "center", section)?, section)?;
            shape.end = parse_point(next_list(children, at, "end", section)?, section)?;
        }
        ShapeKind::Bezier => {
            let pts = next_list(children, at, "pts", section)?;
            shape.start = parse_xy(pts.first(), section)?;
            shape.bezier_c1 = parse_xy(pts.get(1), section)?;
            shape.bezier_c2 = parse_xy(pts.get(2), section)?;
            shape.end = parse_xy(pts.get(3), section)?;
            end(pts, 4, section)?;
        }
        ShapeKind::Rectangle => {
            shape.start = parse_point(next_list(children, at, "start", section)?, section)?;
            shape.end = parse_point(next_list(children, at, "end", section)?, section)?;
            // Footprint shapes are stored in board-relative coordinates, but we want the
            // normalization to remain in footprint-relative coordinates.
            if parent != Parent::Footprint {
                shape.normalize_rectangle();
            }
        }
        ShapeKind::Segment => {
            shape.start = parse_point(next_list(children, at, "start", section)?, section)?;
            shape.end = parse_point(next_list(children, at, "end", section)?, section)?;
        }
        ShapeKind::Poly => {
            let pts = next_list(children, at, "pts", section)?;
            let mut outline = lf_geom::ShapeLineChain::new();
            for point in pts {
                parse_outline_points(point, &mut outline, section)?;
            }
            // `SetPolyPoints( {} )` makes a closed outline from the points as they are. A last
            // point that repeats the first is then merged, but A B A is kept, as two points are
            // too few to save.
            outline.closed = true;
            if outline.point_count() > 3 {
                outline.set_closed(true);
            }
            shape.poly.add_outline(outline);
        }
        // Ellipses give everything in the token loop.
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {}
    }
    Ok(())
}

/// `EDA_SHAPE::SetArcAngleAndEnd( angle, true )` after the centre and the start are set: the
/// end is the start turned by the angle, and a negative angle swaps the ends. The middle point
/// is the one `GetArcMid` computes, as nothing is cached for a legacy arc.
fn set_arc_angle_and_end(shape: &mut Shape, center: Vector2I, angle: EdaAngle) {
    let mut a = angle;
    a.normalize720();
    shape.end = shape.start.rotate_about(center, -a);
    if angle.0 < 0.0 {
        std::mem::swap(&mut shape.start, &mut shape.end);
    }
    shape.arc_mid = lf_board::pcb_shape::computed_arc_mid(shape.start, shape.end, center);
}

#[cfg(test)]
mod tests {
    use lf_board::{Board, BoardItem};

    use crate::reader::{read_board, read_footprint};
    use crate::writer::write_board;

    const HEAD: &str = "(kicad_pcb (version 20261217) (generator \"pcbnew\") \
                        (generator_version \"11.0\") (general (thickness 1.6)) \
                        (paper \"A4\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) \
                        (5 \"F.SilkS\" user \"F.Silkscreen\"))";

    fn board_with_poly(points: &str) -> Board {
        read_board(&format!(
            "{HEAD} (gr_poly (pts {points}) (stroke (width 0.1) (type solid)) (fill no) \
             (layer \"F.SilkS\") (uuid \"cccccccc-0000-4000-8000-000000000001\")))"
        ))
        .unwrap()
    }

    /// The outline of the board's one polygon: its points and whether it is closed.
    fn outline(board: &Board) -> (usize, bool) {
        board
            .items()
            .find_map(|(_, item)| match item {
                BoardItem::Shape(s) => {
                    let chain = s.poly.outline(0);
                    Some((chain.point_count(), chain.is_closed()))
                }
                _ => None,
            })
            .expect("a polygon")
    }

    /// `parsePCB_SHAPE` (eb7a16985a): a closed polygon whose last point repeats the first
    /// reads as the closed polygon without it.
    #[test]
    fn a_repeated_closing_point_is_merged() {
        let board = board_with_poly("(xy 0 0) (xy 10 0) (xy 10 10) (xy 0 0)");
        assert_eq!(outline(&board), (3, true));
    }

    /// Four points that don't repeat the first are all kept.
    #[test]
    fn a_polygon_without_a_repeated_point_keeps_every_point() {
        let board = board_with_poly("(xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)");
        assert_eq!(outline(&board), (4, true));
    }

    /// ac0ce66508: A B A, a triangle with one corner moved onto another, keeps its three
    /// points (`PointCount() > 3` guards the merge), so it survives two saves and loads.
    #[test]
    fn a_b_a_keeps_its_three_points_through_two_saves() {
        let mut board = board_with_poly("(xy 0 0) (xy 10 0) (xy 0 0)");
        assert_eq!(outline(&board), (3, true));
        for _ in 0..2 {
            board = read_board(&write_board(&board).unwrap()).unwrap();
        }
        assert_eq!(outline(&board), (3, true));
    }

    /// The footprint reader merges the repeated point of an `fp_poly` too.
    #[test]
    fn a_footprint_polygon_merges_its_repeated_point() {
        let board = read_footprint(
            "(footprint \"T\" (layer \"F.Cu\") (fp_poly (pts (xy 0 0) (xy 1 0) (xy 1 1) \
             (xy 0 0)) (stroke (width 0.1) (type solid)) (fill no) (layer \"F.SilkS\")))",
        )
        .unwrap();
        assert_eq!(outline(&board), (3, true));
    }
}
