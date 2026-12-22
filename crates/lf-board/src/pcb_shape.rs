// Ported from KiCad: pcbnew/pcb_shape.h, pcbnew/pcb_shape.cpp (PCB_SHAPE, Move, Rotate, Mirror, Normalize, Flip, GetWidth, fpScaleLinear), common/eda_shape.cpp (EDA_SHAPE: move, rotate, flip, mirror, SetArcGeometry, SetArcOrSegment, GetArcMid, CalcArcAngles, IsClosed, IsPolyShapeValid, Compare), include/eda_fill.h (FILL_T) @ 717864d
// Deliberate differences: a shape holds the geometry its file gave, which is also what the formatter writes: at board level KiCad's library-frame and board-frame values are the same, and inside a footprint they are the library-frame values, so the footprint family adds the baking into board frame and keeps these as the library copy. Derived data is not kept: the arc centre, the flattened bezier points, the hatch lines and the line chain's polyline for an arc. An ellipse arc's computed end points are not kept either, so `compare` skips them. Where KiCad's `Compare` sees a polygon's vertices it sees the flattened arcs too; here an arc counts as the points it was written with. A rectangle turned off the quarter turns becomes a polygon whose rounded corners stay arcs, where KiCad flattens them for its own use and writes them back as arcs. Turning an ellipse leaves the start and end it keeps where they were, as KiCad works them out again from the ellipse.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::{
    Box2I, EdaAngle, FlipDirection, ShapePolySet, TransformTrs, Vector2I, arc, ki_round,
    mirror_point,
};

use crate::stroke_params::{LineEnding, LineStyle, Stroke};
use crate::{Kiid, PcbLayerId};

/// `SHAPE_T`, less the undefined value. The discriminants are KiCad's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShapeKind {
    #[default]
    Segment = 0,
    Rectangle = 1,
    Arc = 2,
    Circle = 3,
    Poly = 4,
    Bezier = 5,
    Ellipse = 6,
    EllipseArc = 7,
}

/// `FILL_T`, with the values a board file can hold. The discriminants are KiCad's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillMode {
    #[default]
    NoFill = 1,
    FilledShape = 2,
    Hatch = 5,
    ReverseHatch = 6,
    CrossHatch = 7,
}

/// The ellipse of `gr_ellipse` and `gr_ellipse_arc`: `EDA_SHAPE::m_ellipse`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ellipse {
    pub center: Vector2I,
    pub major_radius: i32,
    pub minor_radius: i32,
    pub rotation: EdaAngle,
    pub start_angle: EdaAngle,
    pub end_angle: EdaAngle,
}

impl Ellipse {
    /// The ellipse as points, or with `arc` its arc from `start_angle` to `end_angle`, cut
    /// fine enough for `max_error` (see `lf_geom::flatten::ellipse_points`).
    pub fn points(&self, arc: bool, max_error: i32) -> Vec<(f64, f64)> {
        lf_geom::flatten::ellipse_points(
            self.center,
            (self.major_radius, self.minor_radius),
            self.rotation,
            arc.then_some((self.start_angle, self.end_angle)),
            max_error,
        )
    }
}

