// Ported from KiCad: pcbnew/pcb_track.cpp (PCB_TRACK::GetEffectiveShape, PCB_ARC::GetEffectiveShape, PCB_VIA::GetEffectiveShape), pcbnew/pad.cpp (PAD::GetEffectiveShape, GetEffectiveHoleShape, through lf_board::pad_shape), pcbnew/pcb_shape.cpp and common/eda_shape.cpp (PCB_SHAPE::GetEffectiveShape, EDA_SHAPE::MakeEffectiveShapes), pcbnew/zone.cpp (ZONE::GetEffectiveShape), pcbnew/footprint.cpp (FOOTPRINT::BuildCourtyardCaches), pcbnew/pcb_text.cpp and common/eda_text.cpp (EDA_TEXT::TextHitTest's box, GetTextBox, GetDrawRotation), pcbnew/pcb_textbox.cpp (PCB_TEXTBOX::GetEffectiveShape), pcbnew/pcb_table.cpp (PCB_TABLE::GetEffectiveShape), pcbnew/pcb_drill_map.cpp (GetBoardOutlines, as PCB_PAINTER draws a map), pcbnew/pcb_point.cpp (PCB_POINT::GetEffectiveShape), pcbnew/pcb_target.cpp (PCB_TARGET::GetEffectiveShape), pcbnew/pcb_reference_image.cpp and common/reference_image.cpp and common/bitmap_base.cpp (GetSize, updatePixelSizeInIU), pcbnew/pcb_barcode.cpp (AssembleBarcode's placement), pcbnew/pcb_dimension.cpp (PCB_DIMENSION_BASE::GetEffectiveShape's shapes) @ 97647cd
// Deliberate differences: geometry comes back as plain shapes in millimetres in the caller's frame, not as SHAPE objects. Arcs, circles in outlines, beziers and ellipses are flattened at the board's maximum error through `lf_geom::flatten`, the renderer's own cutting, beziers and ellipses in even steps. A custom pad isn't merged into one polygon: its anchor and each primitive come back as separate polygons (a segment, arc or bezier primitive as ovals along it, a circle as its outer edge, a rectangle or polygon as its outline without its stroke). A footprint's courtyard chains its shapes with KiCad's 0.02 mm epsilon, but a side whose shapes don't close comes back empty; the chaining and the holes are `crate::chain`'s. Its shapes are flattened on the board as the board outline's are (`crate::outline::flatten_shape`, each chord within the board's maximum error), so the two agree on the same curve, and a polygon shape gives its outlines without their holes. A text's box is measured with the stroke font, or from its cached outline glyphs when the cache matches the text shown. A text box is its drawn corners (`GetCorners`, turned by its text angle) at its border's width, where KiCad's effective shape is its unturned box and its text. A table is the box around all its cells' corners at its outside border's width, without its inner separators. A reference image is its turned quad rather than the axis-aligned box around it, and its size and resolution come from `crate::image_header`; one whose header can't be read (a format other than PNG or JPEG, or a broken file, which KiCad refuses to load) is a 10 mm square times its scale, the labelled outline the renderer draws for it. An image is approximate when `crate::image_decode` can't decode it within its limits, the check the renderer draws by. A barcode is its width-by-height quad, a stand-in (see `is_approximate`). Groups, generators and constraints have no geometry of their own (`none`). A drill map is the board outline it draws, moved by its offset, at the drill symbol width, as polygons without holes (an outline and its cutouts each a polygon); its marks on the holes aren't part of it. A dimension carries its value and units, and the shapes `lf_board::pcb_dimension_update` works out from it (its text is a separate item in KiCad's effective shape and isn't repeated here). A plated pad's shapes are on the copper layers it has copper on (`FlashLayer`), from the connectivity engine's answer an `Inspector` holds; without one (`item_geometry`), on every layer it may have copper on.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item geometry: each item's exact shape, in millimetres in a coordinate frame.

use std::collections::{BTreeMap, HashMap};

