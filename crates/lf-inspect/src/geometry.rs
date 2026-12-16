// Ported from KiCad: pcbnew/pcb_track.cpp (PCB_TRACK::GetEffectiveShape, PCB_ARC::GetEffectiveShape, PCB_VIA::GetEffectiveShape), pcbnew/pad.cpp (PAD::GetEffectiveShape, GetEffectiveHoleShape, through lf_board::pad_shape), pcbnew/pcb_shape.cpp and common/eda_shape.cpp (PCB_SHAPE::GetEffectiveShape, EDA_SHAPE::MakeEffectiveShapes), pcbnew/zone.cpp (ZONE::GetEffectiveShape), pcbnew/footprint.cpp (FOOTPRINT::BuildCourtyardCaches), pcbnew/pcb_text.cpp and common/eda_text.cpp (EDA_TEXT::TextHitTest's box, GetTextBox, GetDrawRotation), pcbnew/pcb_textbox.cpp (PCB_TEXTBOX::GetEffectiveShape), pcbnew/pcb_table.cpp (PCB_TABLE::GetEffectiveShape), pcbnew/pcb_point.cpp (PCB_POINT::GetEffectiveShape), pcbnew/pcb_target.cpp (PCB_TARGET::GetEffectiveShape), pcbnew/pcb_reference_image.cpp and common/reference_image.cpp and common/bitmap_base.cpp (GetSize, updatePPI, updatePixelSizeInIU), pcbnew/pcb_barcode.cpp (AssembleBarcode's placement), libs/kimath/src/geometry/geometry_utils.cpp (GetArcToSegmentCount, through lf_geom::shape_polygon) @ 2608f6001b
// Deliberate differences: geometry comes back as plain shapes in millimetres in the caller's frame, not as SHAPE objects. Arcs, circles in outlines, beziers and ellipses are flattened at the board's maximum error, beziers and ellipses in even steps. A custom pad isn't merged into one polygon: its anchor and each primitive come back as separate polygons (a segment, arc or bezier primitive as ovals along it, a circle as its outer edge, a rectangle or polygon as its outline without its stroke). A footprint's courtyard chains its shapes with KiCad's 0.02 mm epsilon, but a side whose shapes don't close comes back empty, and holes are found by containment rather than by ConvertOutlineToPolygon. A text's box is measured with the stroke font, or from its cached outline glyphs when the cache matches the text shown. A table is the box around all its cells, without its border strokes. A reference image is its turned quad rather than the axis-aligned box around it, and only PNG and JPEG headers are read for its size and resolution. A barcode is its width-by-height quad, a stand-in (see `is_approximate`). Groups, generators, constraints and drill maps have no geometry of their own (`none`). A dimension carries its value and units; its shapes are left empty until its `Update` is ported.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item geometry: each item's exact shape, in millimetres in a coordinate frame.

use std::collections::{BTreeMap, HashMap};

use lf_board::eda_text::is_stroke_font_name;
use lf_board::pad_shape::{PadPolygon, round_rect_radius, transform_shape_to_polygon};
use lf_board::padstack::DrillShape;
use lf_board::text_vars::{TextEnv, shown_text};
use lf_board::{
    Barcode, Board, BoardChild, BoardItem, DimUnits, Dimension, EdaText, Footprint, ItemId,
    LayerSet, Pad, PcbLayerId, ReferenceImage, Shape, ShapeKind, Table, Text, TextBox, Zone,
};
use lf_geom::arc::calc_arc_center;
use lf_geom::shape_polygon::{
    get_arc_to_segment_count, transform_circle_to_polygon, transform_oval_to_polygon,
};
use lf_geom::{
    EdaAngle, IU_PER_MM, ShapeLineChain, ShapePolySet, TransformTrs, Vector2I, ki_round,
    rotate_point_f64,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::frame::{PointMm, ResolvedFrame};

/// What `item_geometry` includes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct GeometryOptions {
    /// Include a zone's stored fill polygons, layer by layer. They can be large.
    pub include_fill: bool,
}

/// A polygon: its outline and its holes, each a closed ring of points (the last point
/// isn't repeated).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PolygonMm {
    pub outline: Vec<PointMm>,
    pub holes: Vec<Vec<PointMm>>,
}

/// A pad's hole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Drill {
    /// `none` (no hole, as for an SMD pad), `circle` or `oblong`.
    pub shape: String,
    /// The hole's width and height before the pad turns.
    pub size_mm: PointMm,
    /// How far the pad's shape sits from its hole, in the pad's own axes before it turns.
    pub offset_mm: PointMm,
}

/// A pad's shape on some of its layers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PadLayerShape {
    /// The layers that have this shape, by name.
    pub layers: Vec<String>,
    /// The shape as closed rings of points. Most pads have one; a custom pad has its anchor
    /// and one per primitive, overlapping.
    pub polygons: Vec<Vec<PointMm>>,
}

/// A footprint's courtyard on each side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Courtyard {
    pub front: Vec<PolygonMm>,
    pub back: Vec<PolygonMm>,
}

