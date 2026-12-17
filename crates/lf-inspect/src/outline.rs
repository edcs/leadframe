// Ported from KiCad: pcbnew/convert_shape_list_to_polygon.cpp (BuildBoardPolygonOutlines, doConvertOutlineToPolygon, processClosedShape, processShapeSegment, buildContourHierarchy, addOutlinesToPolygon, addHolesToPolygon, isCopperOutside, through crate::chain), pcbnew/board.h (DEFAULT_CHAINING_EPSILON_MM), pcbnew/board_stackup_manager/board_stackup.cpp (BuildBoardThicknessFromStackup), pcbnew/pad.cpp (PAD::GetEffectiveHoleShape: the hole is centred on the pad's position), pcbnew/exporters/export_idf.cpp and pcbnew/exporters/fab_model/fab_pin.cpp (how KiCad classes holes) @ 2608f6001b
// Deliberate differences: the outline comes back as flattened rings in millimetres in the caller's frame, not a SHAPE_POLY_SET, cut at `tolerance_mm` rather than the board's maximum error; an arc or circle takes KiCad's segment count rounded up rather than to the nearest, so no chord strays past the tolerance (beziers and ellipses keep the shared cutting, which aims at it). When any Edge.Cuts contour stays open, KiCad's conversion fails and it infers a rectangle from the bounding box; here `outlines` is empty and the open contours come back in `open_segments`, so an agent sees the outline is broken rather than a made-up one. A closed contour of fewer than three points counts as open. Contours that cross each other are not detected and nothing is merged with boolean operations: a cutout is a ring nested inside an outline, by `crate::chain::nest`, and a footprint's hole joins the first outline around its first point, as KiCad does when it keeps arcs. `isCopperOutside` tests a pad's anchor shape on each unique layer (not a custom pad's primitives) for any overlap with the footprint's outlines, by edge crossings and containment rather than a boolean intersection. KiCad has no mounting-hole test of its own: IDF export calls every NPTH, oblong or unnumbered hole `MTG` and the fab model calls every NPTH hole `HOLE`, which would leave no `npth` class. Here a hole is `mounting` when its footprint comes from KiCad's `MountingHole` library or is named `MountingHole...` and it is that footprint's largest hole (ties all count), whatever its plating; the footprint's smaller holes, such as the ring of vias in a `_Pad_Via` footprint, and every other pad hole keep `pth` or `npth`. A plated pad written without a drill, which reads with KiCad's 1 nm stand-in drill, has no hole here. A hole carries its pad's turn as `rotation_deg`. The bounding box is that of the Edge.Cuts shapes' centre lines, arcs and circles to their true extent, without stroke widths (`GetBoardEdgesBoundingBox` includes them).
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board outline and its holes: the Edge.Cuts shapes chained into outlines and cutouts as
//! KiCad builds the board polygon, the pieces that don't close, the board's thickness, and its
//! drilled holes by class, all in a coordinate frame.

use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::fmt;

use lf_board::pad_shape::{PadPolygon, round_rect_radius, transform_shape_to_polygon};
use lf_board::padstack::DrillShape;
use lf_board::{
    Board, BoardChild, BoardItem, FieldId, Footprint, ItemId, Pad, PadAttrib, PcbLayerId, Shape,
    ShapeKind,
};
use lf_geom::flatten::{ArcGeom, Point, bezier_points, chain_points};
use lf_geom::{IU_PER_MM, TransformTrs, Vector2I, ki_round};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::chain::{self, chain_pieces};
use crate::frame::{BoxMm, Frame, PointMm, ResolvedFrame};
use crate::geometry::{Geometry, GeometryOptions, item_geometry_with_owner};

