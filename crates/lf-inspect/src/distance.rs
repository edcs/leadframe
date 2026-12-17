// Ported from KiCad: libs/kimath/src/geometry/shape_collide.cpp, libs/kimath/src/geometry/shape_segment.cpp, libs/kimath/src/geometry/shape_arc.cpp, libs/kimath/src/geometry/shape_line_chain.cpp (Collide, read as an exact minimum distance) @ 2608f6001b
// Deliberate differences: KiCad's `Collide` answers whether two shapes come within an integer clearance and reports the distance it found in whole nanometres; this computes the least distance itself, in `f64` nanometres, from closed forms for every pair of points, segments and arcs, so it is exact to well under a nanometre. A filled shape's inside is read even-odd over its rings, with an arc in a ring bounding it exactly (the ring of chords, toggled by each arc's circular segment). An arc's sweep is widened by `SWEEP_EPS` radians at each end, so curves that meet exactly at an arc's end give exactly 0.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exact distances between shapes: the curves a shape is drawn along (points, segments and
//! arcs, each with a pen width) and the area it fills. Hit testing reads a point's distance
//! to an arc from here, and measuring the gap between two items' shapes.

use std::f64::consts::TAU;

use lf_geom::ShapeLineChain;
use lf_geom::flatten::ArcGeom;

use crate::hit::{P, Prim, dist, f, inside_rings, segment_distance, segments_meet};
use crate::index::{Bbox, bbox_union};

/// How far past each end of its sweep an arc still counts, in radians: a ten-thousandth of a
/// nanometre on a ten-centimetre radius, so rounding never hides an arc's end.
const SWEEP_EPS: f64 = 1e-12;

/// A curve a shape is drawn along: a point, a straight segment, or an arc (a full circle
/// when its sweep is a whole turn) with its two ends.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Curve {
    Point(P),
    Segment(P, P),
    Arc { arc: ArcGeom, start: P, end: P },
}

/// The arc from `start` through `mid` to `end`: one arc, or, when the three points are in a
/// line (or the same), the straight run through them. Every arc hit testing and measuring
/// read is built here.
pub(crate) fn arc_curves(start: P, mid: P, end: P) -> Vec<Curve> {
    match ArcGeom::through(start, mid, end) {
        Some(arc) => vec![Curve::Arc { arc, start, end }],
        None if start == end => vec![Curve::Point(start)],
        None => vec![Curve::Segment(start, mid), Curve::Segment(mid, end)],
    }
}

/// A full circle.
pub(crate) fn circle(center: P, radius: f64) -> Curve {
    let start = (center.0 + radius, center.1);
    Curve::Arc {
        arc: ArcGeom {
            center,
            radius,
            start: 0.0,
            sweep: TAU,
        },
        start,
        end: start,
    }
}

/// A run of points as segments, closed back to the first when `closed`; one point is itself.
pub(crate) fn polyline(points: &[P], closed: bool) -> Vec<Curve> {
    match points {
        [] => Vec::new(),
        [only] => vec![Curve::Point(*only)],
        _ => {
            let mut out: Vec<Curve> = points
                .windows(2)
                .map(|w| Curve::Segment(w[0], w[1]))
                .collect();
            if closed && points.len() > 2 {
                out.push(Curve::Segment(points[points.len() - 1], points[0]));
            }
            out
        }
    }
}

/// A line chain's segments and arcs, each point placed through `place`, with its arcs kept
/// as arcs (as `lf_geom::flatten::chain_points` finds them, without flattening).
pub(crate) fn chain_curves(chain: &ShapeLineChain, place: &dyn Fn(P) -> P) -> Vec<Curve> {
    let pts = &chain.points;
    let n = pts.len();
    let mut out = Vec::new();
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
            Some(a) => {
                out.extend(arc_curves(
                    place(f(a.start)),
                    place(f(a.mid)),
                    place(f(a.end)),
                ));
                i += 2;
            }
            None => {
                let next = if i + 1 < n {
                    Some(i + 1)
                } else if chain.closed || n > 2 {
                    // A polygon's rings close, whatever their flag says.
                    Some(0)
                } else {
                    None
                };
                match next {
                    Some(j) if j != i => {
                        out.push(Curve::Segment(place(f(pts[i])), place(f(pts[j]))))
                    }
                    _ if n == 1 => out.push(Curve::Point(place(f(pts[i])))),
                    _ => {}
                }
                i += 1;
            }
        }
    }
    out
}