/// An item's exact shape, in the frame it was asked for. Lengths are in millimetres and
/// angles in degrees, anticlockwise as seen on screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Geometry {
    /// A straight line of a width: a track, or a drawn line.
    Segment {
        start: PointMm,
        end: PointMm,
        width_mm: f64,
    },
    /// An arc through `start`, `mid` and `end`.
    Arc {
        start: PointMm,
        mid: PointMm,
        end: PointMm,
        center: PointMm,
        radius_mm: f64,
        width_mm: f64,
    },
    Circle {
        center: PointMm,
        radius_mm: f64,
        width_mm: f64,
        filled: bool,
    },
    /// A rectangle by its four corners, in order.
    Rect {
        corners: Vec<PointMm>,
        corner_radius_mm: f64,
        width_mm: f64,
        filled: bool,
    },
    /// Polygons with holes, arcs flattened.
    Polygon {
        polygons: Vec<PolygonMm>,
        width_mm: f64,
        filled: bool,
    },
    /// An open run of points of a width: an elliptical arc, flattened.
    Polyline { points: Vec<PointMm>, width_mm: f64 },
    /// A cubic Bezier: its four control points, and the curve flattened.
    Bezier {
        control_points: Vec<PointMm>,
        points: Vec<PointMm>,
        width_mm: f64,
    },
    /// A pad: its centre, its shape on its copper layers (or its other layers when it has no
    /// copper), and its hole.
    Pad {
        position: PointMm,
        shapes: Vec<PadLayerShape>,
        drill: Drill,
    },
    /// A via: its centre, outer diameter, drill and the layers it spans.
    Via {
        position: PointMm,
        diameter_mm: f64,
        drill_mm: f64,
        layers: [String; 2],
    },
    /// A zone: its outline, and with `include_fill` its stored fill by layer name.
    Zone {
        outline: Vec<PolygonMm>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<BTreeMap<String, Vec<PolygonMm>>>,
    },
    /// A footprint: its anchor, its angle, and its courtyard on each side.
    Footprint {
        position: PointMm,
        rotation_deg: f64,
        courtyard: Courtyard,
    },
    /// A dimension: the value it measures, in its own units (`mm`, `mils` or `in`).
    Dimension {
        value: f64,
        units: String,
        shapes: Vec<Geometry>,
    },
    /// A text: where it is anchored, its angle, and the box around it as four corners.
    Text {
        anchor: PointMm,
        angle_deg: f64,
        polygon: Vec<PointMm>,
    },
    /// A reference image: its four corners.
    Image { corners: Vec<PointMm> },
    /// A barcode: its four corners.
    Barcode { corners: Vec<PointMm> },
    /// An item that has no shape of its own, such as a group.
    None,
}

/// What every shape needs: the board, the frame, and how finely curves are cut.
struct Ctx<'a> {
    board: &'a Board,
    frame: &'a ResolvedFrame,
    max_error: i32,
}

impl Ctx<'_> {
    fn pt(&self, p: Vector2I) -> PointMm {
        self.frame.to_frame(p)
    }

    fn ptf(&self, p: (f64, f64)) -> PointMm {
        self.frame.to_frame_f64(p.0, p.1)
    }

    fn mm(&self, iu: f64) -> f64 {
        iu / IU_PER_MM
    }

    fn ring(&self, pts: &[(f64, f64)]) -> Vec<PointMm> {
        pts.iter().map(|p| self.ptf(*p)).collect()
    }
}

fn f(p: Vector2I) -> (f64, f64) {
    (f64::from(p.x), f64::from(p.y))
}

/// The footprint that owns an item, if one does.
pub(crate) fn owner_footprint<'a>(board: &'a Board, id: &ItemId) -> Option<&'a Footprint> {
    board.children.iter().find_map(|c| match c {
        BoardChild::Item(fid) => match board.item(fid) {
            Some(BoardItem::Footprint(fp)) if owns(fp, id) => Some(&**fp),
            _ => None,
        },
        BoardChild::Raw(_) => None,
    })
}

/// Whether a footprint lists an item among its children.
fn owns(fp: &Footprint, id: &ItemId) -> bool {
    [
        &fp.pads,
        &fp.drawings,
        &fp.fields,
        &fp.zones,
        &fp.points,
        &fp.groups,
        &fp.constraints,
    ]
    .iter()
    .any(|ids| ids.contains(id))
}

/// An item's geometry in `frame`, or `None` when the board has no item with that id. An item
/// a footprint owns is placed through the footprint's transform. Finding that footprint walks
/// the board; a caller asking about many items builds [`footprint_owners`] once and calls
/// [`item_geometry_with_owner`].
pub fn item_geometry(
    board: &Board,
    id: &ItemId,
    frame: &ResolvedFrame,
    opts: &GeometryOptions,
) -> Option<Geometry> {
    let fp = match board.item(id)? {
        BoardItem::Footprint(_) | BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => {
            None
        }
        _ => owner_footprint(board, id),
    };
    geometry_of(board, id, fp, frame, opts)
}

/// Each footprint child's footprint, from one walk over the board.
pub fn footprint_owners(board: &Board) -> HashMap<ItemId, ItemId> {
    let mut owners = HashMap::new();
    for child in &board.children {
        if let BoardChild::Item(fid) = child
            && let Some(BoardItem::Footprint(fp)) = board.item(fid)
        {
            for list in [
                &fp.pads,
                &fp.drawings,
                &fp.fields,
                &fp.zones,
                &fp.points,
                &fp.groups,
                &fp.constraints,
            ] {
                owners.extend(list.iter().map(|id| (*id, *fid)));
            }
        }
    }
    owners
}

/// [`item_geometry`] for an item whose owning footprint, if any, is already known, as
/// [`footprint_owners`] gives it.
pub fn item_geometry_with_owner(
    board: &Board,
    id: &ItemId,
    owner: Option<&ItemId>,
    frame: &ResolvedFrame,
    opts: &GeometryOptions,
) -> Option<Geometry> {
    let fp = owner.and_then(|o| match board.item(o) {
        Some(BoardItem::Footprint(fp)) => Some(&**fp),
        _ => None,
    });
    geometry_of(board, id, fp, frame, opts)
}