/// `PCB_SHAPE`.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub kind: ShapeKind,
    /// The start of a segment, rectangle or arc, the centre of a circle, and the first point
    /// of a bezier curve.
    pub start: Vector2I,
    /// The end point; for a circle, a point on it.
    pub end: Vector2I,
    /// The middle point of an arc, as the file gave it. A file's arc is wound the way KiCad
    /// keeps it, and when it isn't, `set_arc_geometry` has swapped `start` and `end`.
    pub arc_mid: Vector2I,
    /// A rectangle's corner radius.
    pub corner_radius: i32,
    pub bezier_c1: Vector2I,
    pub bezier_c2: Vector2I,
    /// A polygon's outlines. Only the first is written.
    pub poly: ShapePolySet,
    pub ellipse: Ellipse,
    pub stroke: Stroke,
    pub fill: FillMode,
    pub start_ending: LineEnding,
    pub end_ending: LineEnding,
    pub layer: PcbLayerId,
    /// `m_hasSolderMask`: a shape on a copper layer also open on the mask layer.
    pub has_solder_mask: bool,
    pub solder_mask_margin: Option<i32>,
    pub locked: bool,
    /// The name of the net the shape is on, when it is on one.
    pub net: Option<String>,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Shape {
    /// `PCB_SHAPE( nullptr, SHAPE_T::SEGMENT )`.
    fn default() -> Self {
        Shape {
            uuid: None,
            kind: ShapeKind::Segment,
            start: Vector2I::default(),
            end: Vector2I::default(),
            arc_mid: Vector2I::default(),
            corner_radius: 0,
            bezier_c1: Vector2I::default(),
            bezier_c2: Vector2I::default(),
            poly: ShapePolySet::default(),
            ellipse: Ellipse::default(),
            // `DEFAULT_LINE_WIDTH` is 0.1 mm.
            stroke: Stroke::new(100_000, LineStyle::Default),
            fill: FillMode::NoFill,
            start_ending: LineEnding::default(),
            end_ending: LineEnding::default(),
            layer: PcbLayerId::F_CU,
            has_solder_mask: false,
            solder_mask_margin: None,
            locked: false,
            net: None,
            custom_properties: BTreeMap::new(),
        }
    }
}

/// `TEST_E( a, b )`: a difference over `EPSILON`, the way `EDA_SHAPE::Compare` sees it.
fn test_e(a: i32, b: i32) -> Option<Ordering> {
    if (i64::from(a) - i64::from(b)).abs() > 2 {
        Some(a.cmp(&b))
    } else {
        None
    }
}

fn test_pt(a: Vector2I, b: Vector2I) -> Option<Ordering> {
    test_e(a.x, b.x).or_else(|| test_e(a.y, b.y))
}

impl Shape {
    /// `EDA_SHAPE::SetArcGeometry`: the three points of an arc as KiCad keeps it. If the file
    /// winds the arc the other way round, the ends swap, so the middle point stays on the
    /// arc.
    pub fn set_arc_geometry(&mut self, start: Vector2I, mid: Vector2I, end: Vector2I) {
        self.kind = ShapeKind::Arc;
        self.start = start;
        self.end = end;
        let center = arc::calc_arc_center(start, mid, end);
        let new_mid = computed_arc_mid(start, end, center);
        // If the input winding doesn't match the internal winding, the calculated midpoint
        // ends up on the other side of the arc.
        let dist = (
            f64::from(new_mid.x) - f64::from(mid.x),
            f64::from(new_mid.y) - f64::from(mid.y),
        );
        let dist2 = (
            f64::from(new_mid.x) - f64::from(center.x),
            f64::from(new_mid.y) - f64::from(center.y),
        );
        if dist.0 * dist.0 + dist.1 * dist.1 > dist2.0 * dist2.0 + dist2.1 * dist2.1 {
            std::mem::swap(&mut self.start, &mut self.end);
        }
        // The cached mid point `GetArcMid` returns while nothing moves.
        self.arc_mid = mid;
    }

    /// The mirroring both flips share: the points about `centre`, an arc's ends swapped so it
    /// keeps its direction, a polygon's arcs kept as arcs, an ellipse reflected.
    fn mirror_geometry(&mut self, centre: Vector2I, direction: FlipDirection) {
        let m = |p: Vector2I| mirror_point(p, centre, direction);
        match self.kind {
            ShapeKind::Segment | ShapeKind::Rectangle | ShapeKind::Circle => {
                self.start = m(self.start);
                self.end = m(self.end);
            }
            ShapeKind::Arc => {
                self.start = m(self.start);
                self.end = m(self.end);
                self.arc_mid = m(self.arc_mid);
                std::mem::swap(&mut self.start, &mut self.end);
            }
            ShapeKind::Bezier => {
                self.start = m(self.start);
                self.end = m(self.end);
                self.bezier_c1 = m(self.bezier_c1);
                self.bezier_c2 = m(self.bezier_c2);
            }
            ShapeKind::Poly => self.poly.mirror(centre, direction),
            ShapeKind::Ellipse | ShapeKind::EllipseArc => {
                let e = &mut self.ellipse;
                e.center = m(e.center);
                e.rotation = -e.rotation;
                let (old_start, old_end) = (e.start_angle, e.end_angle);
                match direction {
                    FlipDirection::LeftRight => {
                        e.start_angle = EdaAngle::ANGLE_180 - old_end;
                        e.end_angle = EdaAngle::ANGLE_180 - old_start;
                    }
                    FlipDirection::TopBottom => {
                        e.start_angle = -old_end;
                        e.end_angle = -old_start;
                    }
                }
            }
        }
    }

