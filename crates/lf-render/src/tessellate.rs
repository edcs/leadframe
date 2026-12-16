// Ported from KiCad: none (Leadframe's triangle meshes; KiCad's OpenGL GAL draws segments, circles and arcs with shaders, and triangulates polygons with its own code); the least stroke width from common/gal/graphics_abstraction_layer.cpp (GAL::SetMinLineWidth) and common/gal/shaders/kicad_vert.glsl (u_minLinePixelWidth, a zero line width drawn a pixel wide) @ 2608f6001b
// Deliberate differences: a stroke vertex carries its offset from the centre line and the shader pushes it out to half a pixel, where the GAL's shaders rebuild each line from its centre, width and pixel size and round it to whole pixels. A zero-width stroke is tessellated one nanometre wide and widened from there.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Triangle meshes in board units, and the primitives the painter draws with.
//!
//! Curves are cut into straight pieces with KiCad's own rule, `GetArcToSegmentCount` at the
//! board's maximum error, so every vertex lies on the true curve and the error stays inside.
//! Round caps and circles use a multiple of four pieces, so their extreme points are vertices
//! and a mesh's bounds match the true shape's. Polygons with holes are filled with `lyon`,
//! even-odd; convex outlines are fanned.
//!
//! KiCad's GAL draws every stroke at least a pixel wide (`GAL::SetMinLineWidth( 1.0f )` in
//! common/gal/graphics_abstraction_layer.cpp, `u_minLinePixelWidth` in its vertex shader), and
//! a stroke of zero width one pixel wide. A mesh is in board units and can't know the pixel,
//! so each stroke vertex also records its offset from the stroke's centre line, and the vertex
//! shader pushes a vertex out to half a pixel from the centre when its offset is shorter.
//! Fills have no offset and keep their size. A width of zero strokes at one nanometre, which
//! the shader widens.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use lyon_tessellation::geom::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};

use lf_geom::ki_round;
use lf_geom::shape_polygon::get_arc_to_segment_count;

/// A point in board units, as `f64`.
pub use lf_geom::flatten::{ArcGeom, Point};

/// Triangles in board units: vertex positions and the indices of each triangle's corners.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<[f32; 2]>,
    /// For each vertex, its offset from the centre line of the stroke it belongs to, packed
    /// (see [`pack_offset`]); zero for a fill. The vertex shader widens strokes thinner than a
    /// pixel with it. A scene layer of fills alone keeps none; otherwise there is one per
    /// vertex. Each drawing call pushes one per vertex it adds.
    pub offsets: Vec<Offset>,
    pub indices: Vec<u32>,
    /// How many polygon fills the tessellator refused, which draw nothing.
    pub dropped_polygons: u32,
}

/// A stroke vertex's offset from its centre line: two half-precision floats in micrometres
/// (the shader's `Float16x2`), 4 bytes where two `f32`s would take 8.
pub type Offset = [u16; 2];

/// A fill vertex's offset: none.
pub const NO_OFFSET: Offset = [0, 0];

/// Board units in a packed offset's unit: a micrometre, so a hairline's half nanometre and a
/// 65 mm half width both fit a half float.
pub const OFFSET_UNIT: f64 = 1_000.0;

/// The longest offset packed, in packed units: beyond it a stroke is wider than any pixel and
/// needs no widening, so it packs as [`NO_OFFSET`].
const MAX_PACKED_REACH: f64 = 60_000.0;

/// Packs an offset in board units.
pub fn pack_offset(off: (f64, f64)) -> Offset {
    let (x, y) = (off.0 / OFFSET_UNIT, off.1 / OFFSET_UNIT);
    let reach = x.hypot(y);
    if reach.is_nan() || reach >= MAX_PACKED_REACH {
        return NO_OFFSET;
    }
    [
        half::f16::from_f64(x).to_bits(),
        half::f16::from_f64(y).to_bits(),
    ]
}

/// A packed offset in board units.
pub fn unpack_offset(o: Offset) -> (f64, f64) {
    (
        half::f16::from_bits(o[0]).to_f64() * OFFSET_UNIT,
        half::f16::from_bits(o[1]).to_f64() * OFFSET_UNIT,
    )
}

/// A finite number above zero.
fn positive(v: f64) -> bool {
    v > 0.0 && v.is_finite()
}

/// The width a zero-width stroke is drawn at: one nanometre, `m_outlineWidth`, which the
/// shader widens to a pixel as the GAL draws a line of no width.
pub const HAIRLINE_WIDTH: f64 = 1.0;

/// The width a stroke of `width` is drawn at: itself, or [`HAIRLINE_WIDTH`] for zero; `None`
/// for a negative or non-finite width, which draws nothing.
fn stroke_width(width: f64) -> Option<f64> {
    if positive(width) {
        Some(width)
    } else if width == 0.0 {
        Some(HAIRLINE_WIDTH)
    } else {
        None
    }
}

fn finite(p: Point) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

/// How many straight pieces a full circle of `radius` gets: KiCad's count at `max_error`,
/// rounded up to a multiple of four.
fn circle_segments(radius: f64, max_error: i32) -> usize {
    let n = get_arc_to_segment_count(ki_round(radius), max_error, 360.0).max(8);
    (n as usize).div_ceil(4) * 4
}

/// A shared table of unit-circle points.
type UnitCircle = Rc<Vec<(f64, f64)>>;