use lf_board::eda_text::is_stroke_font_name;
use lf_board::pad_shape::{
    PadPolygon, rebake_primitive, round_rect_radius, transform_shape_to_polygon,
};
use lf_board::padstack::DrillShape;
use lf_board::pcb_dimension_update::{DimShape, dimension_drawing};
use lf_board::pcb_text::{scaled_size, scaled_thickness};
use lf_board::text_vars::{TextEnv, shown_text};
use lf_board::{
    Barcode, Board, BoardChild, BoardItem, DimUnits, Dimension, DrillMap, EdaText, Flashing,
    Footprint, ItemId, LayerSet, Pad, PadAttrib, PcbLayerId, ReferenceImage, Shape, ShapeKind,
    Table, Text, TextBox, Zone,
};
use lf_geom::arc::calc_arc_center;
use lf_geom::flatten::{arc_points, bezier_points, chain_points};
use lf_geom::shape_polygon::{transform_circle_to_polygon, transform_oval_to_polygon};
use lf_geom::{
    EdaAngle, IU_PER_MM, ShapeLineChain, ShapePolySet, TransformTrs, Vector2I, ki_round,
    rotate_point_f64,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::chain;
use crate::frame::{PointMm, ResolvedFrame};
use crate::image_decode::image_decodes;
use crate::image_header::image_header;
use crate::outline::board_polygon_rings;
use crate::outline::flatten_shape;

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
    /// How far the pad's shape sits from its hole, in the pad's own axes before it turns,
    /// with Y down whatever the frame.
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
        /// A track's length, KiCad's Segment Length (`PCB_TRACK::GetLength`); absent for a
        /// drawn line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length_mm: Option<f64>,
    },
    /// An arc through `start`, `mid` and `end`.
    Arc {
        start: PointMm,
        mid: PointMm,
        end: PointMm,
        center: PointMm,
        radius_mm: f64,
        width_mm: f64,
        /// An arc track's length along its centre line, KiCad's Segment Length
        /// (`PCB_ARC::GetLength`: the radius times the angle); absent for a drawn arc.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length_mm: Option<f64>,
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

/// What every shape needs: the board, the frame, how finely curves are cut, and the project's
/// text variables.
struct Ctx<'a> {
    board: &'a Board,
    frame: &'a ResolvedFrame,
    max_error: i32,
    variables: &'a BTreeMap<String, String>,
    /// Whether a pad's shapes name their layers. Hit testing reads only the shapes.
    names: bool,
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
    geometry_of(
        board,
        id,
        fp,
        frame,
        opts,
        &BTreeMap::new(),
        &Flashing::default(),
        true,
    )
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
    item_geometry_with_variables(board, id, owner, frame, opts, &BTreeMap::new())
}

/// [`item_geometry_with_owner`] with the project's text variables, which text resolves
/// `${NAME}` against before it is measured.
pub fn item_geometry_with_variables(
    board: &Board,
    id: &ItemId,
    owner: Option<&ItemId>,
    frame: &ResolvedFrame,
    opts: &GeometryOptions,
    variables: &BTreeMap<String, String>,
) -> Option<Geometry> {
    geometry_with_flashing(
        board,
        id,
        owner,
        frame,
        opts,
        variables,
        &Flashing::default(),
    )
}

/// [`item_geometry_with_variables`] with the connectivity engine's copper layers of the pads
/// and vias: a pad's shapes are on the copper layers it has copper on.
pub(crate) fn geometry_with_flashing(
    board: &Board,
    id: &ItemId,
    owner: Option<&ItemId>,
    frame: &ResolvedFrame,
    opts: &GeometryOptions,
    variables: &BTreeMap<String, String>,
    flashing: &Flashing,
) -> Option<Geometry> {
    geometry_of(
        board,
        id,
        footprint(board, owner),
        frame,
        opts,
        variables,
        flashing,
        true,
    )
}