fn geometry_of(
    board: &Board,
    id: &ItemId,
    fp: Option<&Footprint>,
    frame: &ResolvedFrame,
    opts: &GeometryOptions,
) -> Option<Geometry> {
    let item = board.item(id)?;
    let ctx = Ctx {
        board,
        frame,
        max_error: board.design_settings.legacy.max_error.max(1),
    };
    let t = fp.map(|f| &f.transform);
    Some(match item {
        BoardItem::Track(track) => Geometry::Segment {
            start: ctx.pt(track.start),
            end: ctx.pt(track.end),
            width_mm: ctx.mm(f64::from(track.width)),
        },
        BoardItem::Arc(arc) => arc_geometry(
            &ctx,
            arc.track.start,
            arc.mid,
            arc.track.end,
            arc.track.width,
        ),
        BoardItem::Via(via) => {
            let (top, bottom) = via.layer_pair();
            // As the renderer reads it: the default net class gives a via without its own
            // drill its drill.
            let netclass = &board.design_settings.net_settings.default_netclass;
            let drill = via.drill_value((netclass.via_drill, netclass.microvia_drill));
            Geometry::Via {
                position: ctx.pt(via.position),
                diameter_mm: ctx.mm(f64::from(via.width(top))),
                drill_mm: ctx.mm(f64::from(drill)),
                layers: [top.name(), bottom.name()],
            }
        }
        BoardItem::Pad(pad) => pad_geometry(&ctx, pad, t),
        BoardItem::Shape(shape) => shape_geometry(&ctx, shape, t),
        BoardItem::Zone(zone) => zone_geometry(&ctx, zone, t, opts),
        BoardItem::Footprint(fp) => Geometry::Footprint {
            position: ctx.pt(fp.position()),
            rotation_deg: frame.angle_to_frame(fp.orientation()),
            courtyard: Courtyard {
                front: courtyard(&ctx, fp, PcbLayerId::F_CRTYD),
                back: courtyard(&ctx, fp, PcbLayerId::B_CRTYD),
            },
        },
        BoardItem::Text(text) => text_geometry(&ctx, text, fp),
        BoardItem::Field(field) => text_geometry(&ctx, &field.text, fp),
        BoardItem::TextBox(tb) => text_box_geometry(&ctx, tb, t),
        BoardItem::Table(table) => table_geometry(&ctx, table, t),
        BoardItem::DrillChart(chart) => table_geometry(&ctx, &chart.table, t),
        BoardItem::Dimension(dim) => dimension_geometry(dim),
        BoardItem::Point(point) => {
            let c = f(point.position(t));
            let h = f64::from(point.size) / 2.0;
            Geometry::Rect {
                corners: ctx.ring(&[
                    (c.0 - h, c.1 - h),
                    (c.0 + h, c.1 - h),
                    (c.0 + h, c.1 + h),
                    (c.0 - h, c.1 + h),
                ]),
                corner_radius_mm: 0.0,
                width_mm: 0.0,
                filled: false,
            }
        }
        BoardItem::Target(target) => Geometry::Circle {
            center: ctx.pt(target.pos),
            radius_mm: ctx.mm(f64::from(target.size / 2)),
            width_mm: ctx.mm(f64::from(target.width)),
            filled: false,
        },
        BoardItem::Barcode(barcode) => Geometry::Barcode {
            corners: barcode_corners(&ctx, barcode, t),
        },
        BoardItem::ReferenceImage(image) => Geometry::Image {
            corners: image_corners(&ctx, image),
        },
        BoardItem::Group(_)
        | BoardItem::Generator(_)
        | BoardItem::Constraint(_)
        | BoardItem::DrillMap(_) => Geometry::None,
    })
}

/// `PCB_BARCODE`'s stand-in and outline-font text without a cache matching what it shows:
/// the item is drawn and measured as a labelled approximation.
pub fn is_approximate(board: &Board, id: &ItemId) -> bool {
    let Some(item) = board.item(id) else {
        return false;
    };
    let uncached = |text: &EdaText, layer: PcbLayerId| {
        if is_stroke_font_name(&text.attributes.font_name) {
            return false;
        }
        let fp = owner_footprint(board, id);
        let shown = shown(board, &text.text, layer, fp);
        !text.render_cache.as_ref().is_some_and(|c| c.text == shown)
    };
    match item {
        BoardItem::Barcode(_) => true,
        BoardItem::Text(t) => uncached(&t.text, t.layer),
        BoardItem::Field(field) => uncached(&field.text.text, field.text.layer),
        BoardItem::Dimension(d) => uncached(&d.text.text, d.text.layer),
        BoardItem::TextBox(tb) => uncached(&tb.text, tb.shape.layer),
        BoardItem::Table(table) => table
            .cells
            .iter()
            .any(|c| uncached(&c.text_box.text, table.layer)),
        _ => false,
    }
}

/// The text as shown, with the board's own variables resolved.
fn shown(board: &Board, source: &str, layer: PcbLayerId, fp: Option<&Footprint>) -> String {
    let variables = BTreeMap::new();
    let env = TextEnv {
        board,
        variables: &variables,
    };
    shown_text(&env, source, layer, fp)
}

fn arc_geometry(ctx: &Ctx, start: Vector2I, mid: Vector2I, end: Vector2I, width: i32) -> Geometry {
    let center = calc_arc_center(start, mid, end);
    let radius =
        (f64::from(start.x) - f64::from(center.x)).hypot(f64::from(start.y) - f64::from(center.y));
    Geometry::Arc {
        start: ctx.pt(start),
        mid: ctx.pt(mid),
        end: ctx.pt(end),
        center: ctx.pt(center),
        radius_mm: ctx.mm(radius),
        width_mm: ctx.mm(f64::from(width)),
    }
}