thread_local! {
    /// `(cos, sin)` of `k / n` of a turn, by `n`, so circles and caps do no trigonometry.
    static UNIT_CIRCLES: RefCell<HashMap<usize, UnitCircle>> = RefCell::new(HashMap::new());
}

/// The unit circle cut into `n` pieces: point `k` is at angle `TAU * k / n`.
fn unit_circle(n: usize) -> UnitCircle {
    UNIT_CIRCLES.with(|cache| {
        cache
            .borrow_mut()
            .entry(n)
            .or_insert_with(|| {
                Rc::new(
                    (0..n)
                        .map(|k| {
                            let t = std::f64::consts::TAU * k as f64 / n as f64;
                            (t.cos(), t.sin())
                        })
                        .collect(),
                )
            })
            .clone()
    })
}

/// The turn of a text stroke's joins past which a stroke is cut in two and the corner is
/// rounded by the two end caps (`cos 45 degrees`).
const MITER_LIMIT_COS: f64 = std::f64::consts::FRAC_1_SQRT_2;

impl Mesh {
    /// The bounds of the vertices that triangles use, as `[x_min, y_min, x_max, y_max]`.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        bounds_of(&self.vertices, &self.indices)
    }

    /// The total area of the triangles, in square board units.
    pub fn area(&self) -> f64 {
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = |i: u32| {
                    let v = self.vertices[i as usize];
                    (f64::from(v[0]), f64::from(v[1]))
                };
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                ((b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1)).abs() / 2.0
            })
            .sum()
    }

    fn push_vertex(&mut self, p: Point) -> u32 {
        let index = self.vertices.len() as u32;
        self.vertices.push([p.0 as f32, p.1 as f32]);
        self.offsets.push(NO_OFFSET);
        index
    }

    /// A stroke vertex `off` from the point `centre` on the stroke's centre line.
    fn push_offset(&mut self, centre: Point, off: (f64, f64)) -> u32 {
        let index = self.vertices.len() as u32;
        self.vertices
            .push([(centre.0 + off.0) as f32, (centre.1 + off.1) as f32]);
        self.offsets.push(pack_offset(off));
        index
    }

    /// A stroke's round dot of radius `r` at `centre`: a filled circle whose rim is stroke.
    fn add_dot(&mut self, centre: Point, r: f64, max_error: i32) {
        let n = circle_segments(r, max_error);
        let unit = unit_circle(n);
        let first = self.vertices.len() as u32;
        for &(c, s) in unit.iter() {
            self.push_offset(centre, (r * c, r * s));
        }
        for k in 1..n as u32 - 1 {
            self.indices.extend([first, first + k, first + k + 1]);
        }
    }

    /// A circle stroked along `radius` with a pen of `width`, as `DrawCircle` strokes one. A
    /// pen at least as wide as the circle fills it.
    pub fn add_stroke_ring(&mut self, center: Point, radius: f64, width: f64, max_error: i32) {
        let Some(width) = stroke_width(width) else {
            return;
        };
        if !finite(center) || !radius.is_finite() || radius < 0.0 {
            return;
        }
        let hw = width / 2.0;
        if radius - hw <= 0.0 {
            self.add_dot(center, radius + hw, max_error);
            return;
        }
        let n = circle_segments(radius + hw, max_error);
        let base = self.vertices.len() as u32;
        let unit = unit_circle(n);
        for &(c, s) in unit.iter() {
            let on = (center.0 + radius * c, center.1 + radius * s);
            self.push_offset(on, (hw * c, hw * s));
            self.push_offset(on, (-hw * c, -hw * s));
        }
        let n = n as u32;
        for k in 0..n {
            let (o0, i0) = (base + 2 * k, base + 2 * k + 1);
            let next = (k + 1) % n;
            let (o1, i1) = (base + 2 * next, base + 2 * next + 1);
            self.indices.extend([o0, o1, i0, i0, o1, i1]);
        }
    }

    /// A convex polygon, as a fan from its first vertex. Fewer than three points, or a point
    /// that isn't finite, draws nothing.
    pub fn add_convex(&mut self, points: &[Point]) {
        if points.len() < 3 || !points.iter().all(|p| finite(*p)) {
            return;
        }
        let first = self.push_vertex(points[0]);
        for p in &points[1..] {
            self.push_vertex(*p);
        }
        for k in 1..points.len() as u32 - 1 {
            self.indices.extend([first, first + k, first + k + 1]);
        }
    }

    /// A filled circle.
    pub fn add_circle(&mut self, center: Point, radius: f64, max_error: i32) {
        if !positive(radius) || !finite(center) {
            return;
        }
        let n = circle_segments(radius, max_error);
        let unit = unit_circle(n);
        let first = self.vertices.len() as u32;
        for &(c, s) in unit.iter() {
            self.push_vertex((center.0 + radius * c, center.1 + radius * s));
        }
        for k in 1..n as u32 - 1 {
            self.indices.extend([first, first + k, first + k + 1]);
        }
    }

    /// A ring between two radii; an inner radius of zero or less is a filled circle.
    pub fn add_ring(&mut self, center: Point, inner: f64, outer: f64, max_error: i32) {
        if !positive(outer) || !finite(center) {
            return;
        }
        if !positive(inner) {
            self.add_circle(center, outer, max_error);
            return;
        }
        if inner >= outer {
            return;
        }
        let n = circle_segments(outer, max_error);
        let base = self.vertices.len() as u32;
        let unit = unit_circle(n);
        for &(c, s) in unit.iter() {
            self.push_vertex((center.0 + outer * c, center.1 + outer * s));
            self.push_vertex((center.0 + inner * c, center.1 + inner * s));
        }
        let n = n as u32;
        for k in 0..n {
            let (o0, i0) = (base + 2 * k, base + 2 * k + 1);
            let next = (k + 1) % n;
            let (o1, i1) = (base + 2 * next, base + 2 * next + 1);
            self.indices.extend([o0, o1, i0, i0, o1, i1]);
        }
    }

    /// A segment of `width` with round caps, as `DrawSegment` and `DrawTrack` draw it. A
    /// zero-length segment is a dot; a width of zero is a hairline, and a negative one draws
    /// nothing.
    pub fn add_segment(&mut self, a: Point, b: Point, width: f64, max_error: i32) {
        let Some(width) = stroke_width(width) else {
            return;
        };
        if !finite(a) || !finite(b) {
            return;
        }
        let r = width / 2.0;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len == 0.0 {
            self.add_dot(a, r, max_error);
            return;
        }
        let u = (dx / len, dy / len);
        let n = (-u.1, u.0);
        let half = circle_segments(r, max_error) / 2;
        let count = 2 * half;
        let unit = unit_circle(count);
        let first = self.vertices.len() as u32;
        // The cap at `b` runs from -90 to +90 degrees about the direction; the cap at `a` from
        // +90 to +270. Both include their tip. The table's points are `360 / count` apart.
        for (c, start) in [(b, 3 * count / 4), (a, count / 4)] {
            for k in 0..=half {
                let (ct, st) = unit[(start + k) % count];
                self.push_offset(c, (r * (ct * u.0 + st * n.0), r * (ct * u.1 + st * n.1)));
            }
        }
        for k in 1..(2 * half + 1) as u32 {
            self.indices.extend([first, first + k, first + k + 1]);
        }
    }

    /// One glyph stroke of text: a strip along the points with joins shared between pieces and
    /// a round cap at each end. A turn sharper than 45 degrees cuts the stroke in two there, and
    /// the two caps round the corner. A single point is a dot, a width of zero a hairline, and
    /// a negative width draws nothing. `max_error` sets the cap's roughness, so a caller can pass a coarse one.
    pub fn add_stroke(&mut self, points: &[Point], width: f64, max_error: i32) {
        self.add_capped_stroke(points, width, Some(max_error));
    }

    /// [`Mesh::add_stroke`] with square caps: each end runs on by half the width, which costs
    /// no vertices of its own. For small text drawn in bulk, where a round cap is a pixel or
    /// less across; a single point is a square.
    pub fn add_square_stroke(&mut self, points: &[Point], width: f64) {
        self.add_capped_stroke(points, width, None);
    }

    /// A stroke with round caps cut at `round` maximum error, or square caps for `None`.
    fn add_capped_stroke(&mut self, points: &[Point], width: f64, round: Option<i32>) {
        let Some(width) = stroke_width(width) else {
            return;
        };
        let mut pts: Vec<Point> = Vec::with_capacity(points.len());
        for &p in points {
            if finite(p) && pts.last() != Some(&p) {
                pts.push(p);
            }
        }
        match (pts.len(), round) {
            (0, _) => return,
            (1, Some(max_error)) => return self.add_dot(pts[0], width / 2.0, max_error),
            (1, None) => {
                let (c, r) = (pts[0], width / 2.0);
                let first = self.vertices.len() as u32;
                for off in [(-r, -r), (r, -r), (r, r), (-r, r)] {
                    self.push_offset(c, off);
                }
                self.indices
                    .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
                return;
            }
            _ => {}
        }
        let dir = |a: Point, b: Point| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.hypot(dy);
            (dx / len, dy / len)
        };
        let length = |a: Point, b: Point| (b.0 - a.0).hypot(b.1 - a.1);
        let r = width / 2.0;
        let mut start = 0;
        for i in 1..pts.len() - 1 {
            let (u0, u1) = (dir(pts[i - 1], pts[i]), dir(pts[i], pts[i + 1]));
            let cos = u0.0 * u1.0 + u0.1 * u1.1;
            // The miter reaches `r * tan( turn / 2 )` along each segment; past the shorter
            // neighbour it would fold back across the stroke.
            let reach = r * (u0.0 * u1.1 - u0.1 * u1.0).abs() / (1.0 + cos);
            let short = reach > length(pts[i - 1], pts[i]).min(length(pts[i], pts[i + 1]));
            if cos < MITER_LIMIT_COS || short {
                self.add_stroke_piece(&pts[start..=i], width, round);
                start = i;
            }
        }
        self.add_stroke_piece(&pts[start..], width, round);
    }

    /// A piece of at least two points whose turns are all gentle, with round caps cut at
    /// `round` maximum error or square ones.
    fn add_stroke_piece(&mut self, pts: &[Point], width: f64, round: Option<i32>) {
        let r = width / 2.0;
        let k = pts.len();
        let dir = |a: Point, b: Point| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.hypot(dy);
            (dx / len, dy / len)
        };
        let base = self.vertices.len() as u32;
        let mut prev = dir(pts[0], pts[1]);
        let (first_u, mut last_u) = (prev, prev);
        // Square caps move the end points out by half the width.
        let end_u = dir(pts[k - 2], pts[k - 1]);
        for (i, &p) in pts.iter().enumerate() {
            // Square caps run on along the stroke, which is offset from the end point too.
            let run = match (round, i) {
                (None, 0) => (-first_u.0 * r, -first_u.1 * r),
                (None, i) if i == k - 1 => (end_u.0 * r, end_u.1 * r),
                _ => (0.0, 0.0),
            };
            // The offset to the left edge: the segment's normal, or at a join the miter.
            let off = if i == 0 {
                (-prev.1 * r, prev.0 * r)
            } else if i == k - 1 {
                (-last_u.1 * r, last_u.0 * r)
            } else {
                let next = dir(p, pts[i + 1]);
                let (n0, n1) = ((-prev.1, prev.0), (-next.1, next.0));
                let scale = r / (1.0 + n0.0 * n1.0 + n0.1 * n1.1);
                last_u = next;
                prev = next;
                ((n0.0 + n1.0) * scale, (n0.1 + n1.1) * scale)
            };
            self.push_offset(p, (run.0 + off.0, run.1 + off.1));
            self.push_offset(p, (run.0 - off.0, run.1 - off.1));
        }
        for i in 0..k as u32 - 1 {
            let (l0, r0, l1, r1) = (
                base + 2 * i,
                base + 2 * i + 1,
                base + 2 * i + 2,
                base + 2 * i + 3,
            );
            self.indices.extend([l0, r0, l1, r0, r1, l1]);
        }
        let Some(max_error) = round else {
            return;
        };
        // Round caps: the end cap turns from the right edge through the tip to the left one,
        // the start cap from the left edge through the tail to the right one.
        let count = (circle_segments(r, max_error) / 2) * 2;
        let half = count / 2;
        let unit = unit_circle(count);
        let rim =
            |this: &mut Mesh, c: Point, u: (f64, f64), from: usize, polygon: &mut Vec<u32>| {
                for j in 1..half {
                    let (ct, st) = unit[(from + j) % count];
                    let index =
                        this.push_offset(c, (r * (ct * u.0 - st * u.1), r * (ct * u.1 + st * u.0)));
                    polygon.push(index);
                }
            };
        let mut polygon = Vec::with_capacity(half + 1);
        polygon.push(base + 2 * (k as u32 - 1) + 1);
        rim(self, pts[k - 1], last_u, 3 * count / 4, &mut polygon);
        polygon.push(base + 2 * (k as u32 - 1));
        self.fan(&polygon);
        polygon.clear();
        polygon.push(base);
        rim(self, pts[0], first_u, count / 4, &mut polygon);
        polygon.push(base + 1);
        self.fan(&polygon);
    }

    /// Triangles from the first of `polygon`'s indices to each edge of the rest.
    fn fan(&mut self, polygon: &[u32]) {
        for w in polygon[1..].windows(2) {
            self.indices.extend([polygon[0], w[0], w[1]]);
        }
    }

    /// Each segment of a polyline with round caps, as `DrawSegmentChain` draws it. A closed
    /// polyline also joins its last point to its first.
    pub fn add_polyline(&mut self, points: &[Point], closed: bool, width: f64, max_error: i32) {
        match points {
            [] => {}
            [p] => self.add_segment(*p, *p, width, max_error),
            _ => {
                for w in points.windows(2) {
                    self.add_segment(w[0], w[1], width, max_error);
                }
                if closed && points.len() > 2 {
                    self.add_segment(points[points.len() - 1], points[0], width, max_error);
                }
            }
        }
    }

    /// A thick arc with round caps, as `DrawArcSegment` draws it. `start` and `sweep` are in
    /// radians, measured as `atan2` measures them in board coordinates.
    pub fn add_arc(&mut self, arc: &ArcGeom, width: f64, max_error: i32) {
        let Some(width) = stroke_width(width) else {
            return;
        };
        if !finite(arc.center) || !arc.radius.is_finite() {
            return;
        }
        let hw = width / 2.0;
        let outer = arc.radius + hw;
        let inner = (arc.radius - hw).max(0.0);
        let segs = get_arc_to_segment_count(ki_round(outer), max_error, arc.sweep.to_degrees())
            .max(2) as usize;
        let base = self.vertices.len() as u32;
        for k in 0..=segs {
            let t = arc.start + arc.sweep * k as f64 / segs as f64;
            let (c, s) = (t.cos(), t.sin());
            let on = (arc.center.0 + arc.radius * c, arc.center.1 + arc.radius * s);
            let (o, i) = (outer - arc.radius, inner - arc.radius);
            self.push_offset(on, (o * c, o * s));
            self.push_offset(on, (i * c, i * s));
        }
        for k in 0..segs as u32 {
            let (o0, i0, o1, i1) = (
                base + 2 * k,
                base + 2 * k + 1,
                base + 2 * k + 2,
                base + 2 * k + 3,
            );
            self.indices.extend([o0, o1, i0, i0, o1, i1]);
        }
        // Half-disc caps, as `add_segment` draws: the ring already covers the rest of each
        // end's disc. The tangent runs the way the arc turns, and each cap faces away from it.
        let turn = if arc.sweep < 0.0 { -1.0 } else { 1.0 };
        let tangent = |t: f64| (-turn * t.sin(), turn * t.cos());
        let end = arc.start + arc.sweep;
        let forward = tangent(end);
        let backward = tangent(arc.start);
        self.add_half_cap(arc.point_at(1.0), forward, hw, max_error);
        self.add_half_cap(arc.point_at(0.0), (-backward.0, -backward.1), hw, max_error);
    }

    /// The half of a disc on the `facing` (unit) side of the line through `c` across it.
    fn add_half_cap(&mut self, c: Point, facing: (f64, f64), r: f64, max_error: i32) {
        if !positive(r) {
            return;
        }
        let n = (-facing.1, facing.0);
        let half = circle_segments(r, max_error) / 2;
        let count = 2 * half;
        let unit = unit_circle(count);
        let first = self.vertices.len() as u32;
        // From -90 to +90 degrees about `facing`, tip included.
        for k in 0..=half {
            let (ct, st) = unit[(3 * count / 4 + k) % count];
            self.push_offset(
                c,
                (
                    r * (ct * facing.0 + st * n.0),
                    r * (ct * facing.1 + st * n.1),
                ),
            );
        }
        for k in 1..half as u32 {
            self.indices.extend([first, first + k, first + k + 1]);
        }
    }

    /// A line of `width` with square ends at its points, as `DrawLine` draws it. A line of no
    /// length, or a negative width, draws nothing; a width of zero is a hairline.
    pub fn add_line(&mut self, a: Point, b: Point, width: f64) {
        let Some(width) = stroke_width(width) else {
            return;
        };
        if !finite(a) || !finite(b) {
            return;
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len == 0.0 {
            return;
        }
        let r = width / 2.0;
        let n = (-dy / len * r, dx / len * r);
        let first = self.vertices.len() as u32;
        self.push_offset(a, n);
        self.push_offset(b, n);
        self.push_offset(b, (-n.0, -n.1));
        self.push_offset(a, (-n.0, -n.1));
        self.indices
            .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }

    /// `outer`, a convex ring, filled with the union of `cuts` taken out of it, however the
    /// cuts overlap each other: a knockout. A cut with a hole in it (an outline glyph's `o`)
    /// lists the hole as a ring of its own in `keeps`, which keeps the fill inside it.
    ///
    /// The union of the cuts is tessellated non-zero (cuts wound one way, kept holes the
    /// other), its triangles are clipped to `outer`, and `outer` is filled even-odd with those
    /// disjoint pieces as holes. A fill the tessellator refuses draws nothing and counts in
    /// `dropped_polygons`.
    pub fn add_knockout(&mut self, outer: &[Point], cuts: &[Vec<Point>], keeps: &[Vec<Point>]) {
        if outer.len() < 3 || !outer.iter().all(|p| finite(*p)) {
            return;
        }
        let oriented = |ring: &[Point], sign: f64| -> Vec<Point> {
            let mut ring = ring.to_vec();
            if signed_area(&ring) * sign < 0.0 {
                ring.reverse();
            }
            ring
        };
        let mut union: Vec<Vec<Point>> = cuts.iter().map(|c| oriented(c, 1.0)).collect();
        union.extend(keeps.iter().map(|c| oriented(c, -1.0)));
        let mut contours = vec![outer.to_vec()];
        if !cuts.is_empty() {
            let Some((points, indices)) = tessellate(&union, FillRule::NonZero) else {
                self.dropped_polygons += 1;
                return;
            };
            let outer = oriented(outer, 1.0);
            for t in indices.as_chunks::<3>().0 {
                let triangle = t.map(|i| points[i as usize]).to_vec();
                let piece = clip_to_convex(&triangle, &outer);
                if piece.len() >= 3 && signed_area(&piece).abs() > 0.0 {
                    contours.push(piece);
                }
            }
        }
        self.add_polygons(&contours);
    }

    /// Polygons with holes, filled even-odd. Contours of fewer than three points are dropped.
    /// A fill the tessellator refuses draws nothing and counts in `dropped_polygons`.
    pub fn add_polygons(&mut self, contours: &[Vec<Point>]) {
        let contours: Vec<Vec<Point>> = contours
            .iter()
            .filter(|c| c.len() >= 3 && c.iter().all(|p| finite(*p)))
            .cloned()
            .collect();
        if contours.is_empty() {
            return;
        }
        let Some((points, indices)) = tessellate(&contours, FillRule::EvenOdd) else {
            self.dropped_polygons += 1;
            return;
        };
        let base = self.vertices.len() as u32;
        self.vertices
            .extend(points.iter().map(|p| [p.0 as f32, p.1 as f32]));
        self.offsets
            .extend(std::iter::repeat_n(NO_OFFSET, points.len()));
        self.indices.extend(indices.iter().map(|i| base + *i));
    }
}