/// `board_outline`'s default `limit`.
pub const DEFAULT_LIMIT: usize = 500;
/// The largest `limit` `board_outline` takes.
pub const MAX_LIMIT: usize = 10_000;
/// The default flattening tolerance, in millimetres.
pub const DEFAULT_TOLERANCE_MM: f64 = 0.005;
/// `DEFAULT_CHAINING_EPSILON_MM`: the most two ends may be apart and still join.
const CHAINING_EPSILON_MM: f64 = 0.01;

/// What a hole is for.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum HoleClass {
    /// An unplated pad hole that isn't a mounting hole.
    Npth,
    /// The largest pad hole, plated or not, in a footprint from KiCad's `MountingHole` library.
    Mounting,
    /// A plated pad hole that isn't a mounting hole.
    Pth,
    /// A via's hole.
    Via,
}

/// What `board_outline` returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OutlineOptions {
    /// The classes of hole to list. Default: `npth` and `mounting`.
    pub include: BTreeSet<HoleClass>,
    /// The most holes to list. Default 500, at most 10000.
    pub limit: usize,
    /// How far a flattened arc, circle or curve in `outlines` may stray from the true one, in
    /// millimetres. Default 0.005.
    pub tolerance_mm: f64,
}

impl Default for OutlineOptions {
    fn default() -> OutlineOptions {
        OutlineOptions {
            include: [HoleClass::Npth, HoleClass::Mounting].into_iter().collect(),
            limit: DEFAULT_LIMIT,
            tolerance_mm: DEFAULT_TOLERANCE_MM,
        }
    }
}

/// One board outline: its outer edge and the cutouts inside it, each a closed ring of points
/// (the last point isn't repeated).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Outline {
    pub outer: Vec<PointMm>,
    pub cutouts: Vec<Vec<PointMm>>,
}

/// An Edge.Cuts shape: its ID and its exact geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EdgeShape {
    pub id: String,
    pub geometry: Geometry,
}

/// Edge.Cuts shapes that chain end to end but don't close: their IDs in order along the run,
/// and the run's points, flattened. The gap is between its first and last points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpenSegment {
    pub ids: Vec<String>,
    pub points: Vec<PointMm>,
}

/// A hole's drill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HoleDrill {
    /// `circle` or `oblong`.
    pub shape: String,
    /// The hole's width and height before it turns.
    pub size_mm: PointMm,
    /// How far the hole is turned, in degrees anticlockwise as seen on screen: its pad's angle.
    pub rotation_deg: f64,
}

/// A drilled hole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hole {
    pub class: HoleClass,
    /// The hole's centre.
    pub position_mm: PointMm,
    pub drill: HoleDrill,
    /// The reference of the footprint the hole's pad belongs to; none for a via.
    pub owner_ref: Option<String>,
}

/// The board outline, its Edge.Cuts shapes, its thickness and its holes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardOutline {
    /// The closed outlines with their cutouts, arcs and curves flattened to `tolerance_mm`.
    /// Empty when there is no Edge.Cuts, or when any of it doesn't close.
    pub outlines: Vec<Outline>,
    /// Every Edge.Cuts shape, in footprints and on the board, exactly.
    pub shapes: Vec<EdgeShape>,
    /// The runs of Edge.Cuts that don't close.
    pub open_segments: Vec<OpenSegment>,
    /// The box around the Edge.Cuts shapes; none when there are none.
    pub bbox_mm: Option<BoxMm>,
    /// The board's thickness: the stackup's, or the board setting's when it has none.
    pub thickness_mm: f64,
    /// The tolerance the outlines were flattened to.
    pub tolerance_mm: f64,
    /// The holes of the classes asked for, footprint by footprint and pad by pad, then vias.
    pub holes: Vec<Hole>,
    /// More holes matched than `limit` let through.
    pub truncated: bool,
}

/// Why an outline can't be given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutlineError {
    /// `limit` is over [`MAX_LIMIT`].
    LimitTooLarge(usize),
    /// `tolerance_mm` isn't a length above zero that the board's units can hold.
    BadTolerance(f64),
}