/// The least distance between two sets of shapes, in board units: 0 when any touch.
pub(crate) fn shapes_gap(a: &[Flat], b: &[Flat]) -> f64 {
    let mut best = f64::INFINITY;
    for x in a {
        for y in b {
            best = best.min(x.gap(y, best));
            if best <= 0.0 {
                return 0.0;
            }
        }
    }
    best
}

/// A curve drawn with a pen of `half` the width, and the box around it.
#[derive(Debug, Clone, Copy)]
struct Part {
    curve: Curve,
    half: f64,
    bbox: Bbox,
}

/// The inside of a filled shape: its rings with every arc replaced by its chord, read
/// even-odd, and each arc's circular segment (between chord and arc), which toggles it.
#[derive(Debug, Clone, Default)]
struct Area {
    rings: Vec<Vec<P>>,
    lobes: Vec<(ArcGeom, P, P)>,
}

impl Area {
    fn contains(&self, p: P) -> bool {
        let mut inside = inside_rings(&self.rings, p);
        for (arc, start, end) in &self.lobes {
            if dist(p, arc.center) > arc.radius {
                continue;
            }
            // On the arc's side of its chord.
            let side =
                |q: P| (end.0 - start.0) * (q.1 - start.1) - (end.1 - start.1) * (q.0 - start.0);
            if side(p) * side(arc.point_at(0.5)) >= 0.0 {
                inside = !inside;
            }
        }
        inside
    }
}

/// A shape as the curves it is drawn along and, when it is filled, the area inside them.
#[derive(Debug, Clone)]
pub(crate) struct Flat {
    parts: Vec<Part>,
    area: Option<Area>,
    bbox: Option<Bbox>,
}

impl Flat {
    /// A shape from its curves, drawn with a pen of `half` the width; with `filled`, the
    /// curves are closed rings and the area inside them is part of the shape.
    pub(crate) fn from_rings(rings: &[Vec<Curve>], half: f64, filled: bool) -> Flat {
        let parts: Vec<Part> = rings
            .iter()
            .flatten()
            .map(|c| Part::new(*c, half))
            .collect();
        let area = filled.then(|| {
            let mut area = Area::default();
            for ring in rings {
                let mut pts = Vec::new();
                for c in ring {
                    match c {
                        Curve::Point(p) | Curve::Segment(p, _) => pts.push(*p),
                        Curve::Arc { arc, start, end } => {
                            pts.push(*start);
                            if start != end {
                                area.lobes.push((*arc, *start, *end));
                            }
                        }
                    }
                }
                area.rings.push(pts);
            }
            area
        });
        let bbox = parts.iter().fold(None, |b, p| bbox_union(b, Some(p.bbox)));
        Flat { parts, area, bbox }
    }

    pub(crate) fn new(prim: &Prim) -> Flat {
        match prim {
            Prim::Stroke {
                points,
                half,
                closed,
            } => Flat::from_rings(&[polyline(points, *closed)], *half, false),
            Prim::Arc {
                start,
                mid,
                end,
                half,
            } => Flat::from_rings(&[arc_curves(*start, *mid, *end)], *half, false),
            Prim::Disc { center, radius } => {
                Flat::from_rings(&[vec![Curve::Point(*center)]], *radius, false)
            }
            Prim::Ring {
                center,
                radius,
                half,
            } => Flat::from_rings(&[vec![circle(*center, *radius)]], *half, false),
            Prim::Fill { rings, half } => {
                let rings: Vec<Vec<Curve>> = rings.iter().map(|r| polyline(r, true)).collect();
                Flat::from_rings(&rings, *half, true)
            }
            Prim::Box { corners } => Flat::from_rings(&[polyline(corners, true)], 0.0, true),
        }
    }

