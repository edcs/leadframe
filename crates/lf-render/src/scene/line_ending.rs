// Ported from KiCad: common/line_ending.cpp (LINE_ENDING::GetEffectiveSize, GetShortenDepth, GetCurveOrientationDepth, GetShapes, Draw), common/eda_shape.cpp (EDA_SHAPE::GetEndingTangents, GetLineEndingEndpoints, ShortenSegmentForEndings, ShortenArcForEndings, ShortenedBezierCurve, ShortenPolyForEndings, ShortenBodyPolyPoints, bezierSpeedAt, bezierLength, findBezierTAtLength), pcbnew/pcb_painter.cpp (draw( const PCB_SHAPE* ), its line endings) @ 2608f6001b
// Deliberate differences: the body and the endings are worked out in floating point in the frame the shape is drawn in, so a shortened end is not rounded to a nanometre. Ellipse arcs keep their ends: their endings aren't drawn.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Line endings: the arrows, circles and squares at the ends of an open shape, and the body
//! cut back so an ending sits on its end.

use lf_board::stroke_params::{LineEnding, LineEndingStyle};
use lf_board::{Shape, ShapeKind};
use lf_geom::arc::angle_of_vector;
use lf_geom::flatten::bezier_points;

use crate::tessellate::{ArcGeom, Mesh, Point};

/// `LINE_ENDING::DEFAULT_RATIO_LENGTH` and `DEFAULT_RATIO_WIDTH`.
const DEFAULT_RATIO: f64 = 5.0;

/// `GetEffectiveSize`: the ending's length and width, from its own or from the line's width.
fn effective_size(e: &LineEnding, line_width: i32) -> (i32, i32) {
    let auto = (f64::from(line_width) * DEFAULT_RATIO).round() as i32;
    let len = if e.length > 0 {
        e.length
    } else if e.width > 0 {
        e.width
    } else {
        auto
    };
    let wid = if e.width > 0 {
        e.width
    } else if e.length > 0 {
        e.length
    } else {
        auto
    };
    (len, wid)
}

/// `GetShortenDepth`: how far the body stops short of the end.
pub(super) fn shorten_depth(e: &LineEnding, line_width: i32) -> i32 {
    let (len, _) = effective_size(e, line_width);
    let raw = match e.style {
        LineEndingStyle::None => return 0,
        LineEndingStyle::Arrow => len,
        LineEndingStyle::ArrowOpen => 0,
        LineEndingStyle::Circle | LineEndingStyle::Square => len / 2,
    };
    if e.stroke.width > 0 {
        (raw - e.stroke.width / 2).max(0)
    } else {
        raw
    }
}

/// `GetCurveOrientationDepth`.
fn curve_orientation_depth(e: &LineEnding, line_width: i32) -> i32 {
    if e.style == LineEndingStyle::ArrowOpen {
        effective_size(e, line_width).0
    } else {
        shorten_depth(e, line_width)
    }
}

/// `GetShapes`: the ending's outline at `at`, pointing along `tangent` (in degrees).
fn outline(e: &LineEnding, at: Point, tangent: f64, line_width: i32) -> Vec<Point> {
    let (sx, sy) = effective_size(e, line_width);
    let (sx, sy) = (f64::from(sx), f64::from(sy));
    let (hx, hy) = ((sx as i32 / 2) as f64, (sy as i32 / 2) as f64);
    let local: Vec<Point> = match e.style {
        LineEndingStyle::None => return Vec::new(),
        LineEndingStyle::Arrow => vec![(0.0, 0.0), (-sx, hy), (-sx, -hy), (0.0, 0.0)],
        LineEndingStyle::ArrowOpen => vec![(-sx, -hy), (0.0, 0.0), (-sx, hy)],
        LineEndingStyle::Circle => (0..=32)
            .map(|i| {
                let a = 2.0 * std::f64::consts::PI * f64::from(i) / 32.0;
                ((hx * a.cos()).round(), (hy * a.sin()).round())
            })
            .collect(),
        LineEndingStyle::Square => vec![(hx, hy), (hx, -hy), (-hx, -hy), (-hx, hy), (hx, hy)],
    };
    // `RotatePoint( pt, -aTangent )`: a turn by the tangent.
    let (s, c) = tangent.to_radians().sin_cos();
    local
        .into_iter()
        .map(|(x, y)| (at.0 + x * c - y * s, at.1 + x * s + y * c))
        .collect()
}