impl fmt::Display for OutlineError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            OutlineError::LimitTooLarge(n) => write!(f, "limit {n} is over the most, {MAX_LIMIT}"),
            OutlineError::BadTolerance(t) => {
                write!(f, "tolerance_mm {t} isn't a length above zero")
            }
        }
    }
}

impl std::error::Error for OutlineError {}

/// An Edge.Cuts shape on the board, in board units: a closed ring, or an open run that chains.
struct Piece {
    id: ItemId,
    points: Vec<Point>,
    closed: bool,
    /// `[x_min, y_min, x_max, y_max]`.
    bbox: [f64; 4],
}

/// A contour built from pieces, by global piece index.
struct Built {
    pieces: Vec<usize>,
    points: Vec<Point>,
    closed: bool,
}

/// `BOARD::GetBoardPolygonOutlines` without the inferred outline, with the Edge.Cuts shapes,
/// the board's thickness and its holes.
pub fn board_outline(
    board: &Board,
    opts: &OutlineOptions,
    frame: &ResolvedFrame,
) -> Result<BoardOutline, OutlineError> {
    if opts.limit > MAX_LIMIT {
        return Err(OutlineError::LimitTooLarge(opts.limit));
    }
    let tol = opts.tolerance_mm;
    if !(tol.is_finite() && tol > 0.0 && tol * IU_PER_MM <= f64::from(i32::MAX)) {
        return Err(OutlineError::BadTolerance(tol));
    }
    let max_error = ki_round(tol * IU_PER_MM).max(1);
    let epsilon = CHAINING_EPSILON_MM * IU_PER_MM;

    let footprints: Vec<(ItemId, &Footprint)> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => match board.item(id) {
                Some(BoardItem::Footprint(fp)) => Some((*id, &**fp)),
                _ => None,
            },
            BoardChild::Raw(_) => None,
        })
        .collect();

    // As `PCB_TYPE_COLLECTOR` visits them: each footprint's shapes, then the board's.
    let mut pieces: Vec<Piece> = Vec::new();
    let mut edges: Vec<(ItemId, Option<ItemId>)> = Vec::new();
    let mut by_footprint: Vec<(usize, Vec<usize>)> = Vec::new();
    for (k, (fid, fp)) in footprints.iter().enumerate() {
        let mut own = Vec::new();
        for id in &fp.drawings {
            if let Some(BoardItem::Shape(shape)) = board.item(id)
                && shape.layer == PcbLayerId::EDGE_CUTS
            {
                edges.push((*id, Some(*fid)));
                for p in piece(*id, shape, Some(&fp.transform), max_error) {
                    own.push(pieces.len());
                    pieces.push(p);
                }
            }
        }
        if !own.is_empty() {
            by_footprint.push((k, own));
        }
    }
    for child in &board.children {
        if let BoardChild::Item(id) = child
            && let Some(BoardItem::Shape(shape)) = board.item(id)
            && shape.layer == PcbLayerId::EDGE_CUTS
        {
            edges.push((*id, None));
            pieces.extend(piece(*id, shape, None, max_error));
        }
    }

    // A footprint's Edge.Cuts that close make holes when its copper lies outside them or they
    // make more than one outline; otherwise they stay for the board's outline.
    let mut used = vec![false; pieces.len()];
    let mut fp_holes: Vec<Vec<Point>> = Vec::new();
    for (k, own) in &by_footprint {
        let built = convert(&pieces, own, epsilon);
        if !built.iter().all(|b| b.closed) {
            continue;
        }
        let rings: Vec<Vec<Point>> = built.iter().map(|b| b.points.clone()).collect();
        let nested = chain::nest(&rings);
        if nested.len() > 1 || is_copper_outside(board, footprints[*k].1, &rings, &nested) {
            fp_holes.extend(nested.iter().map(|(outer, _)| rings[*outer].clone()));
            for &i in own {
                used[i] = true;
            }
        }
    }

    let rest: Vec<usize> = (0..pieces.len()).filter(|&i| !used[i]).collect();
    let built = convert(&pieces, &rest, epsilon);
    let ids =
        |b: &Built| -> Vec<String> { b.pieces.iter().map(|&i| pieces[i].id.to_string()).collect() };
    let ring = |pts: &[Point]| -> Vec<PointMm> {
        pts.iter().map(|p| frame.to_frame_f64(p.0, p.1)).collect()
    };
    let open_segments: Vec<OpenSegment> = built
        .iter()
        .filter(|b| !b.closed)
        .map(|b| OpenSegment {
            ids: ids(b),
            points: ring(&b.points),
        })
        .collect();
    let mut outlines = Vec::new();
    if open_segments.is_empty() && !built.is_empty() {
        let rings: Vec<Vec<Point>> = built.iter().map(|b| b.points.clone()).collect();
        let mut nested: Vec<(usize, Vec<Vec<Point>>)> = chain::nest(&rings)
            .into_iter()
            .map(|(outer, holes)| (outer, holes.iter().map(|h| rings[*h].clone()).collect()))
            .collect();
        // A footprint's hole joins the first outline around its first point.
        for hole in fp_holes {
            if let Some((_, cutouts)) = nested
                .iter_mut()
                .find(|(outer, _)| chain::contains(&rings[*outer], hole[0]))
            {
                cutouts.push(hole);
            }
        }
        outlines = nested
            .into_iter()
            .map(|(outer, cutouts)| Outline {
                outer: ring(&rings[outer]),
                cutouts: cutouts.iter().map(|c| ring(c)).collect(),
            })
            .collect();
    }

    let shapes = edges
        .iter()
        .filter_map(|(id, owner)| {
            item_geometry_with_owner(
                board,
                id,
                owner.as_ref(),
                frame,
                &GeometryOptions::default(),
            )
            .map(|geometry| EdgeShape {
                id: id.to_string(),
                geometry,
            })
        })
        .collect();

    let bbox_mm = pieces
        .iter()
        .map(|p| p.bbox)
        .filter(|b| b[0] <= b[2] && b[1] <= b[3])
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })
        .map(|b| {
            let (a, c) = (
                frame.to_frame_f64(b[0], b[1]),
                frame.to_frame_f64(b[2], b[3]),
            );
            BoxMm {
                x_min: a.x.min(c.x),
                y_min: a.y.min(c.y),
                x_max: a.x.max(c.x),
                y_max: a.y.max(c.y),
            }
        });

    let (holes, truncated) = holes(board, &footprints, opts, frame);
    Ok(BoardOutline {
        outlines,
        shapes,
        open_segments,
        bbox_mm,
        thickness_mm: frame.length_to_frame(f64::from(thickness(board))),
        tolerance_mm: tol,
        holes,
        truncated,
    })
}

