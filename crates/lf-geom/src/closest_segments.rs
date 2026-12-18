// Ported from KiCad: libs/kimath/src/geometry/shape_line_chain.cpp (SHAPE_LINE_CHAIN::ClosestSegmentsFast, closestSegmentsBelow), libs/kimath/include/math/box2_minmax.h (BOX2I_MINMAX) @ 2608f6001b
// Deliberate differences: pairs of runs that are as far apart as each other keep their order, where KiCad's `std::sort` may swap them, which can choose another of two equal answers. A squared distance past 64 bits stops at the end of the range, where the C++ wraps.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The closest points of two outlines.

use crate::maths;
use crate::seg::Seg;
use crate::units::rounded_hypot;
use crate::vector::Vector2I;

/// `BOX2I_MINMAX`.
#[derive(Debug, Clone, Copy)]
struct Extent {
    min: Vector2I,
    max: Vector2I,
}

impl Extent {
    fn of(points: &[Vector2I]) -> Extent {
        let first = points.first().copied().unwrap_or_default();
        let mut extent = Extent::between(first, first);
        for p in points {
            extent = extent.with(*p);
        }
        extent
    }

    fn between(a: Vector2I, b: Vector2I) -> Extent {
        Extent {
            min: Vector2I::new(a.x.min(b.x), a.y.min(b.y)),
            max: Vector2I::new(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    fn with(self, p: Vector2I) -> Extent {
        Extent {
            min: Vector2I::new(self.min.x.min(p.x), self.min.y.min(p.y)),
            max: Vector2I::new(self.max.x.max(p.x), self.max.y.max(p.y)),
        }
    }

    /// `BOX2I_MINMAX::GetCenter`, which rounds towards 0.
    fn center(self) -> Vector2I {
        let middle = |a: i32, b: i32| ((i64::from(a) + i64::from(b)) / 2) as i32;
        Vector2I::new(
            middle(self.min.x, self.max.x),
            middle(self.min.y, self.max.y),
        )
    }

    fn radius(self) -> i64 {
        let (dx, dy) = (
            f64::from(self.max.x) - f64::from(self.min.x),
            f64::from(self.max.y) - f64::from(self.min.y),
        );
        (maths::hypot(dx, dy) / 2.0) as i64
    }

    /// `boxGapSq`: the squared distance between two boxes.
    fn gap_sq(self, other: Extent) -> i64 {
        let gap = |a: (i32, i32), b: (i32, i32)| {
            (i64::from(b.0) - i64::from(a.1))
                .max(i64::from(a.0) - i64::from(b.1))
                .max(0) as u64
        };
        let dx = gap((self.min.x, self.max.x), (other.min.x, other.max.x));
        let dy = gap((self.min.y, self.max.y), (other.min.y, other.max.y));
        // The sides are below 2^32.
        (dx * dx).saturating_add(dy * dy).min(i64::MAX as u64) as i64
    }
}

/// A run of an outline's points with the one before them, so that every segment is in one run.
struct Run<'a> {
    before: Vector2I,
    points: &'a [Vector2I],
    /// The box round the points, without the one before.
    center: Vector2I,
    radius: i64,
}

/// `ClosestSegmentsFast`: the closest points of two closed outlines, looked for where runs of
/// their points are closest. It can miss the closest where many runs are about as near. `None`
/// when either has no points.
pub fn closest_segments(a: &[Vector2I], b: &[Vector2I]) -> Option<(Vector2I, Vector2I)> {
    /// `c_polyPairsLimit`.
    const PAIRS: usize = 5;
    fn runs(points: &[Vector2I]) -> Vec<Run<'_>> {
        const MAX_BOXES: usize = 100;
        const MIN_POINTS: usize = 20;
        let length = (points.len() / MAX_BOXES + 1).max(MIN_POINTS);
        let mut before = points.last().copied().unwrap_or_default();
        points
            .chunks(length)
            .map(|chunk| {
                let extent = Extent::of(chunk);
                let run = Run {
                    before,
                    points: chunk,
                    center: extent.center(),
                    radius: extent.radius(),
                };
                before = chunk[chunk.len() - 1];
                run
            })
            .collect()
    }
    let (on_a, on_b) = (runs(a), runs(b));
    let mut pairs: Vec<(i64, &Run, &Run)> = Vec::with_capacity(on_a.len() * on_b.len());
    for x in &on_a {
        for y in &on_b {
            pairs.push((distance(x.center, y.center) - x.radius - y.radius, x, y));
        }
    }
    pairs.sort_by_key(|(distance, ..)| *distance);

    let mut nearest = i64::MAX;
    let mut found = None;
    for (_, x, y) in pairs.into_iter().take(PAIRS) {
        if let Some((d, p, q)) = closest_below(nearest, x, y) {
            nearest = d;
            found = Some((p, q));
        }
    }
    found
}

/// `closestSegmentsBelow`: the closest points of two runs, if they are less than `bound` apart.
/// The distances are squared.
fn closest_below(bound: i64, a: &Run, b: &Run) -> Option<(i64, Vector2I, Vector2I)> {
    // Points nearer than the boxes round them are can't be, so most pairs are passed over.
    let all_b = Extent::of(b.points).with(b.before);
    let mut nearest = bound;
    let mut found = None;
    let mut last_a = a.before;
    for p in a.points {
        let seg_a = Seg::new(std::mem::replace(&mut last_a, *p), *p);
        let near_a = Extent::between(seg_a.a, seg_a.b);
        if near_a.gap_sq(all_b) >= nearest {
            continue;
        }
        let mut last_b = b.before;
        for q in b.points {
            let seg_b = Seg::new(std::mem::replace(&mut last_b, *q), *q);
            if near_a.gap_sq(Extent::between(seg_b.a, seg_b.b)) >= nearest {
                continue;
            }
            let (d, p, q) = seg_a.nearest_points(&seg_b);
            if d < nearest {
                nearest = d;
                found = Some((d, p, q));
            }
        }
    }
    found
}

/// `EuclideanNorm` of the way from `a` to `b`.
fn distance(a: Vector2I, b: Vector2I) -> i64 {
    rounded_hypot(
        i64::from(b.x) - i64::from(a.x),
        i64::from(b.y) - i64::from(a.y),
    ) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::pt_dist_sq;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    #[test]
    fn a_segment_between_two_runs_is_not_missed() {
        // The right-hand side runs from the last point of one run to the first of the next.
        let side = |y: i32| (0..20).map(move |i| v(i * 1000 - 9000, y));
        let a: Vec<Vector2I> = side(0).chain(side(10_000).rev()).collect();
        let b = [v(15_000, 5000), v(20_000, 0), v(20_000, 10_000)];
        let gap = Some((v(10_000, 5000), v(15_000, 5000)));
        assert_eq!(closest_segments(&a, &b), gap);
    }

    #[test]
    fn the_closest_points_of_two_outlines() {
        // Rings of many runs of points, side by side.
        let ring = |n: usize, center: Vector2I, wobble: f64| -> Vec<Vector2I> {
            (0..n)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / n as f64;
                    let r = 1e6 * (1.0 + wobble * maths::sin(a * 9.0));
                    center + v((r * maths::cos(a)) as i32, (r * maths::sin(a)) as i32)
                })
                .collect()
        };
        for (n, m) in [(3, 4), (40, 7), (500, 300), (5000, 2100)] {
            for wobble in [0.0, 0.05] {
                let a = ring(n, v(0, 0), wobble);
                let b = ring(m, v(2_500_000, 700_000), wobble);
                let (p, q) = closest_segments(&a, &b).expect("two outlines");
                let segments = |points: &[Vector2I]| -> Vec<Seg> {
                    let before = points.iter().cycle().skip(points.len() - 1);
                    before.zip(points).map(|(a, b)| Seg::new(*a, *b)).collect()
                };
                let (on_a, on_b) = (segments(&a), segments(&b));
                let near = |s: &Seg| s.b.x > 500_000;
                let least = on_a
                    .iter()
                    .filter(|s| n < 100 || near(s))
                    .flat_map(|s| on_b.iter().map(|t| s.nearest_points(t).0))
                    .min();
                assert_eq!(Some(pt_dist_sq(p, q)), least, "{n} and {m}, {wobble}");
            }
        }
        assert_eq!(closest_segments(&[], &[v(0, 0)]), None);
        let crossing = closest_segments(
            &[v(0, 0), v(10, 0), v(10, 10), v(0, 10)],
            &[v(5, 5), v(15, 5), v(15, 15), v(5, 15)],
        );
        assert!(crossing.is_some_and(|(p, q)| p == q));
    }
}