/// Fills `contours` with `lyon` by `rule`: the vertices in board units and three indices per
/// triangle, or `None` when the tessellator refuses them. Contours of fewer than three finite
/// points are dropped.
fn tessellate(contours: &[Vec<Point>], rule: FillRule) -> Option<(Vec<Point>, Vec<u32>)> {
    let contours: Vec<&Vec<Point>> = contours
        .iter()
        .filter(|c| c.len() >= 3 && c.iter().all(|p| finite(*p)))
        .collect();
    if contours.is_empty() {
        return Some((Vec::new(), Vec::new()));
    }
    // Tessellate in millimetres from the polygons' corner, where `f32` keeps its precision.
    let (mut x0, mut y0) = (f64::INFINITY, f64::INFINITY);
    for p in contours.iter().flat_map(|c| c.iter()) {
        x0 = x0.min(p.0);
        y0 = y0.min(p.1);
    }
    const SCALE: f64 = 1e-6;
    let to = |p: &Point| point(((p.0 - x0) * SCALE) as f32, ((p.1 - y0) * SCALE) as f32);
    // A span too wide for `f32` can't be tessellated (and `lyon` panics on it).
    if contours
        .iter()
        .flat_map(|c| c.iter())
        .any(|p| !to(p).to_array().iter().all(|v| v.is_finite()))
    {
        return None;
    }
    let mut builder = Path::builder();
    for contour in &contours {
        builder.begin(to(&contour[0]));
        for p in &contour[1..] {
            builder.line_to(to(p));
        }
        builder.end(true);
    }
    let path = builder.build();
    let mut buffers: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
    let options = FillOptions::tolerance(1e-4).with_fill_rule(rule);
    FillTessellator::new()
        .tessellate_path(
            &path,
            &options,
            &mut BuffersBuilder::new(&mut buffers, |v: FillVertex| v.position().to_array()),
        )
        .ok()?;
    let points = buffers
        .vertices
        .iter()
        .map(|v| (f64::from(v[0]) / SCALE + x0, f64::from(v[1]) / SCALE + y0))
        .collect();
    Some((points, buffers.indices))
}