/// `BOARD::GetBoardPolygonOutlines` as a drill map reads it: every outline and cutout of the
/// board polygon as a closed ring in board units, cut at `max_error`. Empty when there is no
/// Edge.Cuts or any of it doesn't close (KiCad infers an outline then, which a drill map drops).
pub fn board_polygon_rings(board: &Board, max_error: i32) -> Vec<Vec<Point>> {
    let opts = OutlineOptions {
        include: BTreeSet::new(),
        tolerance_mm: f64::from(max_error.max(1)) / IU_PER_MM,
        ..OutlineOptions::default()
    };
    let frame = Frame::default().resolve(board);
    let Ok(outline) = board_outline(board, &opts, &frame) else {
        return Vec::new();
    };
    outline
        .outlines
        .iter()
        .flat_map(|o| std::iter::once(&o.outer).chain(&o.cutouts))
        .map(|ring| {
            ring.iter()
                .map(|p| (p.x * IU_PER_MM, p.y * IU_PER_MM))
                .collect()
        })
        .collect()
}

/// The board's thickness: `BuildBoardThicknessFromStackup` when the board has a stackup,
/// else `GetBoardThickness`.
fn thickness(board: &Board) -> i32 {
    let ds = &board.design_settings;
    let stacked = if ds.has_stackup && !ds.stackup.items.is_empty() {
        ds.stackup.build_board_thickness_from_stackup()
    } else {
        0
    };
    if stacked > 0 {
        stacked
    } else {
        ds.board_thickness
    }
}

