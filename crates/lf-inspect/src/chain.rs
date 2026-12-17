// Ported from KiCad: pcbnew/convert_shape_list_to_polygon.cpp (doConvertOutlineToPolygon's chaining: findNeighbours, extendChain, free_end, close_enough, closer_to_first, processShapeSegment's turning of each piece; buildContourHierarchy, addOutlinesToPolygon and addHolesToPolygon's sorting of closed contours into outlines and holes) @ 2608f6001b
// Deliberate differences: pieces come in already flattened, as runs of points, rather than as PCB_SHAPEs whose arcs stay arcs; a run's ends stand for the shape's start and end. The nearest-end search scans the ends sorted by x within the epsilon rather than a k-d tree, with the same order (distance, then endpoint index). A contour that meets an already chained piece is left open without the self-intersection report. Holes are found by containment (a ring inside an odd number of others is a hole of the smallest ring that holds it), not by building the polygon set and its boolean operations. A ring is never checked for crossing itself or another.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Chaining outline pieces into closed rings, and sorting rings into outlines and holes: for
//! a footprint's courtyard here, and for the board outline.

use std::collections::VecDeque;

use lf_geom::flatten::Point;

/// Rings made by chaining runs of points end to end, and the runs that wouldn't close.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chained {
    /// Closed rings; the last point isn't repeated.
    pub closed: Vec<Vec<Point>>,
    /// What was left over: each a run whose ends meet nothing within the epsilon.
    pub open: Vec<Vec<Point>>,
}

/// One contour that [`chain_pieces`] built: the runs it took, in order along it, its points,
/// and whether it closed.
#[derive(Debug, Clone, PartialEq)]
pub struct Contour {
    /// The indices of the runs it is made of, from the first along it to the last. The first
    /// chained is the smallest: runs seed contours in the order they were given.
    pub pieces: Vec<usize>,
    /// The points in order. A closed contour doesn't repeat its first point at the end.
    pub points: Vec<Point>,
    pub closed: bool,
}

/// Chains open runs whose ends lie within `epsilon` of each other into closed rings. A run
/// is turned round when its far end is the one that meets.
pub fn chain_runs(runs: Vec<Vec<Point>>, epsilon: f64) -> Chained {
    let mut out = Chained::default();
    for contour in chain_pieces(&runs, epsilon) {
        if contour.closed {
            out.closed.push(contour.points);
        } else {
            out.open.push(contour.points);
        }
    }
    out
}

/// `close_enough`: within `epsilon`, inclusive.
fn close_enough(a: Point, b: Point, epsilon: f64) -> bool {
    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
    dx * dx + dy * dy <= epsilon * epsilon
}

/// `closer_to_first`.
fn closer_to_first(r: Point, first: Point, second: Point) -> bool {
    let d = |p: Point| (r.0 - p.0).powi(2) + (r.1 - p.1).powi(2);
    d(first) < d(second)
}

/// The ends of every run, sorted by x, for `findNeighbours`'s radius search.
struct Ends {
    /// `(point, run)`, an endpoint's index being `2 * run` for its start and `2 * run + 1` for
    /// its end.
    points: Vec<Point>,
    by_x: Vec<usize>,
}

impl Ends {
    fn new(runs: &[Vec<Point>]) -> Ends {
        let points: Vec<Point> = runs.iter().flat_map(|r| [r[0], r[r.len() - 1]]).collect();
        let mut by_x: Vec<usize> = (0..points.len()).collect();
        by_x.sort_by(|a, b| points[*a].0.total_cmp(&points[*b].0));
        Ends { points, by_x }
    }

    /// `findNeighbours`: the nearest run other than `run` with an end within `epsilon` of `p`
    /// that isn't consumed yet, ties going to the lower endpoint index. Like the k-d tree's
    /// radius search, the distance must be under `epsilon`.
    fn available(&self, run: usize, p: Point, epsilon: f64, consumed: &[bool]) -> Option<usize> {
        let lo = self
            .by_x
            .partition_point(|&k| self.points[k].0 < p.0 - epsilon);
        let mut best: Option<(f64, usize)> = None;
        for &k in &self.by_x[lo..] {
            let q = self.points[k];
            if q.0 > p.0 + epsilon {
                break;
            }
            let candidate = k / 2;
            if candidate == run || consumed[candidate] {
                continue;
            }
            let d = (q.0 - p.0).powi(2) + (q.1 - p.1).powi(2);
            if d >= epsilon * epsilon {
                continue;
            }
            if best.is_none_or(|(bd, bk)| d < bd || (d == bd && k < bk)) {
                best = Some((d, k));
            }
        }
        best.map(|(_, k)| k / 2)
    }
}

