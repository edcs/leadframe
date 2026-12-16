// Ported from KiCad: libs/kimath/src/convert_shape_list_to_polygon.cpp (ConvertOutlineToPolygon: chaining pieces end to end within an epsilon, and sorting closed outlines into outlines and holes) @ 2608f6001b
// Deliberate differences: pieces come in already flattened, as runs of points, rather than as PCB_SHAPEs whose arcs stay arcs. A run is chained to whichever loose run has an end near its last point, in the order they were given, not by KiCad's nearest-end search. Holes are found by containment (a ring inside an odd number of others is a hole of the smallest ring that holds it), not by building the polygon set and its boolean operations. A ring is never checked for crossing itself.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Chaining outline pieces into closed rings, and sorting rings into outlines and holes: for
//! a footprint's courtyard here, and for the board outline.

use lf_geom::flatten::Point;

/// Rings made by chaining runs of points end to end, and the runs that wouldn't close.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chained {
    /// Closed rings; the last point isn't repeated.
    pub closed: Vec<Vec<Point>>,
    /// What was left over: each a run whose ends meet nothing within the epsilon.
    pub open: Vec<Vec<Point>>,
}

/// Chains open runs whose ends lie within `epsilon` of each other into closed rings. A run
/// is turned round when its far end is the one that meets.
pub fn chain_runs(mut runs: Vec<Vec<Point>>, epsilon: f64) -> Chained {
    let near = |a: Point, b: Point| (a.0 - b.0).hypot(a.1 - b.1) <= epsilon;
    let mut out = Chained::default();
    runs.retain(|r| !r.is_empty());
    while let Some(mut run) = runs.pop() {
        loop {
            let (first, last) = (run[0], run[run.len() - 1]);
            if run.len() > 2 && near(first, last) {
                run.pop();
                out.closed.push(run);
                break;
            }
            let next = runs
                .iter()
                .position(|p| near(p[0], last) || near(p[p.len() - 1], last));
            let Some(k) = next else {
                out.open.push(run);
                break;
            };
            let mut piece = runs.swap_remove(k);
            if !near(piece[0], last) {
                piece.reverse();
            }
            run.extend_from_slice(&piece[1..]);
        }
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