/// Twice the signed area of a ring, by the shoelace formula, in board coordinates (Y down).
fn signed_area(ring: &[Point]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum()
}

/// The part of `subject` inside `clip`, a convex ring of positive `signed_area`: one pass of
/// Sutherland-Hodgman per edge of `clip`.
fn clip_to_convex(subject: &[Point], clip: &[Point]) -> Vec<Point> {
    let mut out = subject.to_vec();
    for i in 0..clip.len() {
        if out.is_empty() {
            break;
        }
        let (a, b) = (clip[i], clip[(i + 1) % clip.len()]);
        // Positive on the inside of a ring wound the positive way.
        let side = |p: Point| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        let input = std::mem::take(&mut out);
        for j in 0..input.len() {
            let (p, q) = (input[j], input[(j + 1) % input.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                let t = sp / (sp - sq);
                out.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
            }
        }
    }
    out
}

/// The bounds of the vertices the triangles of `indices` use. A degenerate triangle (all three
/// corners the same vertex, which is how a removed item's triangles are blanked) counts for
/// nothing.
pub(crate) fn bounds_of(vertices: &[[f32; 2]], indices: &[u32]) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    let mut take = |i: u32| {
        let Some(v) = vertices.get(i as usize) else {
            return;
        };
        let (x, y) = (f64::from(v[0]), f64::from(v[1]));
        b = Some(match b {
            None => [x, y, x, y],
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        });
    };
    let (triangles, rest) = indices.as_chunks::<3>();
    for t in triangles {
        if t[0] != t[1] || t[1] != t[2] {
            t.iter().for_each(|&i| take(i));
        }
    }
    rest.iter().for_each(|&i| take(i));
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dot_is_a_circle() {
        let mut m = Mesh::default();
        m.add_segment((5.0, 5.0), (5.0, 5.0), 2.0, 1);
        assert_eq!(m.bounds(), Some([4.0, 4.0, 6.0, 6.0]));
    }

    #[test]
    fn a_line_ends_square() {
        let mut m = Mesh::default();
        m.add_line((0.0, 0.0), (10.0, 0.0), 2.0);
        assert_eq!(m.bounds(), Some([0.0, -1.0, 10.0, 1.0]));
        assert!((m.area() - 20.0).abs() < 1e-9);
        let mut none = Mesh::default();
        none.add_line((1.0, 1.0), (1.0, 1.0), 2.0);
        assert!(none.indices.is_empty());
    }

    /// A square-capped stroke runs on by half its width at each end and adds no cap vertices;
    /// a turn joins with a miter, and a lone point is a square.
    #[test]
    fn a_square_stroke_has_no_cap_vertices() {
        let mut m = Mesh::default();
        m.add_square_stroke(&[(0.0, 0.0), (10.0, 0.0)], 2.0);
        assert_eq!(m.vertices.len(), 4);
        assert_eq!(m.bounds(), Some([-1.0, -1.0, 11.0, 1.0]));
        assert!((m.area() - 24.0).abs() < 1e-6);
        let mut bent = Mesh::default();
        bent.add_square_stroke(&[(0.0, 0.0), (10.0, 0.0), (20.0, 2.0)], 2.0);
        assert_eq!(bent.vertices.len(), 6);
        let mut round = Mesh::default();
        round.add_stroke(&[(0.0, 0.0), (10.0, 0.0), (20.0, 2.0)], 2.0, 1);
        assert!(round.vertices.len() > 6);
        let mut dot = Mesh::default();
        dot.add_square_stroke(&[(5.0, 5.0)], 2.0);
        assert_eq!(dot.bounds(), Some([4.0, 4.0, 6.0, 6.0]));
    }

    /// Overlapping cuts take out their union once, whichever way the rings wind, and a kept
    /// hole inside a cut fills again.
    #[test]
    fn a_knockout_takes_out_overlapping_cuts_once() {
        let square =
            |x0: f64, y0: f64, s: f64| vec![(x0, y0), (x0 + s, y0), (x0 + s, y0 + s), (x0, y0 + s)];
        let mut m = Mesh::default();
        let mut reversed = square(10.0, 10.0, 20.0);
        reversed.reverse();
        m.add_knockout(
            &square(0.0, 0.0, 100.0),
            &[square(10.0, 10.0, 20.0), reversed, square(20.0, 20.0, 20.0)],
            &[],
        );
        // 10 000 less the two cuts' union: 400 + 400 - 100.
        assert!((m.area() - 9_300.0).abs() < 1e-6, "{}", m.area());
        let mut kept = Mesh::default();
        kept.add_knockout(
            &square(0.0, 0.0, 100.0),
            &[square(10.0, 10.0, 20.0)],
            &[square(15.0, 15.0, 10.0)],
        );
        assert!((kept.area() - 9_700.0).abs() < 1e-6, "{}", kept.area());
    }

    #[test]
    fn a_ring_leaves_its_hole_empty() {
        let mut m = Mesh::default();
        m.add_ring((0.0, 0.0), 1_000.0, 2_000.0, 1);
        let ring = std::f64::consts::PI * (4e6 - 1e6);
        assert!((m.area() - ring).abs() / ring < 1e-3);
    }

    #[test]
    fn arcs_run_through_their_middle_point() {
        let arc = ArcGeom::through((1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)).unwrap();
        assert!((arc.sweep - std::f64::consts::PI).abs() < 1e-12);
        let other = ArcGeom::through((1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)).unwrap();
        assert!((other.sweep + std::f64::consts::PI).abs() < 1e-12);
        assert!(ArcGeom::through((0.0, 0.0), (1.0, 0.0), (2.0, 0.0)).is_none());
        assert!(ArcGeom::through((1.0, 1.0), (1.0, 1.0), (1.0, 1.0)).is_none());
    }

    /// Every stroke vertex leads back to the centre line by its offset, half the pen away;
    /// fills have no offset.
    #[test]
    fn stroke_offsets_lead_back_to_the_centre_line() {
        let mut m = Mesh::default();
        m.add_segment((0.0, 0.0), (1_000.0, 0.0), 200.0, 1);
        m.add_line((0.0, 500.0), (1_000.0, 500.0), 200.0);
        m.add_stroke(&[(0.0, 900.0), (1_000.0, 900.0)], 200.0, 1);
        let arc = ArcGeom::through((0.0, 3_000.0), (1_000.0, 2_000.0), (2_000.0, 3_000.0)).unwrap();
        m.add_arc(&arc, 200.0, 1);
        m.add_stroke_ring((5_000.0, 0.0), 1_000.0, 200.0, 1);
        assert_eq!(m.offsets.len(), m.vertices.len());
        for (v, o) in m.vertices.iter().zip(&m.offsets) {
            let o = unpack_offset(*o);
            let reach = o.0.hypot(o.1);
            // A half float keeps 11 bits: a tenth of a nanometre on 100 nm.
            assert!(
                (reach - 100.0).abs() < 0.1 || (reach - 100.0 * 2f64.sqrt()).abs() < 0.1,
                "{v:?} {o:?}"
            );
            let c = (f64::from(v[0]) - o.0, f64::from(v[1]) - o.1);
            let on_line = [0.0, 500.0, 900.0].iter().any(|y| (c.1 - y).abs() < 0.1)
                || ((c.0 - 1_000.0).hypot(c.1 - 3_000.0) - 1_000.0).abs() < 0.5
                || ((c.0 - 5_000.0).hypot(c.1) - 1_000.0).abs() < 0.5;
            assert!(on_line, "{c:?} off every centre line");
        }
        let mut fill = Mesh::default();
        fill.add_circle((0.0, 0.0), 100.0, 1);
        fill.add_polygons(&[vec![(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)]]);
        assert_eq!(fill.offsets.len(), fill.vertices.len());
        assert!(fill.offsets.iter().all(|o| *o == NO_OFFSET));
    }

    /// Offsets pack into half floats of micrometres: a hairline's half nanometre and a wide
    /// stroke's millimetres both survive to a part in a thousand, and a reach no pixel could
    /// need packs as none.
    #[test]
    fn offsets_pack_into_half_floats() {
        for off in [(0.5, 0.0), (0.0, -0.5), (300.0, -400.0), (-2.5e7, 1e6)] {
            let back = unpack_offset(pack_offset(off));
            let reach = off.0.hypot(off.1);
            assert!(
                (back.0 - off.0).abs() <= reach * 1e-3 && (back.1 - off.1).abs() <= reach * 1e-3,
                "{off:?} -> {back:?}"
            );
        }
        assert_eq!(pack_offset((7e7, 0.0)), NO_OFFSET);
        assert_eq!(pack_offset((f64::NAN, 0.0)), NO_OFFSET);
    }

    #[test]
    fn bad_input_draws_nothing() {
        let mut m = Mesh::default();
        m.add_convex(&[(0.0, 0.0), (f64::NAN, 1.0), (1.0, 1.0)]);
        m.add_polygons(&[vec![(0.0, 0.0), (1.0, 1.0)]]);
        m.add_segment((0.0, 0.0), (1.0, 0.0), -1.0, 1);
        m.add_circle((0.0, 0.0), -1.0, 1);
        m.add_stroke_ring((0.0, 0.0), 1.0, f64::NAN, 1);
        assert!(m.indices.is_empty());
        assert_eq!(m.offsets.len(), m.vertices.len());
    }

    /// The signed areas of a mesh's triangles.
    fn signed_areas(m: &Mesh) -> Vec<f64> {
        m.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = |i: u32| {
                    let v = m.vertices[i as usize];
                    (f64::from(v[0]), f64::from(v[1]))
                };
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                ((b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1)) / 2.0
            })
            .collect()
    }

    #[test]
    fn a_stroke_is_as_wide_as_its_pen() {
        let mut m = Mesh::default();
        m.add_stroke(&[(0.0, 0.0), (1_000.0, 0.0)], 200.0, 1);
        assert_eq!(m.bounds(), Some([-100.0, -100.0, 1_100.0, 100.0]));
        // A gentle bend keeps the pen's width on both sides of the join.
        let mut m = Mesh::default();
        m.add_stroke(&[(0.0, 0.0), (1_000.0, 0.0), (2_000.0, 100.0)], 200.0, 1);
        let [x0, y0, x1, y1] = m.bounds().unwrap();
        assert!(x0 >= -100.0 && x1 <= 2_100.0, "x {x0}..{x1}");
        assert!(y0 >= -100.0 && y1 <= 200.0, "y {y0}..{y1}");
        // A single point is a dot; a pen of no width is a one-nanometre hairline, and a
        // negative one draws nothing.
        let mut dot = Mesh::default();
        dot.add_stroke(&[(5.0, 5.0), (5.0, 5.0)], 2.0, 1);
        assert_eq!(dot.bounds(), Some([4.0, 4.0, 6.0, 6.0]));
        let mut hair = Mesh::default();
        hair.add_stroke(&[(0.0, 0.0), (1_000.0, 0.0)], 0.0, 1);
        assert_eq!(hair.bounds(), Some([-0.5, -0.5, 1_000.5, 0.5]));
        let mut none = Mesh::default();
        none.add_stroke(&[(0.0, 0.0), (1.0, 0.0)], -1.0, 1);
        assert!(none.indices.is_empty());
    }

    #[test]
    fn a_turn_past_forty_five_degrees_splits_the_stroke_into_capped_pieces() {
        let (a, b, c) = ((0.0, 0.0), (1_000.0, 0.0), (1_000.0, 1_000.0));
        let mut sharp = Mesh::default();
        sharp.add_stroke(&[a, b, c], 200.0, 1);
        let mut apart = Mesh::default();
        apart.add_stroke(&[a, b], 200.0, 1);
        apart.add_stroke(&[b, c], 200.0, 1);
        assert_eq!(sharp, apart);
        // A bend of 30 degrees stays one strip with a shared join, which has fewer vertices.
        let (b, c) = ((1_000.0, 0.0), (1_866.0, 500.0));
        let mut gentle = Mesh::default();
        gentle.add_stroke(&[a, b, c], 200.0, 1);
        let mut apart = Mesh::default();
        apart.add_stroke(&[a, b], 200.0, 1);
        apart.add_stroke(&[b, c], 200.0, 1);
        assert!(gentle.vertices.len() < apart.vertices.len());
    }

    #[test]
    fn a_zig_zag_of_tiny_segments_keeps_its_triangles_facing_one_way() {
        let zig: Vec<Point> = (0..40)
            .map(|k| (f64::from(k), if k % 2 == 0 { 0.0 } else { 0.3 }))
            .collect();
        let mut m = Mesh::default();
        m.add_stroke(&zig, 1_000.0, 1);
        let mut reference = Mesh::default();
        reference.add_stroke(&[(0.0, 0.0), (5_000.0, 0.0)], 1_000.0, 1);
        let facing = signed_areas(&reference)
            .into_iter()
            .find(|a| *a != 0.0)
            .unwrap()
            .signum();
        let flipped = signed_areas(&m)
            .into_iter()
            .filter(|a| a.signum() == -facing && *a != 0.0)
            .count();
        assert_eq!(flipped, 0, "triangles facing the wrong way");
        assert!(m.area() > 0.0);
    }

    #[test]
    fn an_arc_ends_in_half_discs() {
        let arc = ArcGeom {
            center: (0.0, 0.0),
            radius: 1_000_000.0,
            start: 0.0,
            sweep: std::f64::consts::PI,
        };
        let hw = 100_000.0;
        let mut m = Mesh::default();
        m.add_arc(&arc, 2.0 * hw, 1_000);
        // The ring's two rows of points and a half disc at each end, where full discs at both
        // ends would add two whole circles.
        let segs =
            get_arc_to_segment_count(ki_round(arc.radius + hw), 1_000, 180.0).max(2) as usize;
        let half = circle_segments(hw, 1_000) / 2;
        assert_eq!(m.vertices.len(), 2 * (segs + 1) + 2 * (half + 1));
        assert!(m.vertices.len() < 2 * (segs + 1) + 2 * circle_segments(hw, 1_000));
        // The caps reach as far as full discs would: the start's tip is `hw` below the axis.
        let mut full = m.clone();
        full.add_circle(arc.point_at(0.0), hw, 1_000);
        full.add_circle(arc.point_at(1.0), hw, 1_000);
        assert_eq!(m.bounds(), full.bounds());
        assert_eq!(m.bounds().unwrap()[1], -hw);
    }

    #[test]
    fn a_fill_too_wide_for_the_tessellator_is_counted_not_drawn() {
        let mut m = Mesh::default();
        m.add_polygons(&[vec![(0.0, 0.0), (1e300, 0.0), (1e300, 1e300)]]);
        assert!(m.indices.is_empty());
        assert_eq!(m.dropped_polygons, 1);
        m.add_polygons(&[vec![(0.0, 0.0), (1e6, 0.0), (1e6, 1e6), (0.0, 1e6)]]);
        assert_eq!(m.dropped_polygons, 1);
        assert!(!m.indices.is_empty());
    }
}