/// The circle through three points, as `(centre, radius)`, or `None` when they are in line.
fn circumcircle(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Option<((f64, f64), f64)> {
    let d = 2.0 * (a.0 * (b.1 - c.1) + b.0 * (c.1 - a.1) + c.0 * (a.1 - b.1));
    if d.abs() < f64::EPSILON {
        return None;
    }
    let sq = |p: (f64, f64)| p.0 * p.0 + p.1 * p.1;
    let ux = (sq(a) * (b.1 - c.1) + sq(b) * (c.1 - a.1) + sq(c) * (a.1 - b.1)) / d;
    let uy = (sq(a) * (c.0 - b.0) + sq(b) * (a.0 - c.0) + sq(c) * (b.0 - a.0)) / d;
    let r = (a.0 - ux).hypot(a.1 - uy);
    Some(((ux, uy), r))
}

/// An arc through three points as points, cut so no chord strays more than `max_error` from
/// the arc (`GetArcToSegmentCount`). The ends are exact. In line, it is the straight line.
fn arc_points(s: (f64, f64), m: (f64, f64), e: (f64, f64), max_error: i32) -> Vec<(f64, f64)> {
    let Some((c, r)) = circumcircle(s, m, e) else {
        return vec![s, e];
    };
    let tau = std::f64::consts::TAU;
    let a0 = (s.1 - c.1).atan2(s.0 - c.0);
    let am = (m.1 - c.1).atan2(m.0 - c.0);
    let a1 = (e.1 - c.1).atan2(e.0 - c.0);
    let to_end = (a1 - a0).rem_euclid(tau);
    let to_mid = (am - a0).rem_euclid(tau);
    let sweep = if to_mid <= to_end {
        to_end
    } else {
        to_end - tau
    };
    let n = get_arc_to_segment_count(ki_round(r), max_error, sweep.to_degrees()).max(1);
    let mut out: Vec<(f64, f64)> = (0..=n)
        .map(|k| {
            let a = a0 + sweep * f64::from(k) / f64::from(n);
            (c.0 + r * a.cos(), c.1 + r * a.sin())
        })
        .collect();
    out[0] = s;
    let last = out.len() - 1;
    out[last] = e;
    out
}

/// A chain's points with its arcs cut into pieces, as the renderer reads a chain: an arc is
/// stored as its start, middle and end.
fn chain_points(chain: &ShapeLineChain, max_error: i32) -> Vec<(f64, f64)> {
    let pts = &chain.points;
    let n = pts.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let arc = chain.shapes.get(i).and_then(|&(a, b)| {
            [b, a].into_iter().find_map(|k| {
                let arc = chain.arcs.get(usize::try_from(k).ok()?)?;
                let (m, e) = (pts.get(i + 1)?, pts.get(i + 2)?);
                (pts[i] == arc.start && *m == arc.mid && *e == arc.end).then_some(*arc)
            })
        });
        match arc {
            Some(arc) => {
                let flat = arc_points(f(arc.start), f(arc.mid), f(arc.end), max_error);
                out.extend_from_slice(&flat[..flat.len() - 1]);
                i += 2;
            }
            None => {
                out.push(f(pts[i]));
                i += 1;
            }
        }
    }
    out
}

/// A polygon set's polygons, flattened and placed through `place`.
fn poly_set(
    ctx: &Ctx,
    set: &ShapePolySet,
    place: &dyn Fn((f64, f64)) -> (f64, f64),
) -> Vec<PolygonMm> {
    set.polys
        .iter()
        .filter(|poly| !poly.is_empty())
        .map(|poly| {
            let ring = |chain: &ShapeLineChain| -> Vec<PointMm> {
                chain_points(chain, ctx.max_error)
                    .into_iter()
                    .map(|p| ctx.ptf(place(p)))
                    .collect()
            };
            PolygonMm {
                outline: ring(&poly[0]),
                holes: poly[1..].iter().map(ring).collect(),
            }
        })
        .collect()
}

/// Places a library-frame point through a footprint's transform, if any.
fn placer(t: Option<&TransformTrs>) -> impl Fn((f64, f64)) -> (f64, f64) + '_ {
    move |p| match t {
        Some(t) => t.apply_f64(p.0, p.1),
        None => p,
    }
}

/// A cubic Bezier as points, in even steps fine enough for `max_error`, as the renderer cuts
/// it.
fn bezier_points(p: [(f64, f64); 4], max_error: i32) -> Vec<(f64, f64)> {
    let hull: f64 = p
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum();
    let steps = ((hull / f64::from(max_error.max(1))).sqrt().ceil() as usize).clamp(2, 512);
    (0..=steps)
        .map(|k| {
            let t = k as f64 / steps as f64;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (
                a * p[0].0 + b * p[1].0 + c * p[2].0 + d * p[3].0,
                a * p[0].1 + b * p[1].1 + c * p[2].1 + d * p[3].1,
            )
        })
        .collect()
}

/// An ellipse or an elliptical arc as points: `C + R(rotation) (a cos t, b sin t)`, as the
/// renderer cuts it.
fn ellipse_points(shape: &Shape, arc: bool, max_error: i32) -> Vec<(f64, f64)> {
    let e = &shape.ellipse;
    let (a, b) = (f64::from(e.major_radius), f64::from(e.minor_radius));
    let (t0, mut t1) = if arc {
        (e.start_angle.0, e.end_angle.0)
    } else {
        (0.0, 360.0)
    };
    if t1 <= t0 {
        t1 += 360.0;
    }
    let segs = get_arc_to_segment_count(ki_round(a.max(b)), max_error, t1 - t0).max(8) as usize;
    let c = f(e.center);
    // `RotatePoint` turns counter-clockwise on a Y-down screen.
    let r = -e.rotation.0.to_radians();
    let (cr, sr) = (r.cos(), r.sin());
    let count = if arc { segs + 1 } else { segs };
    (0..count)
        .map(|k| {
            let t = (t0 + (t1 - t0) * k as f64 / segs as f64).to_radians();
            let (x, y) = (a * t.cos(), b * t.sin());
            (c.0 + x * cr - y * sr, c.1 + x * sr + y * cr)
        })
        .collect()
}