/// `doConvertOutlineToPolygon`'s chaining of open shapes. Each run still unchained, in the
/// order given, seeds a contour; the contour grows at its back, then at its front, by the
/// nearest unchained run with an end within `epsilon`, and closes when its two ends come
/// within `epsilon`. Its points start at the first run's free end and take each run in turn,
/// turned to follow on; a closed contour's last point, within `epsilon` of the first, is
/// dropped. A contour of fewer than three points isn't closed.
pub fn chain_pieces(runs: &[Vec<Point>], epsilon: f64) -> Vec<Contour> {
    if runs.iter().any(|r| r.is_empty()) {
        let kept: Vec<usize> = (0..runs.len()).filter(|&i| !runs[i].is_empty()).collect();
        let sub: Vec<Vec<Point>> = kept.iter().map(|&i| runs[i].clone()).collect();
        let mut out = chain_pieces(&sub, epsilon);
        for c in &mut out {
            for p in &mut c.pieces {
                *p = kept[*p];
            }
        }
        return out;
    }
    let ends = Ends::new(runs);
    let start = |i: usize| runs[i][0];
    let end = |i: usize| runs[i][runs[i].len() - 1];
    let mut consumed = vec![false; runs.len()];
    let mut out = Vec::new();
    for seed in 0..runs.len() {
        if consumed[seed] {
            continue;
        }
        consumed[seed] = true;
        let mut chain = VecDeque::from([seed]);
        let (mut front, mut back) = (start(seed), end(seed));
        let mut closed = false;
        for forward in [true, false] {
            if closed {
                break;
            }
            let mut curr = if forward {
                chain[chain.len() - 1]
            } else {
                chain[0]
            };
            let mut prev = if forward { back } else { front };
            loop {
                if let Some(next) = ends.available(curr, prev, epsilon, &consumed) {
                    consumed[next] = true;
                    if forward {
                        chain.push_back(next);
                    } else {
                        chain.push_front(next);
                    }
                    prev = if closer_to_first(prev, start(next), end(next)) {
                        end(next)
                    } else {
                        start(next)
                    };
                    curr = next;
                    continue;
                }
                let other = if forward { front } else { back };
                if chain.len() > 1 && close_enough(prev, other, epsilon) {
                    closed = true;
                }
                if forward {
                    back = prev;
                } else {
                    front = prev;
                }
                break;
            }
        }

        // `free_end`: the first run's end that doesn't meet the second.
        let first = chain[0];
        let mut prev = match chain.get(1) {
            Some(&second) => {
                let gap = |p: Point| {
                    let d = |q: Point| (p.0 - q.0).powi(2) + (p.1 - q.1).powi(2);
                    d(start(second)).min(d(end(second)))
                };
                if gap(start(first)) <= gap(end(first)) {
                    end(first)
                } else {
                    start(first)
                }
            }
            None => start(first),
        };
        let mut points = vec![prev];
        for &i in &chain {
            let run = &runs[i];
            if closer_to_first(prev, start(i), end(i)) {
                points.extend_from_slice(&run[1..]);
                prev = end(i);
            } else {
                points.extend(run[..run.len() - 1].iter().rev());
                prev = start(i);
            }
        }
        let closed = points.len() > 3 && close_enough(points[0], points[points.len() - 1], epsilon);
        if closed {
            points.pop();
        }
        out.push(Contour {
            pieces: chain.into_iter().collect(),
            points,
            closed,
        });
    }
    out
}

/// Sorts closed rings into outlines and their holes: each outline's index with the indices
/// of its holes. A ring inside an odd number of others is a hole of the smallest ring around
/// it that is one level out.
pub fn nest(rings: &[Vec<Point>]) -> Vec<(usize, Vec<usize>)> {
    let depth: Vec<usize> = (0..rings.len())
        .map(|i| {
            (0..rings.len())
                .filter(|&j| j != i && !rings[i].is_empty() && contains(&rings[j], rings[i][0]))
                .count()
        })
        .collect();
    let mut outlines: Vec<(usize, Vec<usize>)> = (0..rings.len())
        .filter(|&i| depth[i].is_multiple_of(2))
        .map(|i| (i, Vec::new()))
        .collect();
    for i in 0..rings.len() {
        if depth[i].is_multiple_of(2) {
            continue;
        }
        if let Some((_, holes)) = outlines
            .iter_mut()
            .filter(|(j, _)| depth[*j] + 1 == depth[i] && contains(&rings[*j], rings[i][0]))
            .min_by(|a, b| area(&rings[a.0]).total_cmp(&area(&rings[b.0])))
        {
            holes.push(i);
        }
    }
    outlines
}

/// Whether a point is inside a ring (even-odd).
pub fn contains(ring: &[Point], p: Point) -> bool {
    if ring.is_empty() {
        return false;
    }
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

/// A ring's area, unsigned.
pub fn area(ring: &[Point]) -> f64 {
    if ring.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        sum += (ring[j].0 + ring[i].0) * (ring[j].1 - ring[i].1);
        j = i;
    }
    (sum / 2.0).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x0: f64, y0: f64, side: f64) -> Vec<Point> {
        vec![
            (x0, y0),
            (x0 + side, y0),
            (x0 + side, y0 + side),
            (x0, y0 + side),
        ]
    }

    #[test]
    fn runs_chain_into_a_ring_whichever_way_they_point() {
        let runs = vec![
            vec![(0.0, 0.0), (10.0, 0.0)],
            vec![(10.0, 10.0), (10.0, 0.01)],
            vec![(10.0, 10.0), (0.0, 10.0)],
            vec![(0.0, 10.0), (0.0, 0.0)],
        ];
        let chained = chain_runs(runs, 0.02);
        assert!(chained.open.is_empty());
        assert_eq!(chained.closed.len(), 1);
        assert_eq!(chained.closed[0].len(), 4);
    }

    #[test]
    fn a_gap_is_left_open() {
        let runs = vec![vec![(0.0, 0.0), (10.0, 0.0)], vec![(10.0, 1.0), (0.0, 1.0)]];
        let chained = chain_runs(runs, 0.02);
        assert!(chained.closed.is_empty());
        assert_eq!(chained.open.len(), 2);
    }

    #[test]
    fn a_ring_inside_another_is_its_hole() {
        let rings = vec![
            square(2.0, 2.0, 2.0),
            square(0.0, 0.0, 10.0),
            square(20.0, 0.0, 1.0),
        ];
        assert_eq!(nest(&rings), vec![(1, vec![0]), (2, vec![])]);
    }
}