    /// `PCB_SHAPE::Flip` for a footprint's shape: the library-frame geometry mirrors about
    /// `lib_centre` (the flip centre taken into the library frame) and the layer goes to the
    /// other side. Line endings stay where they were.
    pub fn flip_lib(
        &mut self,
        lib_centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.mirror_geometry(lib_centre, direction);
        self.layer = flip_layer(self.layer);
    }

    /// `PCB_SHAPE::Flip` for a shape that isn't in a footprint (`EDA_SHAPE::flip`): as
    /// [`Shape::flip_lib`], but an arc's line endings travel with its swapped ends, and its
    /// middle point is worked out again. KiCad mirrors the arc's centre, not the mid point
    /// it read, and `GetArcMid` recomputes the mid point once the ends no longer match the
    /// ones it was read with.
    pub fn flip_raw(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        let arc_centre = (self.kind == ShapeKind::Arc)
            .then(|| arc::calc_arc_center(self.start, self.arc_mid, self.end));
        self.mirror_geometry(centre, direction);
        if let Some(arc_centre) = arc_centre {
            let arc_centre = mirror_point(arc_centre, centre, direction);
            self.arc_mid = computed_arc_mid(self.start, self.end, arc_centre);
            std::mem::swap(&mut self.start_ending, &mut self.end_ending);
        }
        self.layer = flip_layer(self.layer);
    }