fn f(p: Vector2I) -> Point {
    (f64::from(p.x), f64::from(p.y))
}

/// `processClosedShape` and the open shapes' points for `processShapeSegment`: an Edge.Cuts
/// shape placed on the board and flattened to `max_error`, with its exact bounding box. A
/// polygon shape gives a closed piece for each of its polygons.
fn piece(id: ItemId, shape: &Shape, t: Option<&TransformTrs>, max_error: i32) -> Vec<Piece> {
    flatten_shape(shape, t, max_error)
        .into_iter()
        .map(|flat| {
            // An arc or circle's box is its true extent, not its flattened points'.
            let bbox = if flat.exact.is_empty() {
                bounds(flat.points.iter())
            } else {
                bounds(
                    flat.exact
                        .iter()
                        .chain(flat.points.first())
                        .chain(flat.points.last()),
                )
            };
            Piece {
                id,
                points: flat.points,
                closed: flat.closed,
                bbox,
            }
        })
        .collect()
}

/// A shape flattened onto the board: its points, whether they close, and for an arc or a
/// circle the corners of its true extent.
pub(crate) struct FlatShape {
    pub points: Vec<Point>,
    pub closed: bool,
    pub exact: Vec<Point>,
}

/// A drawn shape placed on the board through `t` and flattened to `max_error`: the one
/// flattening the board outline and the courtyards share, so the same curve gives the same
/// points in both. Arcs and circles are cut on the board, after the footprint's transform, so
/// no chord strays past `max_error` (`flatten_within`); a polygon gives each of its outlines.
pub(crate) fn flatten_shape(
    shape: &Shape,
    t: Option<&TransformTrs>,
    max_error: i32,
) -> Vec<FlatShape> {
    let place = |p: Point| match t {
        Some(t) => t.apply_f64(p.0, p.1),
        None => p,
    };
    let at = |p: Vector2I| place(f(p));
    let scale = |r: f64| t.map_or(r, |t| t.apply_linear_scale(r));
    let mut exact: Vec<Point> = Vec::new();
    let (points, closed) = match shape.kind {
        ShapeKind::Segment => (vec![at(shape.start), at(shape.end)], false),
        ShapeKind::Arc => {
            let board = |p: Vector2I| f(t.map_or(p, |t| t.apply(p)));
            let (s, m, e) = (board(shape.start), board(shape.arc_mid), board(shape.end));
            // As `arc_points`: the ends exactly the shape's, so neighbours meet.
            let pts = match ArcGeom::through(s, m, e) {
                Some(arc) => {
                    exact.extend(extremes(&arc));
                    let mut pts = flatten_within(&arc, max_error);
                    let n = pts.len();
                    pts[0] = s;
                    pts[n - 1] = e;
                    pts
                }
                None => vec![s, e],
            };
            (pts, false)
        }
        ShapeKind::Circle => {
            let c = at(shape.start);
            let r = scale(
                f64::from(shape.start.x - shape.end.x)
                    .hypot(f64::from(shape.start.y - shape.end.y)),
            );
            exact.extend([(c.0 - r, c.1 - r), (c.0 + r, c.1 + r)]);
            // `SHAPE_ARC( center, center + (r, 0), ANGLE_360 )`.
            let mut pts = flatten_within(
                &ArcGeom {
                    center: c,
                    radius: r,
                    start: 0.0,
                    sweep: TAU,
                },
                max_error,
            );
            pts.pop();
            (pts, true)
        }
        ShapeKind::Rectangle => {
            let (s, e) = (f(shape.start), f(shape.end));
            let (x0, x1) = (s.0.min(e.0), s.0.max(e.0));
            let (y0, y1) = (s.1.min(e.1), s.1.max(e.1));
            let r = f64::from(shape.corner_radius)
                .min((x1 - x0) / 2.0)
                .min((y1 - y0) / 2.0);
            let mut pts: Vec<Point> = if r > 0.0 {
                // `ROUNDRECT::TransformToPolygon`: each corner a quarter circle.
                [
                    ((x0 + r, y0 + r), PI),
                    ((x1 - r, y0 + r), 3.0 * FRAC_PI_2),
                    ((x1 - r, y1 - r), 0.0),
                    ((x0 + r, y1 - r), FRAC_PI_2),
                ]
                .into_iter()
                .flat_map(|(center, start)| {
                    let corner = ArcGeom {
                        center,
                        radius: r,
                        start,
                        sweep: FRAC_PI_2,
                    };
                    flatten_within(&corner, max_error)
                })
                .collect()
            } else {
                vec![s, (e.0, s.1), e, (s.0, e.1)]
            };
            // Corners meet where the radius takes a whole side.
            pts.dedup();
            (pts.into_iter().map(place).collect(), true)
        }
        ShapeKind::Poly => {
            return shape
                .poly
                .polys
                .iter()
                .filter_map(|p| p.first())
                .map(|c| FlatShape {
                    points: chain_points(c, max_error).into_iter().map(place).collect(),
                    closed: true,
                    exact: Vec::new(),
                })
                .collect();
        }
        ShapeKind::Bezier => {
            let control = [shape.start, shape.bezier_c1, shape.bezier_c2, shape.end].map(at);
            (bezier_points(control, max_error), false)
        }
        ShapeKind::Ellipse => {
            let mut pts: Vec<Point> = shape
                .ellipse
                .points(false, max_error)
                .into_iter()
                .map(place)
                .collect();
            if pts.len() > 1 && pts.first() == pts.last() {
                pts.pop();
            }
            (pts, true)
        }
        ShapeKind::EllipseArc => (
            shape
                .ellipse
                .points(true, max_error)
                .into_iter()
                .map(place)
                .collect(),
            false,
        ),
    };
    vec![FlatShape {
        points,
        closed,
        exact,
    }]
}