/// `LINE_ENDING::Draw`.
fn draw(m: &mut Mesh, e: &LineEnding, at: Point, tangent: f64, line_width: i32, err: i32) {
    let polygon = outline(e, at, tangent, line_width);
    if polygon.is_empty() {
        return;
    }
    if e.style == LineEndingStyle::ArrowOpen {
        let w = if e.stroke.width > 0 {
            e.stroke.width
        } else {
            line_width
        };
        m.add_polyline(&polygon, false, f64::from(w), err);
    } else {
        m.add_polygons(std::slice::from_ref(&polygon));
        if e.stroke.width > 0 {
            m.add_polyline(&polygon, true, f64::from(e.stroke.width), err);
        }
    }
}

/// Whether the shape has an ending at either end.
pub(super) fn has_endings(shape: &Shape) -> bool {
    shape.start_ending.style != LineEndingStyle::None
        || shape.end_ending.style != LineEndingStyle::None
}

/// A cubic Bézier curve: start, two controls, end.
type Bezier = [Point; 4];

fn bezier_at(b: &Bezier, t: f64) -> Point {
    let u = 1.0 - t;
    let (a, bb, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * b[0].0 + bb * b[1].0 + c * b[2].0 + d * b[3].0,
        a * b[0].1 + bb * b[1].1 + c * b[2].1 + d * b[3].1,
    )
}

/// `bezierSpeedAt`.
fn bezier_speed(b: &Bezier, t: f64) -> f64 {
    let u = 1.0 - t;
    let dx = 3.0 * u * u * (b[1].0 - b[0].0)
        + 6.0 * u * t * (b[2].0 - b[1].0)
        + 3.0 * t * t * (b[3].0 - b[2].0);
    let dy = 3.0 * u * u * (b[1].1 - b[0].1)
        + 6.0 * u * t * (b[2].1 - b[1].1)
        + 3.0 * t * t * (b[3].1 - b[2].1);
    dx.hypot(dy)
}

/// `bezierLength`: 16-point Gauss-Legendre.
fn bezier_length(b: &Bezier, t0: f64, t1: f64) -> f64 {
    if t1 <= t0 {
        return 0.0;
    }
    const NODES: [f64; 8] = [
        0.0950125098376374,
        0.281_603_550_779_259,
        0.4580167776572274,
        0.6178762444026438,
        0.755_404_408_355_003,
        0.8656312023878318,
        0.9445750230732326,
        0.9894009349916499,
    ];
    const WEIGHTS: [f64; 8] = [
        0.1894506104550685,
        0.1826034150449236,
        0.1691565193950025,
        0.1495959888165767,
        0.1246289712555339,
        0.0951585116824928,
        0.0622535239386479,
        0.0271524594117541,
    ];
    let half = (t1 - t0) / 2.0;
    let center = (t0 + t1) / 2.0;
    let sum: f64 = NODES
        .iter()
        .zip(WEIGHTS)
        .map(|(n, w)| {
            let o = half * n;
            w * (bezier_speed(b, center - o) + bezier_speed(b, center + o))
        })
        .sum();
    half * sum
}

/// `findBezierTAtLength`.
fn bezier_t_at(b: &Bezier, target: f64, total: f64) -> f64 {
    if target <= 0.0 {
        return 0.0;
    }
    if target >= total {
        return 1.0;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if bezier_length(b, 0.0, mid) < target {
            low = mid;
        } else {
            high = mid;
        }
    }
    (low + high) / 2.0
}