    /// A point on the shape's curves.
    fn some_point(&self) -> Option<P> {
        self.parts.first().map(|p| match p.curve {
            Curve::Point(p) | Curve::Segment(p, _) => p,
            Curve::Arc { start, .. } => start,
        })
    }

    /// The least distance to `other`, 0 when they touch; anything at `best` or beyond may
    /// answer `best`.
    fn gap(&self, other: &Flat, best: f64) -> f64 {
        let (Some(ba), Some(bb)) = (self.bbox, other.bbox) else {
            return best;
        };
        if bbox_gap(&ba, &bb) >= best {
            return best;
        }
        // One inside the other's filled area: the shape is in one piece, so one of its
        // points tells.
        let inside = |a: &Flat, b: &Flat| {
            a.area
                .as_ref()
                .is_some_and(|area| b.some_point().is_some_and(|p| area.contains(p)))
        };
        if inside(self, other) || inside(other, self) {
            return 0.0;
        }
        let mut best = best;
        for x in &self.parts {
            for y in &other.parts {
                if bbox_gap(&x.bbox, &y.bbox) >= best {
                    continue;
                }
                let d = (curve_distance(&x.curve, &y.curve) - x.half - y.half).max(0.0);
                if d < best {
                    best = d;
                    if best <= 0.0 {
                        return 0.0;
                    }
                }
            }
        }
        best
    }
}

impl Part {
    fn new(curve: Curve, half: f64) -> Part {
        let b = match curve {
            Curve::Point(p) => [p.0, p.1, p.0, p.1],
            Curve::Segment(a, b) => [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)],
            // The whole circle's box: loose, but it only prunes.
            Curve::Arc { arc, .. } => {
                let (c, r) = (arc.center, arc.radius);
                [c.0 - r, c.1 - r, c.0 + r, c.1 + r]
            }
        };
        Part {
            curve,
            half,
            bbox: [b[0] - half, b[1] - half, b[2] + half, b[3] + half],
        }
    }
}

/// The distance between two boxes, 0 when they meet.
fn bbox_gap(a: &Bbox, b: &Bbox) -> f64 {
    let dx = (b[0] - a[2]).max(a[0] - b[2]).max(0.0);
    let dy = (b[1] - a[3]).max(a[1] - b[3]).max(0.0);
    dx.hypot(dy)
}

/// The distance from `p` to the arc from `start` through `mid` to `end` (to the run through
/// them when they are in a line): `PCB_ARC::HitTest` and `EDA_SHAPE::hitTest`'s arc.
pub(crate) fn point_to_arc(start: P, mid: P, end: P, p: P) -> f64 {
    arc_curves(start, mid, end)
        .iter()
        .map(|c| curve_distance(&Curve::Point(p), c))
        .fold(f64::INFINITY, f64::min)
}

/// The least distance between two curves, exactly: 0 when they cross.
pub(crate) fn curve_distance(a: &Curve, b: &Curve) -> f64 {
    match (a, b) {
        (Curve::Point(p), Curve::Point(q)) => dist(*p, *q),
        (Curve::Point(p), Curve::Segment(s, e)) | (Curve::Segment(s, e), Curve::Point(p)) => {
            segment_distance(*s, *e, *p)
        }
        (Curve::Point(p), Curve::Arc { arc, start, end })
        | (Curve::Arc { arc, start, end }, Curve::Point(p)) => {
            point_arc_distance(*p, arc, *start, *end)
        }
        (Curve::Segment(a0, a1), Curve::Segment(b0, b1)) => {
            if segments_meet(*a0, *a1, *b0, *b1) {
                0.0
            } else {
                segment_distance(*b0, *b1, *a0)
                    .min(segment_distance(*b0, *b1, *a1))
                    .min(segment_distance(*a0, *a1, *b0))
                    .min(segment_distance(*a0, *a1, *b1))
            }
        }
        (Curve::Segment(s, e), Curve::Arc { arc, start, end })
        | (Curve::Arc { arc, start, end }, Curve::Segment(s, e)) => {
            segment_arc_distance(*s, *e, arc, *start, *end)
        }
        (
            Curve::Arc {
                arc: a,
                start: a0,
                end: a1,
            },
            Curve::Arc {
                arc: b,
                start: b0,
                end: b1,
            },
        ) => arc_arc_distance((a, *a0, *a1), (b, *b0, *b1)),
    }
}