/// `[x_min, y_min, x_max, y_max]` around points.
fn bounds<'a>(points: impl Iterator<Item = &'a Point>) -> [f64; 4] {
    points.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
        [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
    })
}

/// An arc as points, its chords never further than `max_error` from it: KiCad's segment count
/// (`GetArcToSegmentCount`) rounds to the nearest and can stray a little past the error, so the
/// count here rounds up, with KiCad's floor of eight segments to a circle.
fn flatten_within(arc: &ArcGeom, max_error: i32) -> Vec<Point> {
    const MIN_SEGCOUNT_FOR_CIRCLE: f64 = 8.0;
    let rel = (f64::from(max_error) / arc.radius.max(1.0)).min(1.0);
    let step = (2.0 * (1.0 - rel).acos()).min(TAU / MIN_SEGCOUNT_FOR_CIRCLE);
    let segs = (arc.sweep.abs() / step).ceil().max(1.0) as usize;
    (0..=segs)
        .map(|k| arc.point_at(k as f64 / segs as f64))
        .collect()
}

/// The points where an arc reaches furthest along each axis, among those it passes through.
fn extremes(arc: &ArcGeom) -> Vec<Point> {
    (0..4)
        .map(|k| f64::from(k) * FRAC_PI_2)
        .filter(|&a| {
            if arc.sweep >= 0.0 {
                (a - arc.start).rem_euclid(TAU) <= arc.sweep
            } else {
                (arc.start - a).rem_euclid(TAU) <= -arc.sweep
            }
        })
        .map(|a| {
            (
                arc.center.0 + arc.radius * a.cos(),
                arc.center.1 + arc.radius * a.sin(),
            )
        })
        .collect()
}