/// `PCB_SHAPE::GetEffectiveShape`. A footprint's shape is held in its library frame and
/// placed through `t`.
fn shape_geometry(ctx: &Ctx, shape: &Shape, t: Option<&TransformTrs>) -> Geometry {
    let place = placer(t);
    let at = |p: Vector2I| place(f(p));
    let width_mm = ctx.mm(f64::from(shape.width(t)));
    let filled = shape.is_any_fill();
    match shape.kind {
        ShapeKind::Segment => Geometry::Segment {
            start: ctx.ptf(at(shape.start)),
            end: ctx.ptf(at(shape.end)),
            width_mm,
        },
        ShapeKind::Arc => {
            let board = |p: Vector2I| t.map_or(p, |t| t.apply(p));
            arc_geometry(
                ctx,
                board(shape.start),
                board(shape.arc_mid),
                board(shape.end),
                shape.width(t),
            )
        }
        ShapeKind::Circle => {
            let r = f64::from(shape.start.x - shape.end.x)
                .hypot(f64::from(shape.start.y - shape.end.y));
            Geometry::Circle {
                center: ctx.ptf(at(shape.start)),
                radius_mm: ctx.mm(t.map_or(r, |t| t.apply_linear_scale(r))),
                width_mm,
                filled,
            }
        }
        ShapeKind::Rectangle => {
            let (s, e) = (shape.start, shape.end);
            let corners = [s, Vector2I::new(e.x, s.y), e, Vector2I::new(s.x, e.y)].map(at);
            let r = f64::from(shape.corner_radius);
            Geometry::Rect {
                corners: ctx.ring(&corners),
                corner_radius_mm: ctx.mm(t.map_or(r, |t| t.apply_linear_scale(r))),
                width_mm,
                filled,
            }
        }
        ShapeKind::Poly => Geometry::Polygon {
            polygons: poly_set(ctx, &shape.poly, &place),
            width_mm,
            filled,
        },
        ShapeKind::Bezier => {
            let control = [shape.start, shape.bezier_c1, shape.bezier_c2, shape.end].map(f);
            let points: Vec<(f64, f64)> = bezier_points(control, ctx.max_error)
                .into_iter()
                .map(&place)
                .collect();
            Geometry::Bezier {
                control_points: ctx.ring(&control.map(&place)),
                points: ctx.ring(&points),
                width_mm,
            }
        }
        ShapeKind::Ellipse => {
            let pts: Vec<(f64, f64)> = ellipse_points(shape, false, ctx.max_error)
                .into_iter()
                .map(&place)
                .collect();
            Geometry::Polygon {
                polygons: vec![PolygonMm {
                    outline: ctx.ring(&pts),
                    holes: Vec::new(),
                }],
                width_mm,
                filled,
            }
        }
        ShapeKind::EllipseArc => {
            let pts: Vec<(f64, f64)> = ellipse_points(shape, true, ctx.max_error)
                .into_iter()
                .map(&place)
                .collect();
            Geometry::Polyline {
                points: ctx.ring(&pts),
                width_mm,
            }
        }
    }
}

/// `ZONE::GetEffectiveShape`: the outline, and the stored fill when asked for. A footprint's
/// zone outline is in its library frame; its fill is already on the board.
fn zone_geometry(
    ctx: &Ctx,
    zone: &Zone,
    t: Option<&TransformTrs>,
    opts: &GeometryOptions,
) -> Geometry {
    let fill = opts.include_fill.then(|| {
        zone.filled
            .iter()
            .map(|(layer, set)| (layer.name(), poly_set(ctx, set, &|p| p)))
            .collect()
    });
    Geometry::Zone {
        outline: poly_set(ctx, &zone.outline, &placer(t)),
        fill,
    }
}

/// `PAD::GetEffectiveShape` on each copper layer, layers with the same shape together, and
/// the hole.
fn pad_geometry(ctx: &Ctx, pad: &Pad, t: Option<&TransformTrs>) -> Geometry {
    let set = pad.layer_set();
    let copper = LayerSet(set.0 & LayerSet::all_cu_mask().0).seq();
    // A pad with no copper (an aperture pad) has its front copper shape on its own layers.
    let layers: Vec<(PcbLayerId, Vec<PcbLayerId>)> = if copper.is_empty() {
        vec![(PcbLayerId::F_CU, set.seq())]
    } else {
        copper.iter().map(|l| (*l, vec![*l])).collect()
    };
    let mut shapes: Vec<PadLayerShape> = Vec::new();
    for (layer, names) in layers {
        let polygons = pad_polygons(ctx, pad, layer, t);
        let names: Vec<String> = names.iter().map(|l| l.name()).collect();
        match shapes.last_mut() {
            Some(last) if last.polygons == polygons => last.layers.extend(names),
            _ => shapes.push(PadLayerShape {
                layers: names,
                polygons,
            }),
        }
    }

    let drill = pad.drill_size(t);
    let offset = pad.padstack.offset(PcbLayerId::F_CU);
    let shape = if drill.x <= 0 || drill.y <= 0 {
        "none"
    } else {
        match pad.padstack.drill.shape {
            DrillShape::Oblong if drill.x != drill.y => "oblong",
            DrillShape::Undefined => "none",
            _ => "circle",
        }
    };
    let (drill_x, drill_y) = if shape == "none" {
        (0.0, 0.0)
    } else {
        (ctx.mm(f64::from(drill.x)), ctx.mm(f64::from(drill.y)))
    };
    Geometry::Pad {
        position: ctx.pt(pad.position(t)),
        shapes,
        drill: Drill {
            shape: shape.to_string(),
            size_mm: PointMm {
                x: drill_x,
                y: drill_y,
            },
            offset_mm: PointMm {
                x: ctx.mm(f64::from(offset.x)),
                y: ctx.mm(f64::from(offset.y)),
            },
        },
    }
}

/// A pad's shape on one layer, as rings in the frame.
fn pad_polygons(
    ctx: &Ctx,
    pad: &Pad,
    layer: PcbLayerId,
    t: Option<&TransformTrs>,
) -> Vec<Vec<PointMm>> {
    let size = pad.size(layer, t);
    let radius = round_rect_radius(pad, layer, size);
    let ring = |pts: Vec<Vector2I>| pts.into_iter().map(|p| ctx.pt(p)).collect::<Vec<_>>();
    match transform_shape_to_polygon(pad, layer, t, size, radius, 0, ctx.max_error) {
        PadPolygon::Convex(points) => vec![ring(points)],
        PadPolygon::Custom {
            anchor,
            angle,
            origin,
        } => {
            let mut out = vec![ring(anchor)];
            let place = |p: Vector2I| p.rotate(angle) + origin;
            for primitive in pad.padstack.primitives(layer) {
                if primitive.is_proxy_item {
                    continue;
                }
                for poly in primitive_polygons(&primitive.shape, ctx.max_error) {
                    out.push(ring(poly.into_iter().map(place).collect()));
                }
            }
            out
        }
    }
}