    /// The points `EDA_SHAPE::move` shifts for the shape's kind. An arc's cached middle point
    /// moves with its ends; a polygon moves its outlines only; an ellipse moves its centre and
    /// the start and end it keeps.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        match self.kind {
            ShapeKind::Arc => {
                f(&mut self.arc_mid);
                f(&mut self.start);
                f(&mut self.end);
            }
            ShapeKind::Segment | ShapeKind::Rectangle | ShapeKind::Circle => {
                f(&mut self.start);
                f(&mut self.end);
            }
            ShapeKind::Poly => self.poly.for_each_point_mut(f),
            ShapeKind::Bezier => {
                f(&mut self.start);
                f(&mut self.end);
                f(&mut self.bezier_c1);
                f(&mut self.bezier_c2);
            }
            ShapeKind::Ellipse | ShapeKind::EllipseArc => {
                f(&mut self.ellipse.center);
                f(&mut self.start);
                f(&mut self.end);
            }
        }
    }

    /// `PCB_SHAPE::Move` for a shape that isn't in a footprint: `EDA_SHAPE::move`, with
    /// nothing to sync since the library copy is the board copy.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.moved_points(&mut |p| *p = *p + offset);
    }

    /// `PCB_SHAPE::Rotate` for a shape that isn't in a footprint (`EDA_SHAPE::rotate`): the
    /// points turn about `centre`. An arc's cached middle point turns with its ends. A
    /// rectangle turned off the quarter turns becomes the polygon of its outline, rounded
    /// corners kept as arcs. An ellipse's major axis turns the other way, as its rotation is
    /// measured with Y up.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        let r = |p: Vector2I| p.rotate_about(centre, angle);
        match self.kind {
            ShapeKind::Segment | ShapeKind::Circle => {
                self.start = r(self.start);
                self.end = r(self.end);
            }
            ShapeKind::Arc => {
                self.start = r(self.start);
                self.end = r(self.end);
                self.arc_mid = r(self.arc_mid);
            }
            ShapeKind::Rectangle => {
                if angle.is_cardinal() {
                    self.start = r(self.start);
                    self.end = r(self.end);
                } else {
                    // Convert a non-cardinally-rotated rect to a polygon.
                    self.kind = ShapeKind::Poly;
                    if let Some(poly) = crate::effective_shape::round_rect_outline(self) {
                        self.poly = poly;
                    }
                    self.poly.rotate(angle, centre);
                }
            }
            ShapeKind::Poly => self.poly.rotate(angle, centre),
            ShapeKind::Bezier => {
                self.start = r(self.start);
                self.end = r(self.end);
                self.bezier_c1 = r(self.bezier_c1);
                self.bezier_c2 = r(self.bezier_c2);
            }
            ShapeKind::Ellipse | ShapeKind::EllipseArc => {
                self.ellipse.center = r(self.ellipse.center);
                self.ellipse.rotation = self.ellipse.rotation - angle;
            }
        }
    }

    /// `PCB_SHAPE::Mirror( centre, direction )` for a shape that isn't in a footprint:
    /// `EDA_SHAPE::mirror` about the axis `MIRROR_AXIS` gives, which is square to the board,
    /// so a rectangle stays a rectangle. The layer stays. An arc is set again from its
    /// mirrored points, which keeps its winding by swapping its ends, and its line endings
    /// stay with their points.
    pub fn mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        let m = |p: Vector2I| mirror_point(p, centre, direction);
        match self.kind {
            ShapeKind::Segment | ShapeKind::Circle | ShapeKind::Rectangle => {
                self.start = m(self.start);
                self.end = m(self.end);
            }
            ShapeKind::Arc => {
                let start = m(self.start);
                self.set_arc_geometry(start, m(self.arc_mid), m(self.end));
                if self.start != start {
                    std::mem::swap(&mut self.start_ending, &mut self.end_ending);
                }
            }
            ShapeKind::Poly => self.poly.mirror(centre, direction),
            ShapeKind::Bezier => {
                self.start = m(self.start);
                self.end = m(self.end);
                self.bezier_c1 = m(self.bezier_c1);
                self.bezier_c2 = m(self.bezier_c2);
            }
            ShapeKind::Ellipse | ShapeKind::EllipseArc => {
                let e = &mut self.ellipse;
                let axis_angle = lf_geom::mirror_axis(direction);
                let old_start = e.start_angle;
                e.center = m(e.center);
                e.rotation = EdaAngle(2.0 * axis_angle.0 - e.rotation.0).normalized();
                // The mirrored parameterisation runs the other way round.
                e.start_angle = -e.end_angle;
                e.end_angle = -old_start;
            }
        }
    }

    /// `PCB_SHAPE::Normalize`: a rectangle's start is its top left corner, and a polygon of
    /// one outline with four sides square to the board becomes that rectangle.
    pub fn normalize(&mut self) {
        match self.kind {
            ShapeKind::Rectangle => self.normalize_rectangle(),
            ShapeKind::Poly => {
                if self.poly.outline_count() != 1 {
                    return;
                }
                let outline = self.poly.outline(0);
                if outline.segment_count() != 4 || !outline.arcs.is_empty() {
                    return;
                }
                let seg = |i: usize| outline.segment(i);
                let horizontal = |i: usize| seg(i).a.y == seg(i).b.y;
                let vertical = |i: usize| seg(i).a.x == seg(i).b.x;
                let corners = |across: usize, down: usize| {
                    let (a, b) = (seg(across), seg(down));
                    (
                        Vector2I::new(a.a.x.min(a.b.x), b.a.y.min(b.b.y)),
                        Vector2I::new(a.a.x.max(a.b.x), b.a.y.max(b.b.y)),
                    )
                };
                let rect = if horizontal(0) && vertical(1) && horizontal(2) && vertical(3) {
                    Some(corners(0, 1))
                } else if vertical(0) && horizontal(1) && vertical(2) && horizontal(3) {
                    Some(corners(1, 0))
                } else {
                    None
                };
                if let Some((start, end)) = rect {
                    self.kind = ShapeKind::Rectangle;
                    self.start = start;
                    self.end = end;
                }
            }
            _ => {}
        }
    }

    /// `EDA_SHAPE::SetArcOrSegment`: an arc whose points are on a line is a segment.
    pub fn set_arc_or_segment(&mut self, start: Vector2I, mid: Vector2I, end: Vector2I) {
        if arc::is_straight_arc(start, mid, end) {
            self.kind = ShapeKind::Segment;
            self.start = start;
            self.end = end;
        } else {
            self.set_arc_geometry(start, mid, end);
        }
    }

    /// `PCB_SHAPE::Normalize` for a rectangle: the start is the top left corner.
    pub fn normalize_rectangle(&mut self) {
        let mut rect = Box2I::new(self.start, self.end - self.start);
        rect.normalize();
        self.start = rect.origin;
        self.end = rect.end();
    }

    /// `EDA_SHAPE::IsClosed`. A bezier curve counts as closed when it ends where it starts.
    pub fn is_closed(&self) -> bool {
        match self.kind {
            ShapeKind::Circle | ShapeKind::Rectangle | ShapeKind::Ellipse => true,
            ShapeKind::Arc | ShapeKind::Segment | ShapeKind::EllipseArc => false,
            ShapeKind::Poly => self.poly.outline_count() > 0 && self.poly.outline(0).is_closed(),
            ShapeKind::Bezier => self.start == self.end,
        }
    }

    /// `EDA_SHAPE::IsPolyShapeValid`.
    pub fn is_poly_shape_valid(&self) -> bool {
        self.poly.outline_count() > 0 && self.poly.outline(0).point_count() > 2
    }

    /// `PCB_SHAPE::GetWidth`: the stroke width with a negative width clamped to zero, scaled by
    /// the mean of the footprint's scales (`fpScaleLinear`) when the shape is a footprint's,
    /// `fp` being that footprint's transform.
    pub fn width(&self, fp: Option<&TransformTrs>) -> i32 {
        scaled_width(self.stroke.width, fp)
    }

    /// Whether the shape is filled with any fill: `IsAnyFill`.
    pub fn is_any_fill(&self) -> bool {
        self.fill != FillMode::NoFill
    }

    /// `EDA_SHAPE::Compare`, as an ordering.
    pub fn compare(&self, other: &Shape) -> Ordering {
        if let Some(o) = test_pt(self.start, other.start).or_else(|| test_pt(self.end, other.end)) {
            return o;
        }
        let kinds = (self.kind as i32).cmp(&(other.kind as i32));
        if kinds != Ordering::Equal {
            return kinds;
        }
        let shape_specific = match self.kind {
            ShapeKind::Rectangle => {
                let a = self.corner_radius;
                let b = other.corner_radius;
                if a != b { Some(a.cmp(&b)) } else { None }
            }
            ShapeKind::Arc => test_pt(self.arc_mid, other.arc_mid),
            ShapeKind::Bezier => test_pt(self.bezier_c1, other.bezier_c1)
                .or_else(|| test_pt(self.bezier_c2, other.bezier_c2)),
            ShapeKind::Ellipse | ShapeKind::EllipseArc => {
                let e = &self.ellipse;
                let o = &other.ellipse;
                let tenths = |a: EdaAngle| lf_geom::ki_round(a.0 * 10.0);
                let mut r = test_pt(e.center, o.center)
                    .or_else(|| test_e(e.major_radius, o.major_radius))
                    .or_else(|| test_e(e.minor_radius, o.minor_radius))
                    .or_else(|| test_e(tenths(e.rotation), tenths(o.rotation)));
                if r.is_none() && self.kind == ShapeKind::EllipseArc {
                    r = test_e(tenths(e.start_angle), tenths(o.start_angle))
                        .or_else(|| test_e(tenths(e.end_angle), tenths(o.end_angle)));
                }
                r
            }
            ShapeKind::Poly => {
                let a = total_vertices(&self.poly);
                let b = total_vertices(&other.poly);
                if a != b { Some(a.cmp(&b)) } else { None }
            }
            ShapeKind::Segment | ShapeKind::Circle => None,
        };
        if let Some(o) = shape_specific {
            return o;
        }
        let (mine, theirs) = (vertices(&self.poly), vertices(&other.poly));
        for (a, b) in mine.iter().zip(theirs.iter()) {
            if let Some(o) = test_pt(*a, *b) {
                return o;
            }
        }
        if let Some(o) = test_e(self.stroke.width, other.stroke.width) {
            return o;
        }
        (self.stroke.style as i32)
            .cmp(&(other.stroke.style as i32))
            .then((self.fill as i32).cmp(&(other.fill as i32)))
    }

    /// Raw sub-nodes this item holds: none, because every token a shape can hold is typed.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