/// `doConvertOutlineToPolygon`'s contours over the pieces at `idx`: open pieces chained by
/// `crate::chain::chain_pieces`, closed ones as they are, in the order their first piece
/// seeded them.
fn convert(pieces: &[Piece], idx: &[usize], epsilon: f64) -> Vec<Built> {
    let open: Vec<usize> = idx.iter().copied().filter(|&i| !pieces[i].closed).collect();
    let runs: Vec<Vec<Point>> = open.iter().map(|&i| pieces[i].points.clone()).collect();
    let mut built: Vec<Built> = chain_pieces(&runs, epsilon)
        .into_iter()
        .map(|c| Built {
            pieces: c.pieces.iter().map(|&k| open[k]).collect(),
            points: c.points,
            closed: c.closed,
        })
        .collect();
    built.extend(idx.iter().filter(|&&i| pieces[i].closed).map(|&i| Built {
        pieces: vec![i],
        points: pieces[i].points.clone(),
        closed: pieces[i].points.len() >= 3,
    }));
    // Global indices follow the visiting order, so the smallest is the seed.
    built.sort_by_key(|b| b.pieces.iter().min().copied());
    built
}

/// `isCopperOutside`: whether any pad, on any of its unique layers, misses every one of the
/// footprint's outlines.
fn is_copper_outside(
    board: &Board,
    fp: &Footprint,
    rings: &[Vec<Point>],
    nested: &[(usize, Vec<usize>)],
) -> bool {
    let t = &fp.transform;
    let max_error = board.design_settings.legacy.max_error.max(1);
    fp.pads.iter().any(|id| {
        let Some(BoardItem::Pad(pad)) = board.item(id) else {
            return false;
        };
        pad.padstack.unique_layers().into_iter().any(|layer| {
            let size = pad.size(layer, Some(t));
            let radius = round_rect_radius(pad, layer, size);
            let shape =
                match transform_shape_to_polygon(pad, layer, Some(t), size, radius, 0, max_error) {
                    PadPolygon::Convex(points) => points,
                    PadPolygon::Custom { anchor, .. } => anchor,
                };
            let shape: Vec<Point> = shape.into_iter().map(f).collect();
            !nested.iter().any(|(outer, holes)| {
                let holes: Vec<&[Point]> = holes.iter().map(|h| rings[*h].as_slice()).collect();
                overlaps(&shape, &rings[*outer], &holes)
            })
        })
    })
}

/// Whether a convex polygon and a polygon with holes share any area.
fn overlaps(shape: &[Point], outer: &[Point], holes: &[&[Point]]) -> bool {
    if shape.len() < 3 || outer.len() < 3 {
        return false;
    }
    let crosses = |ring: &[Point]| {
        edges(shape).any(|(a, b)| edges(ring).any(|(c, d)| segments_cross(a, b, c, d)))
    };
    if crosses(outer) || holes.iter().any(|h| crosses(h)) {
        return true;
    }
    // No edges cross: the shape is wholly inside or outside each ring.
    let n = shape.len() as f64;
    let centre = shape
        .iter()
        .fold((0.0, 0.0), |acc, p| (acc.0 + p.0 / n, acc.1 + p.1 / n));
    let inside =
        chain::contains(outer, centre) && !holes.iter().any(|h| chain::contains(h, centre));
    inside || chain::contains(shape, outer[0])
}

fn edges(ring: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    (0..ring.len()).map(move |i| (ring[i], ring[(i + 1) % ring.len()]))
}