/// Whether the direction `angle` (radians) from the arc's centre falls inside its sweep.
/// The sweep is widened by `SWEEP_EPS` at each end.
fn in_sweep(arc: &ArcGeom, angle: f64) -> bool {
    let sweep = arc.sweep.abs();
    if sweep + 2.0 * SWEEP_EPS >= TAU {
        return true;
    }
    let from_start = if arc.sweep >= 0.0 {
        (angle - arc.start).rem_euclid(TAU)
    } else {
        (arc.start - angle).rem_euclid(TAU)
    };
    from_start <= sweep + SWEEP_EPS || from_start >= TAU - SWEEP_EPS
}

fn direction(from: P, to: P) -> f64 {
    (to.1 - from.1).atan2(to.0 - from.0)
}

/// From a point to an arc: to its circle inside the sweep, to the nearer end outside it.
fn point_arc_distance(p: P, arc: &ArcGeom, start: P, end: P) -> f64 {
    // The ends are points of the arc: a point on one is exactly 0 from it.
    let ends = dist(p, start).min(dist(p, end));
    let d = dist(p, arc.center);
    if d == 0.0 {
        return arc.radius.min(ends);
    }
    if in_sweep(arc, direction(arc.center, p)) {
        (d - arc.radius).abs().min(ends)
    } else {
        ends
    }
}

/// From a segment to an arc: 0 where the segment crosses the arc; otherwise the least of
/// each one's ends to the other, and of the segment's nearest point to the centre to the
/// circle, when that is inside the sweep.
fn segment_arc_distance(s: P, e: P, arc: &ArcGeom, start: P, end: P) -> f64 {
    let c = arc.center;
    let r = arc.radius;
    let mut best = point_arc_distance(s, arc, start, end)
        .min(point_arc_distance(e, arc, start, end))
        .min(segment_distance(s, e, start))
        .min(segment_distance(s, e, end));
    let d = (e.0 - s.0, e.1 - s.1);
    let len2 = d.0 * d.0 + d.1 * d.1;
    if len2 == 0.0 {
        return best;
    }
    let f = (s.0 - c.0, s.1 - c.1);
    let along = |t: f64| (s.0 + t * d.0, s.1 + t * d.1);
    // Where the line meets the circle: |f + t d|² = r².
    let half_b = f.0 * d.0 + f.1 * d.1;
    let cc = f.0 * f.0 + f.1 * f.1 - r * r;
    let disc = half_b * half_b - len2 * cc;
    if disc >= 0.0 {
        let root = disc.sqrt();
        for t in [(-half_b - root) / len2, (-half_b + root) / len2] {
            if (0.0..=1.0).contains(&t) && in_sweep(arc, direction(c, along(t))) {
                return 0.0;
            }
        }
    }
    // The foot of the centre on the segment, and the circle's point toward it.
    let t0 = -half_b / len2;
    if t0 > 0.0 && t0 < 1.0 {
        let q = along(t0);
        let dq = dist(q, c);
        if dq > 0.0 && in_sweep(arc, direction(c, q)) {
            best = best.min((dq - r).abs());
        }
    }
    best
}