/// `BEZIER::SubCurve`: the part of the curve from `t0` to `t1`.
fn sub_curve(b: &Bezier, t0: f64, t1: f64) -> Bezier {
    let split = |b: &Bezier, t: f64| -> (Bezier, Bezier) {
        let lerp = |p: Point, q: Point| (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
        let (ab, bc, cd) = (lerp(b[0], b[1]), lerp(b[1], b[2]), lerp(b[2], b[3]));
        let (abc, bcd) = (lerp(ab, bc), lerp(bc, cd));
        let m = lerp(abc, bcd);
        ([b[0], ab, abc, m], [m, bcd, cd, b[3]])
    };
    let (_, right) = split(b, t0);
    if t0 >= 1.0 {
        return [b[3]; 4];
    }
    let t = (t1 - t0) / (1.0 - t0);
    split(&right, t).0
}

/// `ShortenedBezierCurve`: `None` when the endings leave nothing of the curve.
fn shortened_bezier(shape: &Shape, b: &Bezier, line_width: i32) -> Option<Bezier> {
    if shape.is_closed() {
        return Some(*b);
    }
    let sd = shorten_depth(&shape.start_ending, line_width);
    let ed = shorten_depth(&shape.end_ending, line_width);
    if sd <= 0 && ed <= 0 {
        return Some(*b);
    }
    let total = bezier_length(b, 0.0, 1.0);
    if total <= 0.0 || f64::from(sd + ed) >= total {
        return None;
    }
    let t0 = bezier_t_at(b, f64::from(sd), total);
    let t1 = bezier_t_at(b, total - f64::from(ed), total);
    if t1 <= t0 {
        return None;
    }
    Some(sub_curve(b, t0, t1))
}

fn angle(dx: f64, dy: f64) -> f64 {
    angle_of_vector(dx, dy).0
}

/// What draws of an open shape with endings: its body, cut back, and each ending.
pub(super) struct Ended {
    /// The body as an open polyline, or an arc; `None` when the endings cover it.
    pub body: Option<Body>,
    /// Each ending with its point and tangent (degrees).
    pub ends: Vec<(LineEnding, Point, f64)>,
}

pub(super) enum Body {
    Line(Vec<Point>),
    Arc(ArcGeom),
}

/// The body and endings of `shape` drawn `line_width` wide, in the frame `s`, `mid`, `e`, the
/// controls and the outline points are given in; `None` for a kind that takes no endings.
pub(super) fn ended(shape: &Shape, pts: ShapePoints, line_width: i32, err: i32) -> Option<Ended> {
    let (se, ee) = (shape.start_ending, shape.end_ending);
    let sd = shorten_depth(&se, line_width).max(0);
    let ed = shorten_depth(&ee, line_width).max(0);
    match (shape.kind, pts) {
        (ShapeKind::Segment, ShapePoints::Two(s, e)) => {
            let line = angle(e.0 - s.0, e.1 - s.1);
            let len = (e.0 - s.0).hypot(e.1 - s.1);
            // `ShortenSegmentForEndings`.
            let body = if len == 0.0 || sd + ed == 0 {
                Some(Body::Line(vec![s, e]))
            } else if f64::from(sd + ed) >= len {
                None
            } else {
                let (dx, dy) = ((e.0 - s.0) / len, (e.1 - s.1) / len);
                let (a, b) = (f64::from(sd), f64::from(ed));
                Some(Body::Line(vec![
                    (s.0 + dx * a, s.1 + dy * a),
                    (e.0 - dx * b, e.1 - dy * b),
                ]))
            };
            Some(Ended {
                body,
                ends: vec![(se, s, line + 180.0), (ee, e, line)],
            })
        }
        (ShapeKind::Arc, ShapePoints::Three(s, mid, e)) => {
            let Some(arc) = ArcGeom::through(s, mid, e) else {
                return ended(
                    &Shape {
                        kind: ShapeKind::Segment,
                        ..shape.clone()
                    },
                    ShapePoints::Two(s, e),
                    line_width,
                    err,
                );
            };
            let start = arc.start.to_degrees();
            let end = start + arc.sweep.to_degrees();
            let (st, et) = if arc.sweep < 0.0 {
                (start + 90.0, end - 90.0)
            } else {
                (start - 90.0, end + 90.0)
            };
            // `ShortenArcForEndings`.
            let total = f64::from(sd + ed);
            let body = if total <= 0.0 || arc.radius <= 0.0 {
                Some(Body::Arc(arc))
            } else if total >= (arc.radius * arc.sweep).abs() {
                None
            } else {
                let (off, all) = (f64::from(sd) / arc.radius, total / arc.radius);
                let mut cut = arc;
                if arc.sweep > 0.0 {
                    cut.start += off;
                    cut.sweep -= all;
                } else {
                    cut.start -= off;
                    cut.sweep += all;
                }
                Some(Body::Arc(cut))
            };
            Some(Ended {
                body,
                ends: vec![(se, s, st), (ee, e, et)],
            })
        }
        (ShapeKind::Bezier, ShapePoints::Four(b)) => {
            let full = bezier_points(b, err);
            let short = shortened_bezier(shape, &b, line_width);
            let fallback_start = || {
                if b[0] != b[1] {
                    angle(b[0].0 - b[1].0, b[0].1 - b[1].1)
                } else if full.len() >= 2 {
                    angle(full[0].0 - full[1].0, full[0].1 - full[1].1)
                } else {
                    0.0
                }
            };
            let fallback_end = || {
                let n = full.len();
                if b[3] != b[2] {
                    angle(b[3].0 - b[2].0, b[3].1 - b[2].1)
                } else if n >= 2 {
                    angle(full[n - 1].0 - full[n - 2].0, full[n - 1].1 - full[n - 2].1)
                } else {
                    0.0
                }
            };
            let (mut st, mut et) = match &short {
                Some(c) => {
                    let ds = (b[0].0 - c[0].0, b[0].1 - c[0].1);
                    let de = (b[3].0 - c[3].0, b[3].1 - c[3].1);
                    (
                        if ds.0.hypot(ds.1) > 0.0 {
                            angle(ds.0, ds.1)
                        } else {
                            fallback_start()
                        },
                        if de.0.hypot(de.1) > 0.0 {
                            angle(de.0, de.1)
                        } else {
                            fallback_end()
                        },
                    )
                }
                None => (fallback_start(), fallback_end()),
            };
            // An open arrow follows the curve over its own length.
            let flex = |e: &LineEnding, at_start: bool| -> Option<f64> {
                if e.style != LineEndingStyle::ArrowOpen {
                    return None;
                }
                let depth = curve_orientation_depth(e, line_width);
                if depth <= 0 {
                    return None;
                }
                let total = bezier_length(&b, 0.0, 1.0);
                if total <= 0.0 {
                    return None;
                }
                let mut d = f64::from(depth).min(total);
                if !at_start {
                    d = total - d;
                }
                let p = bezier_at(&b, bezier_t_at(&b, d, total));
                let end = if at_start { b[0] } else { b[3] };
                let delta = (end.0 - p.0, end.1 - p.1);
                (delta.0.hypot(delta.1) > 0.0).then(|| angle(delta.0, delta.1))
            };
            if let Some(a) = flex(&se, true) {
                st = a;
            }
            if let Some(a) = flex(&ee, false) {
                et = a;
            }
            let (first, last) = (*full.first()?, *full.last()?);
            Some(Ended {
                body: short.map(|c| Body::Line(bezier_points(c, err))),
                ends: vec![(se, first, st), (ee, last, et)],
            })
        }
        (ShapeKind::Poly, ShapePoints::Chain(mut pts, closed)) => {
            let n = pts.len();
            if n < 2 {
                return None;
            }
            let st = angle(pts[0].0 - pts[1].0, pts[0].1 - pts[1].1);
            let et = angle(pts[n - 1].0 - pts[n - 2].0, pts[n - 1].1 - pts[n - 2].1);
            let ends = vec![(se, pts[0], st), (ee, pts[n - 1], et)];
            // `ShortenBodyPolyPoints` on the first outline of an open poly.
            let mut keep = true;
            if !closed && sd + ed > 0 {
                let (first, second, pen, last) = (pts[0], pts[1], pts[n - 2], pts[n - 1]);
                let len_s = (second.0 - first.0).hypot(second.1 - first.1);
                let len_e = (last.0 - pen.0).hypot(last.1 - pen.1);
                if n == 2 && len_s <= f64::from(sd + ed) {
                    keep = false;
                } else {
                    if sd > 0 {
                        pts[0] = if len_s > f64::from(sd) {
                            let k = f64::from(sd) / len_s;
                            (
                                first.0 + (second.0 - first.0) * k,
                                first.1 + (second.1 - first.1) * k,
                            )
                        } else {
                            second
                        };
                    }
                    if ed > 0 {
                        pts[n - 1] = if len_e > f64::from(ed) {
                            let k = f64::from(ed) / len_e;
                            (last.0 - (last.0 - pen.0) * k, last.1 - (last.1 - pen.1) * k)
                        } else {
                            pen
                        };
                    }
                }
            }
            Some(Ended {
                body: keep.then_some(Body::Line(pts)),
                ends,
            })
        }
        _ => None,
    }
}

/// The points a shape's endings are found from.
pub(super) enum ShapePoints {
    Two(Point, Point),
    Three(Point, Point, Point),
    Four(Bezier),
    /// The first outline, and whether it is closed.
    Chain(Vec<Point>, bool),
}

/// Draws the endings `ended` gives, `line_width` wide.
pub(super) fn draw_ends(m: &mut Mesh, ended: &Ended, line_width: i32, err: i32) {
    for (e, at, tangent) in &ended.ends {
        draw(m, e, *at, *tangent, line_width, err);
    }
}