/// `fpScaleLinear`: the mean of a footprint's scales, or 1 outside a footprint.
pub fn fp_scale_linear(fp: Option<&TransformTrs>) -> f64 {
    fp.map_or(1.0, |t| (t.scale_x + t.scale_y) * 0.5)
}

/// `PCB_SHAPE::GetWidth` for a stored width `lib`: clamped to zero, then scaled by
/// [`fp_scale_linear`].
pub fn scaled_width(lib: i32, fp: Option<&TransformTrs>) -> i32 {
    let lib = lib.max(0);
    let s = fp_scale_linear(fp);
    if s == 1.0 {
        lib
    } else {
        ki_round(f64::from(lib) * s)
    }
}

/// `SHAPE_POLY_SET::TotalVertices`.
pub fn total_vertices(poly: &ShapePolySet) -> usize {
    poly.polys
        .iter()
        .map(|p| p.iter().map(|c| c.point_count()).sum::<usize>())
        .sum()
}

/// `CVertex( 0 .. TotalVertices )`: every point of every outline and hole, in order.
fn vertices(poly: &ShapePolySet) -> Vec<Vector2I> {
    poly.polys
        .iter()
        .flat_map(|p| p.iter().flat_map(|c| c.points.iter().copied()))
        .collect()
}

/// `EDA_SHAPE::GetArcMid` when nothing is cached: the start point turned half way round the
/// arc about its centre.
pub fn computed_arc_mid(start: Vector2I, end: Vector2I, center: Vector2I) -> Vector2I {
    let start_radial = (
        f64::from(start.x) - f64::from(center.x),
        f64::from(start.y) - f64::from(center.y),
    );
    let end_radial = (
        f64::from(end.x) - f64::from(center.x),
        f64::from(end.y) - f64::from(center.y),
    );
    // `CalcArcAngles`.
    let start_angle = arc::angle_of_vector(start_radial.0, start_radial.1);
    let mut end_angle = arc::angle_of_vector(end_radial.0, end_radial.1);
    if end_angle == start_angle {
        end_angle = start_angle + EdaAngle::ANGLE_360;
    }
    while end_angle < start_angle {
        end_angle = end_angle + EdaAngle::ANGLE_360;
    }
    let arc_angle = end_angle - start_angle;
    // `RotatePoint( mid, m_arcCenter, -GetArcAngle() / 2.0 )`.
    start.rotate_about(center, EdaAngle(-arc_angle.0 / 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    #[test]
    fn a_counter_clockwise_arc_keeps_its_ends() {
        // Quarter circle of radius 10 mm about the origin, wound the way KiCad keeps it.
        let r = 10_000_000.0f64;
        let m = (r * std::f64::consts::FRAC_1_SQRT_2).round() as i32;
        let mut s = Shape::default();
        s.set_arc_geometry(v(10_000_000, 0), v(m, m), v(0, 10_000_000));
        let kept = (s.start, s.arc_mid, s.end);
        let mut t = Shape::default();
        t.set_arc_geometry(v(0, 10_000_000), v(m, m), v(10_000_000, 0));
        // One winding keeps the points as given; the other has its ends swapped.
        assert_ne!((t.start, t.end), (v(0, 10_000_000), v(10_000_000, 0)));
        assert_eq!(kept.1, t.arc_mid);
        assert_eq!((t.start, t.end), (s.start, s.end));
    }

    #[test]
    fn collinear_arc_becomes_a_segment() {
        let mut s = Shape {
            kind: ShapeKind::Arc,
            ..Shape::default()
        };
        s.set_arc_or_segment(v(0, 0), v(5, 5), v(10, 10));
        assert_eq!(s.kind, ShapeKind::Segment);
        assert_eq!((s.start, s.end), (v(0, 0), v(10, 10)));
    }

    #[test]
    fn rectangle_normalizes_to_top_left_start() {
        let mut s = Shape {
            kind: ShapeKind::Rectangle,
            start: v(10, 10),
            end: v(2, 3),
            ..Shape::default()
        };
        s.normalize_rectangle();
        assert_eq!((s.start, s.end), (v(2, 3), v(10, 10)));
    }

    #[test]
    fn compare_ignores_differences_within_epsilon() {
        let a = Shape {
            start: v(0, 0),
            end: v(100, 0),
            ..Shape::default()
        };
        let mut b = a.clone();
        b.end = v(102, 0);
        assert_eq!(a.compare(&b), Ordering::Equal);
        b.end = v(103, 0);
        assert_eq!(a.compare(&b), Ordering::Less);
    }

    /// `EDA_SHAPE` `SetArcGeometry`, the "Issue 15694" cases of `qa/tests/common/test_eda_shape.cpp`.
    #[test]
    fn set_arc_geometry_finds_the_winding_of_issue_15694() {
        // Clockwise: nothing is swapped.
        let mut cw = Shape::default();
        cw.set_arc_geometry(v(10_000_000, 0), v(0, 10_000_000), v(-10_000_000, 0));
        assert_eq!((cw.start, cw.end), (v(10_000_000, 0), v(-10_000_000, 0)));
        // Anticlockwise: the start is the end after swapping.
        let mut ccw = Shape::default();
        ccw.set_arc_geometry(v(-10_000_000, 0), v(0, 10_000_000), v(10_000_000, 0));
        assert_eq!((ccw.start, ccw.end), (v(10_000_000, 0), v(-10_000_000, 0)));
    }

    /// A flipped arc's mid point is worked out from its mirrored centre, so a mid point a
    /// nanometre off the arc comes back on it.
    #[test]
    fn flip_raw_recomputes_the_arc_mid_point() {
        let r = 10_000_000.0f64;
        let m = (r * std::f64::consts::FRAC_1_SQRT_2).round() as i32;
        let mut s = Shape::default();
        // The cached mid point is a nanometre off the one `GetArcMid` would work out.
        s.set_arc_geometry(v(10_000_000, 0), v(m + 1, m), v(0, 10_000_000));
        let centre = arc::calc_arc_center(s.start, s.arc_mid, s.end);
        s.flip_raw(v(0, 0), FlipDirection::TopBottom, &|l| l);
        let mirrored = mirror_point(centre, v(0, 0), FlipDirection::TopBottom);
        assert_eq!(s.arc_mid, computed_arc_mid(s.start, s.end, mirrored));
        assert_ne!(s.arc_mid, v(m + 1, -m));
    }

    /// `SetArcGeometryKeepsMidWhenEndsSwap`: the mid point as read, swapped or not.
    #[test]
    fn set_arc_geometry_keeps_the_mid_point_when_the_ends_swap() {
        let mid = v(6_000_000, 8_000_000);
        for swap in [false, true] {
            let mut s = Shape::default();
            if swap {
                s.set_arc_geometry(v(-10_000_000, 0), mid, v(10_000_000, 0));
            } else {
                s.set_arc_geometry(v(10_000_000, 0), mid, v(-10_000_000, 0));
            }
            assert!(s.start == v(10_000_000, 0));
            assert_eq!(s.arc_mid, mid);
        }
    }
}