/// Between two arcs: 0 where they cross; otherwise the least of each one's ends to the other,
/// and of the pairs of their points on the line through both centres, inside both sweeps.
fn arc_arc_distance(a: (&ArcGeom, P, P), b: (&ArcGeom, P, P)) -> f64 {
    let (aa, a0, a1) = a;
    let (ab, b0, b1) = b;
    let mut best = point_arc_distance(a0, ab, b0, b1)
        .min(point_arc_distance(a1, ab, b0, b1))
        .min(point_arc_distance(b0, aa, a0, a1))
        .min(point_arc_distance(b1, aa, a0, a1));
    let (ca, cb) = (aa.center, ab.center);
    let (ra, rb) = (aa.radius, ab.radius);
    let d = dist(ca, cb);
    if d == 0.0 {
        // Concentric: where the sweeps overlap, an end of one lies inside the other's.
        return best;
    }
    let u = ((cb.0 - ca.0) / d, (cb.1 - ca.1) / d);
    // Where the circles cross.
    if d <= ra + rb && d >= (ra - rb).abs() {
        let along = (d * d + ra * ra - rb * rb) / (2.0 * d);
        let h = (ra * ra - along * along).max(0.0).sqrt();
        let base = (ca.0 + along * u.0, ca.1 + along * u.1);
        for s in [1.0, -1.0] {
            let p = (base.0 - s * h * u.1, base.1 + s * h * u.0);
            if in_sweep(aa, direction(ca, p)) && in_sweep(ab, direction(cb, p)) {
                return 0.0;
            }
        }
    }
    for sa in [1.0, -1.0] {
        let pa = (ca.0 + sa * ra * u.0, ca.1 + sa * ra * u.1);
        if !in_sweep(aa, direction(ca, pa)) {
            continue;
        }
        for sb in [1.0, -1.0] {
            let pb = (cb.0 + sb * rb * u.0, cb.1 + sb * rb * u.1);
            if in_sweep(ab, direction(cb, pb)) {
                best = best.min(dist(pa, pb));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arc(start: P, mid: P, end: P) -> Curve {
        Curve::Arc {
            arc: ArcGeom::through(start, mid, end).unwrap(),
            start,
            end,
        }
    }

    #[test]
    fn segment_to_arc_crossing_tangent_and_apart() {
        // The upper half circle of radius 10 (Y down: through (0, -10)).
        let a = arc((10.0, 0.0), (0.0, -10.0), (-10.0, 0.0));
        // Crossing it.
        assert_eq!(
            curve_distance(&Curve::Segment((0.0, -5.0), (0.0, -15.0)), &a),
            0.0
        );
        // Above it, along the line y = −12: the foot of the centre answers.
        let d = curve_distance(&Curve::Segment((-5.0, -12.0), (5.0, -12.0)), &a);
        assert!((d - 2.0).abs() < 1e-9);
        // Below the centre, off the sweep: the ends answer.
        let d = curve_distance(&Curve::Segment((-5.0, 3.0), (5.0, 3.0)), &a);
        assert!((d - (25.0f64 + 9.0).sqrt()).abs() < 1e-9);
        // Inside the circle, wholly: from the segment's ends outward.
        let d = curve_distance(&Curve::Segment((-1.0, -2.0), (1.0, -2.0)), &a);
        assert!((d - (10.0 - 5f64.sqrt())).abs() < 1e-9);
    }

    #[test]
    fn arc_to_arc_on_the_centre_line_and_concentric() {
        let a = arc((10.0, 0.0), (0.0, -10.0), (-10.0, 0.0));
        // A small circle above: 30 between centres, radii 10 and 5.
        let b = Curve::Arc {
            arc: ArcGeom {
                center: (0.0, -30.0),
                radius: 5.0,
                start: 0.0,
                sweep: TAU,
            },
            start: (5.0, -30.0),
            end: (5.0, -30.0),
        };
        assert!((curve_distance(&a, &b) - 15.0).abs() < 1e-9);
        // Concentric, overlapping sweeps: the difference of the radii.
        let c = arc(
            (0.0, -12.0),
            (-12.0f64 / 2f64.sqrt(), -12.0 / 2f64.sqrt()),
            (-12.0, 0.0),
        );
        assert!((curve_distance(&a, &c) - 2.0).abs() < 1e-9);
        // An arc reaching out through it from inside crosses it.
        let e = arc((-5.0, 0.0), (0.0, -12.0), (5.0, 0.0));
        assert_eq!(curve_distance(&a, &e), 0.0);
        // The lower half of a circle about (0, −20) of radius 5: 5 between the two tops.
        let d = arc((-5.0, -20.0), (0.0, -15.0), (5.0, -20.0));
        assert!((curve_distance(&a, &d) - 5.0).abs() < 1e-9);
    }

    /// Points along a curve, at most `step` apart.
    fn samples(c: &Curve, n: usize) -> Vec<P> {
        match c {
            Curve::Point(p) => vec![*p],
            Curve::Segment(a, b) => (0..=n)
                .map(|k| {
                    let t = k as f64 / n as f64;
                    (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
                })
                .collect(),
            Curve::Arc { arc, .. } => (0..=n).map(|k| arc.point_at(k as f64 / n as f64)).collect(),
        }
    }

    #[test]
    fn touching_at_an_arc_end_is_exactly_zero() {
        // An arc of radius 10 from angle 0 to 1 radian, its end where rounding lands it.
        let at = |a: f64| (10.0 * a.cos(), 10.0 * a.sin());
        let a = arc(at(0.0), at(0.5), at(1.0));
        let end = at(1.0);
        // A segment through the end, along the radius: it meets the arc only there.
        let through = Curve::Segment((end.0 * 0.9, end.1 * 0.9), (end.0 * 1.1, end.1 * 1.1));
        assert_eq!(curve_distance(&through, &a), 0.0);
        assert_eq!(curve_distance(&a, &through), 0.0);
        // A segment starting at the end, and another arc starting there.
        assert_eq!(curve_distance(&Curve::Segment(end, (20.0, 20.0)), &a), 0.0);
        let b = arc(end, (end.0 + 1.0, end.1 + 3.0), (end.0 + 5.0, end.1));
        assert_eq!(curve_distance(&a, &b), 0.0);
    }

    #[test]
    fn hit_testing_and_measuring_read_one_arc() {
        // The same arc, as hit testing asks about a point and as measuring does.
        let (s, m, e) = ((10.0, 0.0), (0.0, 10.0), (-10.0, 0.0));
        for p in [(0.0, 0.0), (0.0, 14.0), (0.0, -14.0), (-11.0, 0.5)] {
            let curves = arc_curves(s, m, e);
            assert_eq!(
                point_to_arc(s, m, e, p),
                curve_distance(&Curve::Point(p), &curves[0])
            );
        }
        // Points in a line read as the run through them.
        assert_eq!(
            point_to_arc((0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (1.0, 3.0)),
            3.0
        );
    }

    #[test]
    fn curve_distance_agrees_with_sampling() {
        // A small linear congruential generator, so the cases are the same every run.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 20.0 - 10.0
        };
        let n = 400;
        for case in 0..300 {
            let mut curve = |kind: usize| -> Curve {
                let (a, b, m) = ((next(), next()), (next(), next()), (next(), next()));
                if kind == 0 {
                    Curve::Segment(a, b)
                } else {
                    match ArcGeom::through(a, m, b) {
                        Some(arc) if arc.radius < 100.0 => Curve::Arc {
                            arc,
                            start: a,
                            end: b,
                        },
                        _ => Curve::Segment(a, b),
                    }
                }
            };
            let (x, y) = (curve(case % 2), curve((case / 2) % 2));
            let (sx, sy) = (samples(&x, n), samples(&y, n));
            let sampled = sx
                .iter()
                .flat_map(|p| sy.iter().map(move |q| dist(*p, *q)))
                .fold(f64::INFINITY, f64::min);
            let exact = curve_distance(&x, &y);
            // The longest a curve here can be is a few hundred units: the samples are within
            // that over `n` of the curve, so the sampled answer is at most that much over.
            let slack = 2.0 * 2.0 * std::f64::consts::PI * 100.0 / n as f64;
            assert!(exact <= sampled + 1e-9, "case {case}: {exact} > {sampled}");
            assert!(
                exact >= sampled - slack,
                "case {case}: {exact} well under {sampled}"
            );
            // The exact distance is one between two real points: none closer is sampled.
            assert!(exact >= 0.0);
        }
    }
}