/// [`item_geometry_with_variables`] for hit testing: a pad's shapes don't name their layers,
/// which hit testing doesn't read; all else is the same.
pub(crate) fn geometry_for_prims(
    board: &Board,
    id: &ItemId,
    owner: Option<&ItemId>,
    frame: &ResolvedFrame,
    variables: &BTreeMap<String, String>,
) -> Option<Geometry> {
    geometry_of(
        board,
        id,
        footprint(board, owner),
        frame,
        &GeometryOptions::default(),
        variables,
        &Flashing::default(),
        false,
    )
}

/// The footprint under `owner`, if it is one.
fn footprint<'a>(board: &'a Board, owner: Option<&ItemId>) -> Option<&'a Footprint> {
    owner.and_then(|o| match board.item(o) {
        Some(BoardItem::Footprint(fp)) => Some(&**fp),
        _ => None,
    })
}

#[allow(clippy::too_many_arguments)]
fn geometry_of(
    board: &Board,
    id: &ItemId,
    fp: Option<&Footprint>,
    frame: &ResolvedFrame,
    opts: &GeometryOptions,
    variables: &BTreeMap<String, String>,
    flashing: &Flashing,
    names: bool,
) -> Option<Geometry> {
    let item = board.item(id)?;
    let ctx = Ctx {
        board,
        frame,
        max_error: board.design_settings.legacy.max_error.max(1),
        variables,
        names,
    };
    let t = fp.map(|f| &f.transform);
    Some(match item {
        BoardItem::Track(track) => Geometry::Segment {
            start: ctx.pt(track.start),
            end: ctx.pt(track.end),
            width_mm: ctx.mm(f64::from(track.width)),
            // `m_Start.Distance( m_End )`.
            length_mm: Some(
                ctx.mm((f64::from(track.end.x) - f64::from(track.start.x))
                    .hypot(f64::from(track.end.y) - f64::from(track.start.y))),
            ),
        },
        BoardItem::Arc(arc) => {
            let mut g = arc_geometry(
                &ctx,
                arc.track.start,
                arc.mid,
                arc.track.end,
                arc.track.width,
            );
            if let Geometry::Arc {
                radius_mm,
                length_mm,
                ..
            } = &mut g
            {
                // `GetRadius() * std::abs( GetAngle().AsRadians() )`.
                *length_mm =
                    Some(*radius_mm * arc_sweep(arc.track.start, arc.mid, arc.track.end).abs());
            }
            g
        }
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
        BoardItem::Pad(pad) => pad_geometry(&ctx, pad, t, flashing.pad_copper(id, pad, t)),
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
        BoardItem::Dimension(dim) => dimension_geometry(&ctx, dim, t),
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
        // `PCB_TARGET::GetEffectiveShape`: a solid circle of half its size; the plus or X
        // and the ring drawn inside it aren't the shape.
        BoardItem::Target(target) => Geometry::Circle {
            center: ctx.pt(target.pos),
            radius_mm: ctx.mm(f64::from(target.size / 2)),
            width_mm: 0.0,
            filled: true,
        },
        BoardItem::Barcode(barcode) => Geometry::Barcode {
            corners: barcode_corners(&ctx, barcode, t),
        },
        BoardItem::ReferenceImage(image) => Geometry::Image {
            corners: image_corners(&ctx, image),
        },
        BoardItem::DrillMap(map) => drill_map_geometry(&ctx, map),
        BoardItem::Group(_) | BoardItem::Generator(_) | BoardItem::Constraint(_) => Geometry::None,
    })
}

/// `PCB_BARCODE`'s stand-in, a reference image that won't decode (`image_decode`), and outline-font
/// text without a cache matching what it shows: the item is drawn and measured as a labelled
/// approximation. The server lays outline-font text out as it reads a board and as edits
/// change it, so such text is approximate only where it had no font: in the browser on its
/// own, or in a face no font was found for. Text is read with the board's
/// own variables; [`is_approximate_with_variables`] adds the project's.
pub fn is_approximate(board: &Board, id: &ItemId) -> bool {
    let owner = match board.item(id) {
        Some(BoardItem::Footprint(_)) | None => None,
        Some(_) => owner_footprint(board, id),
    };
    approximate(board, id, owner, &BTreeMap::new())
}