/// A custom pad primitive as polygons in the pad's frame: a line as an oval, a curve as ovals
/// along it, a circle as its outer edge, a rectangle or polygon as its outline.
fn primitive_polygons(shape: &Shape, max_error: i32) -> Vec<Vec<Vector2I>> {
    let width = shape.stroke.width.max(0);
    let round = |p: (f64, f64)| Vector2I::new(ki_round(p.0), ki_round(p.1));
    let along = |pts: Vec<(f64, f64)>| -> Vec<Vec<Vector2I>> {
        pts.windows(2)
            .map(|w| transform_oval_to_polygon(round(w[0]), round(w[1]), width, max_error, 0))
            .collect()
    };
    match shape.kind {
        ShapeKind::Segment => vec![transform_oval_to_polygon(
            shape.start,
            shape.end,
            width,
            max_error,
            0,
        )],
        ShapeKind::Arc => along(arc_points(
            f(shape.start),
            f(shape.arc_mid),
            f(shape.end),
            max_error,
        )),
        ShapeKind::Bezier => along(bezier_points(
            [shape.start, shape.bezier_c1, shape.bezier_c2, shape.end].map(f),
            max_error,
        )),
        ShapeKind::Circle => {
            let r = f64::from(shape.start.x - shape.end.x)
                .hypot(f64::from(shape.start.y - shape.end.y));
            vec![transform_circle_to_polygon(
                shape.start,
                ki_round(r).saturating_add(width / 2),
                max_error,
                0,
            )]
        }
        ShapeKind::Rectangle => {
            let (s, e) = (shape.start, shape.end);
            vec![vec![s, Vector2I::new(e.x, s.y), e, Vector2I::new(s.x, e.y)]]
        }
        ShapeKind::Poly => shape
            .poly
            .polys
            .iter()
            .filter_map(|p| p.first())
            .map(|c| chain_points(c, max_error).into_iter().map(round).collect())
            .collect(),
        ShapeKind::Ellipse => vec![
            ellipse_points(shape, false, max_error)
                .into_iter()
                .map(round)
                .collect(),
        ],
        ShapeKind::EllipseArc => along(ellipse_points(shape, true, max_error)),
    }
}

/// `FOOTPRINT::BuildCourtyardCaches` for one side: the courtyard shapes chained into closed
/// outlines, a closed outline inside another being its hole. A side whose shapes don't close
/// is empty.
fn courtyard(ctx: &Ctx, fp: &Footprint, layer: PcbLayerId) -> Vec<PolygonMm> {
    // `chainingEpsilon`: the most one end may be from the next start.
    const CHAINING_EPSILON: f64 = 0.02 * IU_PER_MM;
    let t = &fp.transform;
    let place = placer(Some(t));
    let mut closed: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut open: Vec<Vec<(f64, f64)>> = Vec::new();
    for id in &fp.drawings {
        let Some(BoardItem::Shape(shape)) = ctx.board.item(id) else {
            continue;
        };
        if shape.layer != layer {
            continue;
        }
        let (s, e) = (f(shape.start), f(shape.end));
        match shape.kind {
            ShapeKind::Segment => open.push(vec![s, e]),
            ShapeKind::Arc => open.push(arc_points(s, f(shape.arc_mid), e, ctx.max_error)),
            ShapeKind::Bezier => open.push(bezier_points(
                [s, f(shape.bezier_c1), f(shape.bezier_c2), e],
                ctx.max_error,
            )),
            ShapeKind::EllipseArc => open.push(ellipse_points(shape, true, ctx.max_error)),
            ShapeKind::Rectangle => closed.push(vec![s, (e.0, s.1), e, (s.0, e.1)]),
            ShapeKind::Circle => {
                let r = (e.0 - s.0).hypot(e.1 - s.1);
                let far = (s.0 - r, s.1);
                let mut pts = arc_points((s.0 + r, s.1), (s.0, s.1 + r), far, ctx.max_error);
                let mut back = arc_points(far, (s.0, s.1 - r), (s.0 + r, s.1), ctx.max_error);
                pts.pop();
                back.pop();
                pts.extend(back);
                closed.push(pts);
            }
            ShapeKind::Ellipse => closed.push(ellipse_points(shape, false, ctx.max_error)),
            ShapeKind::Poly => {
                for poly in &shape.poly.polys {
                    for chain in poly {
                        closed.push(chain_points(chain, ctx.max_error));
                    }
                }
            }
        }
    }
    // Chain the open pieces end to end.
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) <= CHAINING_EPSILON;
    while let Some(mut run) = open.pop() {
        loop {
            let (first, last) = (run[0], run[run.len() - 1]);
            if run.len() > 2 && near(first, last) {
                run.pop();
                closed.push(std::mem::take(&mut run));
                break;
            }
            let next = open
                .iter()
                .position(|p| near(p[0], last) || near(p[p.len() - 1], last));
            let Some(k) = next else {
                return Vec::new();
            };
            let mut piece = open.swap_remove(k);
            if !near(piece[0], last) {
                piece.reverse();
            }
            run.extend_from_slice(&piece[1..]);
        }
    }
    let rings: Vec<Vec<(f64, f64)>> = closed
        .into_iter()
        .filter(|r| r.len() >= 3)
        .map(|r| r.into_iter().map(&place).collect())
        .collect();
    // An outline inside an odd number of others is a hole of the smallest that holds it.
    let inside_count = |i: usize| {
        (0..rings.len())
            .filter(|&j| j != i && contains(&rings[j], rings[i][0]))
            .count()
    };
    let mut polygons: Vec<(usize, PolygonMm)> = Vec::new();
    let depth: Vec<usize> = (0..rings.len()).map(inside_count).collect();
    for (i, ring) in rings.iter().enumerate() {
        if depth[i].is_multiple_of(2) {
            polygons.push((
                i,
                PolygonMm {
                    outline: ctx.ring(ring),
                    holes: Vec::new(),
                },
            ));
        }
    }
    for (i, ring) in rings.iter().enumerate() {
        if !depth[i].is_multiple_of(2)
            && let Some((_, poly)) = polygons
                .iter_mut()
                .filter(|(j, _)| depth[*j] + 1 == depth[i] && contains(&rings[*j], ring[0]))
                .min_by(|a, b| area(&rings[a.0]).total_cmp(&area(&rings[b.0])))
        {
            poly.holes.push(ctx.ring(ring));
        }
    }
    polygons.into_iter().map(|(_, p)| p).collect()
}