/// Whether two segments cross at a point inside both.
fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |p: Point, q: Point, r: Point| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// The holes of the classes asked for, in board order, up to the limit, and whether more
/// matched.
fn holes(
    board: &Board,
    footprints: &[(ItemId, &Footprint)],
    opts: &OutlineOptions,
    frame: &ResolvedFrame,
) -> (Vec<Hole>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut add = |hole: Hole| {
        if !opts.include.contains(&hole.class) {
            return;
        }
        if out.len() < opts.limit {
            out.push(hole);
        } else {
            truncated = true;
        }
    };
    let mm = |iu: i32| frame.length_to_frame(f64::from(iu));
    for (_, fp) in footprints {
        let t = Some(&fp.transform);
        let reference = reference(board, fp);
        let drilled: Vec<(&Pad, Vector2I, HoleClass)> = fp
            .pads
            .iter()
            .filter_map(|id| match board.item(id) {
                Some(BoardItem::Pad(pad)) => Some(&**pad),
                _ => None,
            })
            .filter_map(|pad| {
                let drill = pad.drill_size(t);
                // A plated pad written without a drill reads with a 1 nm one (the reader's
                // stand-in, as KiCad's): it has no hole.
                if drill.x <= 1 || drill.y <= 1 || pad.padstack.drill.shape == DrillShape::Undefined
                {
                    return None;
                }
                let class = match pad.attribute() {
                    PadAttrib::Pth => HoleClass::Pth,
                    PadAttrib::Npth => HoleClass::Npth,
                    PadAttrib::Smd | PadAttrib::Conn | PadAttrib::NonComponent => return None,
                };
                Some((pad, drill, class))
            })
            .collect();
        // In a mounting-hole footprint only the largest hole is the mounting hole: a
        // `MountingHole_*_Pad_Via` footprint rings it with small plated vias, which stay `pth`.
        let largest = is_mounting_hole(fp)
            .then(|| drilled.iter().map(|(_, d, _)| d.x.max(d.y)).max())
            .flatten();
        for (pad, drill, class) in drilled {
            let class = if largest == Some(drill.x.max(drill.y)) {
                HoleClass::Mounting
            } else {
                class
            };
            let oblong = pad.padstack.drill.shape == DrillShape::Oblong && drill.x != drill.y;
            add(Hole {
                class,
                position_mm: frame.to_frame(pad.position(t)),
                drill: HoleDrill {
                    shape: if oblong { "oblong" } else { "circle" }.to_string(),
                    size_mm: PointMm {
                        x: mm(drill.x),
                        y: mm(if oblong { drill.y } else { drill.x }),
                    },
                    rotation_deg: frame.angle_to_frame(pad.orientation(t)),
                },
                owner_ref: reference.clone(),
            });
        }
    }
    let netclass = &board.design_settings.net_settings.default_netclass;
    for child in &board.children {
        if let BoardChild::Item(id) = child
            && let Some(BoardItem::Via(via)) = board.item(id)
        {
            let drill = via.drill_value((netclass.via_drill, netclass.microvia_drill));
            if drill <= 0 {
                continue;
            }
            add(Hole {
                class: HoleClass::Via,
                position_mm: frame.to_frame(via.position),
                drill: HoleDrill {
                    shape: "circle".to_string(),
                    size_mm: PointMm {
                        x: mm(drill),
                        y: mm(drill),
                    },
                    rotation_deg: 0.0,
                },
                owner_ref: None,
            });
        }
    }
    (out, truncated)
}

/// A footprint from KiCad's `MountingHole` library, or named as one.
fn is_mounting_hole(fp: &Footprint) -> bool {
    fp.fpid.nickname == "MountingHole" || fp.fpid.item_name.starts_with("MountingHole")
}

/// A footprint's reference, as the file holds it.
fn reference(board: &Board, fp: &Footprint) -> Option<String> {
    fp.fields.iter().find_map(|id| match board.item(id) {
        Some(BoardItem::Field(field)) if field.id == FieldId::Reference => {
            Some(field.text.text.text.clone())
        }
        _ => None,
    })
}