/// [`is_approximate`] for an item whose owning footprint, if any, is already known, with the
/// project's text variables.
pub fn is_approximate_with_variables(
    board: &Board,
    id: &ItemId,
    owner: Option<&ItemId>,
    variables: &BTreeMap<String, String>,
) -> bool {
    approximate(board, id, footprint(board, owner), variables)
}

fn approximate(
    board: &Board,
    id: &ItemId,
    fp: Option<&Footprint>,
    variables: &BTreeMap<String, String>,
) -> bool {
    let Some(item) = board.item(id) else {
        return false;
    };
    let uncached = |text: &EdaText, layer: PcbLayerId| {
        if is_stroke_font_name(&text.attributes.font_name) {
            return false;
        }
        let shown = shown(board, variables, &text.text, layer, fp);
        !text.render_cache.as_ref().is_some_and(|c| c.text == shown)
    };
    match item {
        BoardItem::Barcode(_) => true,
        // Only PNG and JPEG images within the decoder's limits are drawn; anything else draws
        // as a labelled outline.
        BoardItem::ReferenceImage(image) => !image_decodes(&image.data),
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

/// The text as shown, with the board's own variables and the project's `variables` resolved.
fn shown(
    board: &Board,
    variables: &BTreeMap<String, String>,
    source: &str,
    layer: PcbLayerId,
    fp: Option<&Footprint>,
) -> String {
    let env = TextEnv { board, variables };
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
        length_mm: None,
    }
}

/// The angle in radians an arc sweeps from `start` through `mid` to `end`: a whole turn when
/// its ends meet, nothing when its points are in a line.
fn arc_sweep(start: Vector2I, mid: Vector2I, end: Vector2I) -> f64 {
    use std::f64::consts::TAU;
    let c = calc_arc_center(start, mid, end);
    let angle =
        |p: Vector2I| (f64::from(p.y) - f64::from(c.y)).atan2(f64::from(p.x) - f64::from(c.x));
    let turn = |a: f64| a.rem_euclid(TAU);
    let a0 = angle(start);
    let to_mid = turn(angle(mid) - a0);
    let to_end = turn(angle(end) - a0);
    if start == end {
        return TAU;
    }
    if to_mid <= to_end {
        to_end
    } else {
        TAU - to_end
    }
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
            length_mm: None,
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
            let pts: Vec<(f64, f64)> = shape
                .ellipse
                .points(false, ctx.max_error)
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
            let pts: Vec<(f64, f64)> = shape
                .ellipse
                .points(true, ctx.max_error)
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
/// the hole. A plated pad's are only on the layers it has copper on (`has_copper`, which
/// `PAD::FlashLayer` answers); `GetEffectiveShape` asks it of no other pad.
fn pad_geometry(
    ctx: &Ctx,
    pad: &Pad,
    t: Option<&TransformTrs>,
    has_copper: impl Fn(PcbLayerId) -> bool,
) -> Geometry {
    let set = pad.layer_set();
    let copper = LayerSet(set.0 & LayerSet::all_cu_mask().0).seq();
    // A pad with no copper (an aperture pad) has its front copper shape on its own layers.
    let layers: Vec<(PcbLayerId, Option<PcbLayerId>)> = if copper.is_empty() {
        vec![(PcbLayerId::F_CU, None)]
    } else {
        copper
            .iter()
            .filter(|l| pad.attribute() != PadAttrib::Pth || has_copper(**l))
            .map(|l| (*l, Some(*l)))
            .collect()
    };
    let add_names = |to: &mut Vec<String>, named: Option<PcbLayerId>| match named {
        _ if !ctx.names => {}
        Some(layer) => to.push(layer.name()),
        None => to.extend(set.seq().iter().map(|l| l.name())),
    };
    let mut shapes: Vec<PadLayerShape> = Vec::new();
    // `PAD::GetEffectivePolygon` keeps one shape per `EffectiveLayerFor`, so layers that read
    // the same padstack entry share one: a normal padstack has a single shape for every layer.
    let mut by_entry: Vec<(PcbLayerId, Vec<Vec<PointMm>>)> = Vec::new();
    let mut last_entry = None;
    for (layer, named) in layers {
        let entry = pad.padstack.effective_layer_for(layer);
        // The layer before read the same entry, so its shape, the last, is this one's.
        if last_entry == Some(entry)
            && let Some(last) = shapes.last_mut()
        {
            add_names(&mut last.layers, named);
            continue;
        }
        last_entry = Some(entry);
        let polygons = match by_entry.iter().find(|(e, _)| *e == entry) {
            Some((_, polygons)) => polygons.clone(),
            None => {
                let polygons = pad_polygons(ctx, pad, layer, t);
                by_entry.push((entry, polygons.clone()));
                polygons
            }
        };
        match shapes.last_mut() {
            Some(last) if last.polygons == polygons => add_names(&mut last.layers, named),
            _ => {
                let mut layers = Vec::new();
                add_names(&mut layers, named);
                shapes.push(PadLayerShape { layers, polygons });
            }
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

/// The shape a pad has on one layer, as rings in the frame: for a pad that isn't on the
/// board, such as the one a dialog previews.
pub fn pad_outline(
    board: &Board,
    pad: &Pad,
    fp: Option<&TransformTrs>,
    layer: PcbLayerId,
    frame: &ResolvedFrame,
) -> Vec<Vec<PointMm>> {
    let ctx = Ctx {
        board,
        frame,
        max_error: board.design_settings.legacy.max_error.max(1),
        variables: &BTreeMap::new(),
        names: false,
    };
    pad_polygons(&ctx, pad, layer, fp)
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
            let scale = pad.primitive_lib_scale(t);
            for primitive in pad.padstack.primitives(layer) {
                if primitive.is_proxy_item {
                    continue;
                }
                let shape = rebake_primitive(&primitive.shape, scale, ctx.max_error);
                for poly in primitive_polygons(&shape, ctx.max_error) {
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
            shape
                .ellipse
                .points(false, max_error)
                .into_iter()
                .map(round)
                .collect(),
        ],
        ShapeKind::EllipseArc => along(shape.ellipse.points(true, max_error)),
    }
}

/// `FOOTPRINT::BuildCourtyardCaches` for one side: the courtyard shapes chained into closed
/// outlines, a closed outline inside another being its hole. A side whose shapes don't close
/// is empty.
fn courtyard(ctx: &Ctx, fp: &Footprint, layer: PcbLayerId) -> Vec<PolygonMm> {
    // `chainingEpsilon`: the most one end may be from the next start.
    const CHAINING_EPSILON: f64 = 0.02 * IU_PER_MM;
    let mut closed: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut open: Vec<Vec<(f64, f64)>> = Vec::new();
    for id in &fp.drawings {
        let Some(BoardItem::Shape(shape)) = ctx.board.item(id) else {
            continue;
        };
        if shape.layer != layer {
            continue;
        }
        // The board outline's flattening, so a courtyard and the outline agree on a curve.
        for flat in flatten_shape(shape, Some(&fp.transform), ctx.max_error) {
            if flat.closed {
                closed.push(flat.points);
            } else {
                open.push(flat.points);
            }
        }
    }
    let chained = chain::chain_runs(open, CHAINING_EPSILON);
    if !chained.open.is_empty() {
        return Vec::new();
    }
    closed.extend(chained.closed);
    let rings: Vec<Vec<(f64, f64)>> = closed.into_iter().filter(|r| r.len() >= 3).collect();
    chain::nest(&rings)
        .into_iter()
        .map(|(outline, holes)| PolygonMm {
            outline: ctx.ring(&rings[outline]),
            holes: holes.into_iter().map(|h| ctx.ring(&rings[h])).collect(),
        })
        .collect()
}

/// A text or field: its draw position and rotation, and its box (`GetTextBox`) turned about
/// the position as `TextHitTest` reads it.
fn text_geometry(ctx: &Ctx, text: &Text, fp: Option<&Footprint>) -> Geometry {
    let (pos, angle, corners) = text_box(ctx.board, ctx.variables, text, fp);
    Geometry::Text {
        anchor: ctx.pt(pos),
        angle_deg: ctx.frame.angle_to_frame(angle),
        polygon: ctx.ring(&corners),
    }
}

/// A text's draw position, its draw rotation, and the four corners of its box on the board.
pub(crate) fn text_box(
    board: &Board,
    variables: &BTreeMap<String, String>,
    text: &Text,
    fp: Option<&Footprint>,
) -> (Vector2I, EdaAngle, [(f64, f64); 4]) {
    let t = fp.map(|f| &f.transform);
    let pos = t.map_or(text.text.pos, |t| text.fp_text_pos(t));
    let angle = match t {
        Some(t) => text.fp_draw_rotation(t),
        None => text.draw_rotation(false),
    };
    let shown = shown(board, variables, &text.text.text, text.layer, fp);
    let size = scaled_size(text.text.attributes.size, t);
    let thickness = scaled_thickness(text.text.attributes.stroke_width, t);
    let corners = text_corners(&text.text, &shown, pos, angle, size, thickness);
    (pos, angle, corners)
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
/// A text box as it is drawn: its corners (`GetCorners`, turned by the text angle), with its
/// border's width when it has a border.
fn text_box_geometry(ctx: &Ctx, tb: &TextBox, t: Option<&TransformTrs>) -> Geometry {
    let corners: Vec<(f64, f64)> = tb.corners(t).into_iter().map(f).collect();
    let width = if tb.border {
        tb.shape.stroke.width.max(0)
    } else {
        0
    };
    Geometry::Rect {
        corners: ctx.ring(&corners),
        corner_radius_mm: 0.0,
        width_mm: ctx.mm(f64::from(width)),
        filled: false,
    }
}

/// `PCB_TABLE::GetEffectiveShape`: the box around its cells' corners, with the outside
/// border's width when it has one.
fn table_geometry(ctx: &Ctx, table: &Table, t: Option<&TransformTrs>) -> Geometry {
    let Some(first) = table.cells.first() else {
        return Geometry::None;
    };
    let angle = first.text_box.text_angle(t);
    let mut b: Option<(i32, i32, i32, i32)> = None;
    for cell in &table.cells {
        for p in cell.text_box.corners_in_sequence(t, angle) {
            b = Some(match b {
                None => (p.x, p.y, p.x, p.y),
                Some(b) => (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y)),
            });
        }
    }
    let Some((x0, y0, x1, y1)) = b else {
        return Geometry::None;
    };
    let corners =
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| (f64::from(x), f64::from(y)));
    let width = if table.stroke_external {
        table.border_stroke.width.max(0)
    } else {
        0
    };
    Geometry::Polygon {
        polygons: vec![PolygonMm {
            outline: ctx.ring(&corners),
            holes: Vec::new(),
        }],
        width_mm: ctx.mm(f64::from(width)),
        filled: false,
    }
}

/// A drill map as it is drawn: the board outline (`GetBoardOutlines`) moved by its offset, at
/// the drill symbol profile's width. With no closed outline it has no shape.
fn drill_map_geometry(ctx: &Ctx, map: &DrillMap) -> Geometry {
    let (dx, dy) = (f64::from(map.offset.x), f64::from(map.offset.y));
    let rings = board_polygon_rings(ctx.board, ctx.max_error);
    if rings.is_empty() {
        return Geometry::None;
    }
    let width = ctx
        .board
        .design_settings
        .drill_symbol_profile
        .symbol_width
        .max(1);
    Geometry::Polygon {
        polygons: rings
            .iter()
            .map(|ring| {
                let moved: Vec<(f64, f64)> = ring.iter().map(|p| (p.0 + dx, p.1 + dy)).collect();
                PolygonMm {
                    outline: ctx.ring(&moved),
                    holes: Vec::new(),
                }
            })
            .collect(),
        width_mm: ctx.mm(f64::from(width)),
        filled: false,
    }
}

/// A dimension's measured value in the units it shows, and the shapes `Update` draws for it
/// (`GetShapes`, the part of `GetEffectiveShape` besides the text) at its line thickness.
fn dimension_geometry(ctx: &Ctx, dim: &Dimension, t: Option<&TransformTrs>) -> Geometry {
    let iu = f64::from(dim.measured_value);
    let (value, units) = match dim.units {
        DimUnits::Mm => (iu / IU_PER_MM, "mm"),
        DimUnits::Mils => (iu / (IU_PER_MM * 0.0254), "mils"),
        DimUnits::Inch => (iu / (IU_PER_MM * 25.4), "in"),
    };
    let width_mm = ctx.mm(f64::from(dim.line_thickness));
    let shapes = dimension_drawing(dim, t)
        .shapes
        .into_iter()
        .map(|shape| match shape {
            DimShape::Segment { start, end } => Geometry::Segment {
                start: ctx.pt(start),
                end: ctx.pt(end),
                width_mm,
                length_mm: None,
            },
            DimShape::Circle { center, radius } => Geometry::Circle {
                center: ctx.pt(center),
                radius_mm: ctx.mm(f64::from(radius)),
                width_mm,
                filled: false,
            },
        })
        .collect();
    Geometry::Dimension {
        value,
        units: units.to_string(),
        shapes,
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
    ctx.ring(&barcode_quad(barcode, t))
}

/// A barcode's box in board units, as [`item_geometry`] gives it and the renderer outlines
/// it: top left, top right, bottom right, bottom left before the turn. `t` places a barcode
/// in a footprint.
pub fn barcode_quad(barcode: &Barcode, t: Option<&TransformTrs>) -> [(f64, f64); 4] {
    turned_rect(
        barcode.position(t),
        (f64::from(barcode.width), f64::from(barcode.height)),
        barcode.angle(t),
    )
}

fn image_corners(ctx: &Ctx, image: &ReferenceImage) -> Vec<PointMm> {
    ctx.ring(&reference_image_quad(image))
}

/// The side of the square a reference image is outlined as when its file header can't be
/// read, before its scale: 10 mm.
pub const UNREADABLE_IMAGE_SIZE: f64 = 10.0 * IU_PER_MM;

/// `REFERENCE_IMAGE`'s size: the pixels at the image's resolution (300 PPI when it doesn't
/// say), scaled, centred on its position and turned by its orientation, in board units. The
/// corners are the image's top left, top right, bottom right and bottom left pixels' outer
/// corners. An image whose header can't be read is a square of [`UNREADABLE_IMAGE_SIZE`]
/// times its scale, the outline the renderer draws for it.
pub fn reference_image_quad(image: &ReferenceImage) -> [(f64, f64); 4] {
    let (w, h) = match image_header(&image.data) {
        Some(header) => {
            // `updatePixelSizeInIU`: `MilsToIU( 1000 ) / ppi`.
            let pixel = 25.4 * IU_PER_MM / f64::from(header.ppi);
            (
                f64::from(ki_round(f64::from(header.width) * pixel * image.scale)),
                f64::from(ki_round(f64::from(header.height) * pixel * image.scale)),
            )
        }
        None => {
            let side = f64::from(ki_round(UNREADABLE_IMAGE_SIZE * image.scale));
            (side, side)
        }
    };
    turned_rect(image.pos, (w, h), image.orientation)
}