/// Whether a point is inside a ring (even-odd).
fn contains(ring: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut inside = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn area(ring: &[(f64, f64)]) -> f64 {
    let mut sum = 0.0;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        sum += (ring[j].0 + ring[i].0) * (ring[j].1 - ring[i].1);
        j = i;
    }
    (sum / 2.0).abs()
}

/// `PCB_TEXT::GetTextSize`: the library size scaled by the footprint's scale.
fn scaled_size(lib: Vector2I, t: Option<&TransformTrs>) -> Vector2I {
    match t {
        Some(t) => Vector2I::new(
            ki_round(f64::from(lib.x) * t.scale_x.abs()),
            ki_round(f64::from(lib.y) * t.scale_y.abs()),
        ),
        None => lib,
    }
}

/// `PCB_TEXT::GetTextThickness`.
fn scaled_thickness(lib: i32, t: Option<&TransformTrs>) -> i32 {
    match t {
        Some(t) => ki_round(f64::from(lib) * (t.scale_x.abs() + t.scale_y.abs()) * 0.5),
        None => lib,
    }
}

/// A text or field: its draw position and rotation, and its box (`GetTextBox`) turned about
/// the position as `TextHitTest` reads it.
fn text_geometry(ctx: &Ctx, text: &Text, fp: Option<&Footprint>) -> Geometry {
    let t = fp.map(|f| &f.transform);
    let pos = t.map_or(text.text.pos, |t| text.fp_text_pos(t));
    let angle = match t {
        Some(t) => text.fp_draw_rotation(t),
        None => text.draw_rotation(false),
    };
    let shown = shown(ctx.board, &text.text.text, text.layer, fp);
    let size = scaled_size(text.text.attributes.size, t);
    let thickness = scaled_thickness(text.text.attributes.stroke_width, t);
    let corners = text_corners(&text.text, &shown, pos, angle, size, thickness);
    Geometry::Text {
        anchor: ctx.pt(pos),
        angle_deg: ctx.frame.angle_to_frame(angle),
        polygon: ctx.ring(&corners),
    }
}

/// The four corners of a text's box on the board. An outline-font text whose cached glyphs
/// match what it shows is measured from them; otherwise the stroke font measures it.
fn text_corners(
    text: &EdaText,
    shown: &str,
    pos: Vector2I,
    angle: EdaAngle,
    size: Vector2I,
    thickness: i32,
) -> [(f64, f64); 4] {
    let p = f(pos);
    let turn = |q: (f64, f64)| {
        let (x, y) = rotate_point_f64(q.0 - p.0, q.1 - p.1, angle);
        (x + p.0, y + p.1)
    };
    let unturn = |q: (f64, f64)| {
        let (x, y) = rotate_point_f64(q.0 - p.0, q.1 - p.1, EdaAngle(-angle.0));
        (x + p.0, y + p.1)
    };
    let cache = text
        .render_cache
        .as_ref()
        .filter(|c| !is_stroke_font_name(&text.attributes.font_name) && c.text == shown);
    let (x0, y0, x1, y1) = match cache {
        Some(cache) => {
            let mut b: Option<(f64, f64, f64, f64)> = None;
            for glyph in &cache.glyphs {
                for poly in &glyph.polys {
                    for chain in poly {
                        for q in &chain.points {
                            let (x, y) = unturn(f(*q));
                            b = Some(match b {
                                None => (x, y, x, y),
                                Some(b) => (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y)),
                            });
                        }
                    }
                }
            }
            b.unwrap_or((p.0, p.1, p.0, p.1))
        }
        None => {
            let pen = text.effective_pen_width(size, thickness);
            let b = text.text_box(shown, pos, size, pen, true);
            (
                f64::from(b.origin.x),
                f64::from(b.origin.y),
                f64::from(b.origin.x) + f64::from(b.size.x),
                f64::from(b.origin.y) + f64::from(b.size.y),
            )
        }
    };
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(turn)
}

/// `PCB_TEXTBOX::GetEffectiveShape`: its box or polygon, with its border's width when it has
/// a border.
fn text_box_geometry(ctx: &Ctx, tb: &TextBox, t: Option<&TransformTrs>) -> Geometry {
    let mut shape = tb.shape.clone();
    if !tb.border {
        shape.stroke.width = 0;
    }
    shape_geometry(ctx, &shape, t)
}

/// `PCB_TABLE::GetEffectiveShape`: the box around its cells.
fn table_geometry(ctx: &Ctx, table: &Table, t: Option<&TransformTrs>) -> Geometry {
    let mut b: Option<(i32, i32, i32, i32)> = None;
    for cell in &table.cells {
        for p in [cell.text_box.shape.start, cell.text_box.shape.end] {
            b = Some(match b {
                None => (p.x, p.y, p.x, p.y),
                Some(b) => (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y)),
            });
        }
    }
    let Some((x0, y0, x1, y1)) = b else {
        return Geometry::None;
    };
    let place = placer(t);
    let corners =
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| place((f64::from(x), f64::from(y))));
    Geometry::Polygon {
        polygons: vec![PolygonMm {
            outline: ctx.ring(&corners),
            holes: Vec::new(),
        }],
        width_mm: 0.0,
        filled: false,
    }
}

/// A dimension's measured value in the units it shows.
fn dimension_geometry(dim: &Dimension) -> Geometry {
    let iu = f64::from(dim.measured_value);
    let (value, units) = match dim.units {
        DimUnits::Mm => (iu / IU_PER_MM, "mm"),
        DimUnits::Mils => (iu / (IU_PER_MM * 0.0254), "mils"),
        DimUnits::Inch => (iu / (IU_PER_MM * 25.4), "in"),
    };
    Geometry::Dimension {
        value,
        units: units.to_string(),
        shapes: Vec::new(),
    }
}

/// A rectangle of `size` centred on `c`, turned by `angle` about its centre.
fn turned_rect(c: Vector2I, size: (f64, f64), angle: EdaAngle) -> [(f64, f64); 4] {
    let (hx, hy) = (size.0 / 2.0, size.1 / 2.0);
    let c = f(c);
    [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)].map(|(x, y)| {
        let (x, y) = rotate_point_f64(x, y, angle);
        (x + c.0, y + c.1)
    })
}

/// `AssembleBarcode`'s placement: the symbol's width and height centred on the position and
/// turned by its angle.
fn barcode_corners(ctx: &Ctx, barcode: &Barcode, t: Option<&TransformTrs>) -> Vec<PointMm> {
    let corners = turned_rect(
        barcode.position(t),
        (f64::from(barcode.width), f64::from(barcode.height)),
        barcode.angle(t),
    );
    ctx.ring(&corners)
}

/// `REFERENCE_IMAGE`'s size: the pixels at the image's resolution (300 PPI when it doesn't
/// say), scaled, centred on its position and turned by its orientation.
fn image_corners(ctx: &Ctx, image: &ReferenceImage) -> Vec<PointMm> {
    let (w, h) = match image_header(&image.data) {
        Some(header) => {
            // `updatePixelSizeInIU`: `MilsToIU( 1000 ) / ppi`.
            let pixel = 25.4 * IU_PER_MM / f64::from(header.ppi);
            (
                f64::from(ki_round(f64::from(header.width) * pixel * image.scale)),
                f64::from(ki_round(f64::from(header.height) * pixel * image.scale)),
            )
        }
        None => (0.0, 0.0),
    };
    ctx.ring(&turned_rect(image.pos, (w, h), image.orientation))
}

/// What an image file says about its size and resolution.
struct ImageHeader {
    width: u32,
    height: u32,
    ppi: i32,
}

/// `BITMAP_BASE::m_ppi`'s default.
const DEFAULT_PPI: i32 = 300;

/// Reads a PNG's or JPEG's size and resolution from its header, as `updatePPI` takes the
/// resolution: pixels per centimetre times 2.54, or dots per inch.
fn image_header(data: &[u8]) -> Option<ImageHeader> {
    let be16 = |b: &[u8], i: usize| -> Option<u32> {
        Some(u32::from(u16::from_be_bytes(
            b.get(i..i + 2)?.try_into().ok()?,
        )))
    };
    let be32 = |b: &[u8], i: usize| -> Option<u32> {
        Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
    };
    let from_res = |res: f64, per_cm: bool| -> Option<i32> {
        (res > 1.0).then(|| ki_round(if per_cm { res * 2.54 } else { res }))
    };
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (mut width, mut height, mut ppi) = (None, None, DEFAULT_PPI);
        let mut i = 8;
        while i + 8 <= data.len() {
            let len = be32(data, i)? as usize;
            let kind = data.get(i + 4..i + 8)?;
            let body = i + 8;
            match kind {
                b"IHDR" => {
                    width = be32(data, body);
                    height = be32(data, body + 4);
                }
                // Pixels per metre, which wxWidgets reads as pixels per centimetre.
                b"pHYs" if data.get(body + 8) == Some(&1) => {
                    if let Some(p) = from_res(f64::from(be32(data, body)?) / 100.0, true) {
                        ppi = p;
                    }
                }
                b"IDAT" | b"IEND" => break,
                _ => {}
            }
            i = body.checked_add(len)?.checked_add(4)?;
        }
        return Some(ImageHeader {
            width: width?,
            height: height?,
            ppi,
        });
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        let mut ppi = DEFAULT_PPI;
        let mut i = 2;
        while i + 4 <= data.len() {
            if data[i] != 0xFF {
                return None;
            }
            let marker = data[i + 1];
            let len = be16(data, i + 2)? as usize;
            let body = i + 4;
            match marker {
                0xE0 if data.get(body..body + 5) == Some(b"JFIF\0") => {
                    let units = *data.get(body + 7)?;
                    let density = f64::from(be16(data, body + 8)?);
                    if (units == 1 || units == 2)
                        && let Some(p) = from_res(density, units == 2)
                    {
                        ppi = p;
                    }
                }
                0xC0..=0xCF if marker != 0xC4 && marker != 0xC8 && marker != 0xCC => {
                    return Some(ImageHeader {
                        height: be16(data, body + 1)?,
                        width: be16(data, body + 3)?,
                        ppi,
                    });
                }
                _ => {}
            }
            i = i + 2 + len;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_header_gives_size_and_resolution() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(13u32.to_be_bytes());
        png.extend(b"IHDR");
        png.extend(640u32.to_be_bytes());
        png.extend(480u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0]);
        png.extend([0; 4]);
        png.extend(9u32.to_be_bytes());
        png.extend(b"pHYs");
        // 5906 pixels per metre is 150 PPI.
        png.extend(5906u32.to_be_bytes());
        png.extend(5906u32.to_be_bytes());
        png.push(1);
        png.extend([0; 4]);
        let h = image_header(&png).unwrap();
        assert_eq!((h.width, h.height, h.ppi), (640, 480, 150));
    }

    #[test]
    fn arc_points_follow_the_middle() {
        // A half circle through the top (Y down): from (1, 0) through (0, -1) to (-1, 0).
        let pts = arc_points((1e6, 0.0), (0.0, -1e6), (-1e6, 0.0), 1000);
        assert!(pts.len() > 3);
        assert!(pts.iter().all(|p| p.1 <= 1e-6));
        assert_eq!(pts[0], (1e6, 0.0));
        assert_eq!(*pts.last().unwrap(), (-1e6, 0.0));
    }
}
