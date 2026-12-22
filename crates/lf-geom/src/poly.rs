// Ported from KiCad: libs/kimath/include/geometry/shape_line_chain.h (SHAPE_LINE_CHAIN::Move), libs/kimath/src/geometry/shape_line_chain.cpp (SHAPE_LINE_CHAIN_BASE::PointInside, Rotate), libs/kimath/include/geometry/shape_poly_set.h, libs/kimath/src/geometry/shape_poly_set.cpp (SHAPE_POLY_SET::Move, Rotate), libs/kimath/include/geometry/shape_arc.h, libs/kimath/src/geometry/shape_arc.cpp (SHAPE_ARC::Move, Rotate) @ 717864d
// Deliberate differences: Data, with only the queries a dimension's knockout needs: `PointInside` with an accuracy of a nanometre or less, and the segments of a chain; no boolean operations, triangulation or hashing. Arcs are stored as start, mid and end, so turning one has no centre or angles to work out again.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Line chains and polygon sets as plain data.

use crate::angle::EdaAngle;
use crate::seg::Seg;
use crate::units::rescale_int;
use crate::vector::Vector2I;

/// `SHAPE_ARC` data: three points and a line width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShapeArc {
    pub start: Vector2I,
    pub mid: Vector2I,
    pub end: Vector2I,
    pub width: i32,
}

/// `SHAPE_LINE_CHAIN`: points, optional arcs and a closed flag.
///
/// `shapes[i]` is `(-1, -1)` for a plain point, or the index into `arcs` (and the other end
/// of that arc in the second slot) as in `m_shapes`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShapeLineChain {
    pub points: Vec<Vector2I>,
    pub shapes: Vec<(isize, isize)>,
    pub arcs: Vec<ShapeArc>,
    pub closed: bool,
    pub width: i32,
}

impl ShapeLineChain {
    pub fn new() -> Self {
        Self::default()
    }

    /// `SHAPE_LINE_CHAIN( const std::vector<VECTOR2I>&, bool )`.
    pub fn from_points(points: Vec<Vector2I>, closed: bool) -> Self {
        let shapes = vec![(-1, -1); points.len()];
        let mut chain = ShapeLineChain {
            points,
            shapes,
            arcs: Vec::new(),
            closed: false,
            width: 0,
        };
        // The constructor calls `SetClosed( aClosed )`, which merges a repeated end point.
        chain.set_closed(closed);
        chain
    }

    /// Checks the invariants the fields must hold together: one shape per point, every arc
    /// index inside `arcs`, and a second shape end only on a point whose first end is set.
    pub fn check(&self) -> Result<(), String> {
        if self.shapes.len() != self.points.len() {
            return Err(format!(
                "{} shapes for {} points",
                self.shapes.len(),
                self.points.len()
            ));
        }
        for (i, &(first, second)) in self.shapes.iter().enumerate() {
            for index in [first, second] {
                if index < -1 || index >= self.arcs.len() as isize {
                    return Err(format!(
                        "point {i} names arc {index}, but there are {} arcs",
                        self.arcs.len()
                    ));
                }
            }
            if first == -1 && second != -1 {
                return Err(format!("point {i} has a second arc end but no first"));
            }
        }
        Ok(())
    }

    /// `Append( VECTOR2I )`: a point equal to the last one is skipped.
    pub fn append(&mut self, p: Vector2I) {
        if self.points.last() != Some(&p) {
            self.points.push(p);
            self.shapes.push((-1, -1));
        }
    }

    /// `Append( const SHAPE_ARC& )`, without the polyline conversion: the arc contributes its
    /// start, mid and end points, and the stored arc keeps them. A start point equal to the
    /// last point is shared with it, as `Append( const SHAPE_LINE_CHAIN& )` shares it.
    pub fn append_arc(&mut self, mut arc: ShapeArc) {
        arc.width = 0;
        let index = self.arcs.len() as isize;
        self.arcs.push(arc);
        match self.points.last() {
            Some(last) if *last == arc.start => {
                let shape = self.shapes.last_mut().expect("one shape per point");
                if *shape == (-1, -1) {
                    shape.0 = index;
                } else {
                    shape.1 = index;
                }
            }
            _ => {
                self.points.push(arc.start);
                self.shapes.push((index, -1));
            }
        }
        for p in [arc.mid, arc.end] {
            self.points.push(p);
            self.shapes.push((index, -1));
        }
    }

    /// `ArcIndex( i )`: the arc point `i` belongs to, or `None` for a plain point. A point
    /// shared by two arcs belongs to the second.
    pub fn arc_index(&self, i: usize) -> Option<usize> {
        let (first, second) = self.shapes[i];
        let index = if second != -1 { second } else { first };
        usize::try_from(index).ok()
    }

    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    /// `SegmentCount`: one per pair of neighbouring points, and one more back to the start
    /// when the chain is closed.
    pub fn segment_count(&self) -> usize {
        match self.points.len() {
            0 => 0,
            n if self.closed => n,
            n => n - 1,
        }
    }

    /// `CSegment( i )`.
    pub fn segment(&self, i: usize) -> Seg {
        let n = self.points.len();
        Seg::new(self.points[i], self.points[(i + 1) % n])
    }

    /// `SHAPE_LINE_CHAIN_BASE::PointInside( aPt, 0 )`: whether a ray from `p` to the right
    /// crosses the closed chain an odd number of times. An open chain or one of fewer than
    /// three points holds nothing.
    pub fn point_inside(&self, p: Vector2I) -> bool {
        let n = self.points.len();
        if !self.closed || n < 3 {
            return false;
        }
        let mut inside = false;
        for i in 0..n {
            let p1 = self.points[i];
            let p2 = self.points[(i + 1) % n];
            let diff = p2 - p1;
            if diff.y == 0 {
                continue;
            }
            let d = rescale_int(diff.x, p.y.wrapping_sub(p1.y), diff.y);
            if ((p1.y >= p.y) != (p2.y >= p.y)) && (i64::from(p.x) - i64::from(p1.x) < i64::from(d))
            {
                inside = !inside;
            }
        }
        inside
    }

    /// `SHAPE_LINE_CHAIN::Rotate( aAngle, aCenter )`: every point, then every arc
    /// (`SHAPE_ARC::Rotate`).
    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        for p in &mut self.points {
            *p = p.rotate_about(center, angle);
        }
        for arc in &mut self.arcs {
            arc.start = arc.start.rotate_about(center, angle);
            arc.end = arc.end.rotate_about(center, angle);
            arc.mid = arc.mid.rotate_about(center, angle);
        }
    }

    /// Every point a move shifts: the chain's points, then each arc's start, middle and end.
    pub fn for_each_point_mut(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        self.points.iter_mut().for_each(&mut *f);
        for arc in &mut self.arcs {
            f(&mut arc.start);
            f(&mut arc.mid);
            f(&mut arc.end);
        }
    }

    /// `SHAPE_LINE_CHAIN::Move`: the points and the arcs (`SHAPE_ARC::Move`).
    pub fn move_by(&mut self, offset: Vector2I) {
        self.for_each_point_mut(&mut |p| *p = *p + offset);
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// `SetClosed`: the flag, then `mergeFirstLastPointIfNeeded`.
    pub fn set_closed(&mut self, closed: bool) {
        self.closed = closed;
        self.merge_first_last_point_if_needed();
    }

    /// `IsSharedPt`: a point where one arc ends and another starts.
    fn is_shared_pt(&self, i: usize) -> bool {
        self.shapes.get(i).is_some_and(|s| s.0 != -1 && s.1 != -1)
    }

    /// `ArcIndex`, with `-1` for `SHAPE_IS_PT`.
    fn arc_index_raw(&self, i: usize) -> isize {
        if self.is_shared_pt(i) {
            self.shapes[i].1
        } else {
            self.shapes[i].0
        }
    }

    /// `IsArcSegment`.
    pub(crate) fn is_arc_segment(&self, segment: usize) -> bool {
        let mut next = segment + 1;
        if next + 1 > self.shapes.len() {
            if next == self.shapes.len() && self.closed && self.is_shared_pt(0) {
                next = 0;
            } else {
                return false;
            }
        }
        self.shapes[segment] != (-1, -1) && self.arc_index_raw(segment) == self.shapes[next].0
    }

    /// `IsArcStart`.
    fn is_arc_start(&self, i: usize) -> bool {
        if !self.is_arc_segment(i) {
            return false;
        }
        if self.is_shared_pt(i) {
            return true;
        }
        usize::try_from(self.arc_index_raw(i))
            .ok()
            .and_then(|a| self.arcs.get(a))
            .is_some_and(|arc| arc.start == self.points[i])
    }

    /// `fixIndicesRotation`: turns the points until the first one starts an arc or is plain.
    fn fix_indices_rotation(&mut self) {
        if self.shapes.len() != self.points.len() || self.shapes.len() <= 1 {
            return;
        }
        let mut rotations = 0;
        while self.arc_index_raw(0) != -1 && !self.is_arc_start(0) {
            self.points.rotate_right(1);
            self.shapes.rotate_right(1);
            // Avoids an endless loop.
            if rotations > self.shapes.len() {
                return;
            }
            rotations += 1;
        }
    }

    /// `mergeFirstLastPointIfNeeded`: a closed chain whose last point repeats the first drops
    /// it, and an open chain that starts on a shared arc point repeats it at the end.
    fn merge_first_last_point_if_needed(&mut self) {
        if self.points.len() <= 1 {
            return;
        }
        if self.closed {
            if self.points.first() == self.points.last() {
                let last = self.shapes.len() - 1;
                if self.arc_index_raw(last) != -1 {
                    self.shapes[0].1 = self.shapes[0].0;
                    self.shapes[0].0 = self.arc_index_raw(last);
                }
                self.points.pop();
                self.shapes.pop();
                self.fix_indices_rotation();
            }
        } else if self.is_shared_pt(0) {
            // A duplicate point at the end.
            self.points.push(self.points[0]);
            self.shapes.push((self.shapes[0].0, -1));
            self.shapes[0].0 = self.shapes[0].1;
            self.shapes[0].1 = -1;
        }
    }

    pub fn clear(&mut self) {
        self.points.clear();
        self.shapes.clear();
        self.arcs.clear();
        self.closed = false;
    }
}

/// `POLYGON`: the first chain is the outline, the rest are holes.
pub type Polygon = Vec<ShapeLineChain>;

/// `SHAPE_POLY_SET` data: a list of polygons.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShapePolySet {
    pub polys: Vec<Polygon>,
}

impl ShapePolySet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn outline_count(&self) -> usize {
        self.polys.len()
    }

    /// `AddOutline`: start a new polygon and return its index.
    pub fn add_outline(&mut self, outline: ShapeLineChain) -> usize {
        self.polys.push(vec![outline]);
        self.polys.len() - 1
    }

    /// `AddHole` on polygon `outline`; returns the hole index.
    pub fn add_hole(&mut self, hole: ShapeLineChain, outline: usize) -> usize {
        let poly = &mut self.polys[outline];
        poly.push(hole);
        poly.len() - 2
    }

    pub fn hole_count(&self, outline: usize) -> usize {
        self.polys
            .get(outline)
            .map_or(0, |p| p.len().saturating_sub(1))
    }

    pub fn outline(&self, index: usize) -> &ShapeLineChain {
        &self.polys[index][0]
    }

    pub fn hole(&self, outline: usize, hole: usize) -> &ShapeLineChain {
        &self.polys[outline][hole + 1]
    }

    pub fn polygon(&self, index: usize) -> &Polygon {
        &self.polys[index]
    }

    pub fn is_empty(&self) -> bool {
        self.polys.is_empty()
    }

    /// Every point of every outline and hole a move shifts, arcs included.
    pub fn for_each_point_mut(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        for chain in self.polys.iter_mut().flatten() {
            chain.for_each_point_mut(f);
        }
    }

    /// `SHAPE_POLY_SET::Move`: every outline and hole.
    pub fn move_by(&mut self, offset: Vector2I) {
        self.for_each_point_mut(&mut |p| *p = *p + offset);
    }

    /// `SHAPE_POLY_SET::Rotate( aAngle, aCenter )`: every outline and hole.
    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        for chain in self.polys.iter_mut().flatten() {
            chain.rotate(angle, center);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    #[test]
    fn rotating_a_set_turns_its_arcs_with_their_points() {
        let mut chain = ShapeLineChain::new();
        chain.append(v(0, 0));
        chain.append_arc(ShapeArc {
            start: v(0, 0),
            mid: v(10, 10),
            end: v(20, 0),
            width: 0,
        });
        let mut set = ShapePolySet::new();
        set.add_outline(chain);
        set.rotate(EdaAngle::ANGLE_90, v(0, 0));
        let turned = set.outline(0);
        assert_eq!(turned.points, vec![v(0, 0), v(10, -10), v(0, -20)]);
        let arc = turned.arcs[0];
        assert_eq!(
            (arc.start, arc.mid, arc.end),
            (v(0, 0), v(10, -10), v(0, -20))
        );
    }

    #[test]
    fn an_arc_starting_at_the_last_point_shares_it() {
        let mut chain = ShapeLineChain::new();
        chain.append(v(0, 0));
        chain.append_arc(ShapeArc {
            start: v(0, 0),
            mid: v(5, 5),
            end: v(10, 0),
            width: 7,
        });
        assert_eq!(chain.point_count(), 3);
        assert_eq!(chain.arc_index(0), Some(0));
        assert_eq!(chain.arc_index(2), Some(0));
        assert_eq!(chain.arcs[0].width, 0);
    }

    #[test]
    fn a_second_arc_takes_the_shared_end_point() {
        let mut chain = ShapeLineChain::new();
        chain.append_arc(ShapeArc {
            start: v(0, 0),
            mid: v(5, 5),
            end: v(10, 0),
            width: 0,
        });
        chain.append_arc(ShapeArc {
            start: v(10, 0),
            mid: v(15, -5),
            end: v(20, 0),
            width: 0,
        });
        assert_eq!(chain.point_count(), 5);
        assert_eq!(chain.arc_index(2), Some(1));
        assert_eq!(chain.arc_index(1), Some(0));
    }

    #[test]
    fn a_point_inside_a_square_is_inside() {
        let square =
            ShapeLineChain::from_points(vec![v(0, 0), v(0, 10), v(10, 10), v(10, 0)], true);
        assert!(square.point_inside(v(5, 5)));
        assert!(!square.point_inside(v(15, 5)));
        assert_eq!(square.segment_count(), 4);
        assert_eq!(square.segment(3), Seg::new(v(10, 0), v(0, 0)));
    }

    #[test]
    fn a_point_equal_to_the_last_is_skipped() {
        let mut chain = ShapeLineChain::new();
        chain.append(v(1, 2));
        chain.append(v(1, 2));
        chain.append(v(3, 4));
        chain.append(v(3, 4));
        assert_eq!(chain.points, vec![v(1, 2), v(3, 4)]);
        assert_eq!(chain.shapes.len(), 2);
    }

    #[test]
    fn plain_points_have_no_arc() {
        let mut chain = ShapeLineChain::new();
        chain.append(v(1, 2));
        assert_eq!(chain.arc_index(0), None);
    }

    fn square(last: Vector2I) -> ShapeLineChain {
        ShapeLineChain::from_points(vec![v(0, 0), v(10, 0), v(10, 10), last], false)
    }

    /// Two arcs that meet at both ends: a closed loop given with its first point repeated.
    fn two_arc_loop() -> ShapeLineChain {
        let mut chain = ShapeLineChain::new();
        chain.append_arc(ShapeArc {
            start: v(0, 0),
            mid: v(5, 5),
            end: v(10, 0),
            width: 0,
        });
        chain.append_arc(ShapeArc {
            start: v(10, 0),
            mid: v(5, -5),
            end: v(0, 0),
            width: 0,
        });
        chain
    }

    #[test]
    fn closing_merges_a_last_point_that_repeats_the_first() {
        let mut chain = square(v(0, 0));
        chain.set_closed(true);
        assert!(chain.is_closed());
        assert_eq!(chain.points, vec![v(0, 0), v(10, 0), v(10, 10)]);
        assert_eq!(chain.shapes.len(), 3);
    }

    #[test]
    fn closing_keeps_a_last_point_that_differs_from_the_first() {
        let mut chain = square(v(0, 10));
        chain.set_closed(true);
        assert_eq!(chain.points.len(), 4);
        assert_eq!(chain.shapes.len(), 4);
    }

    #[test]
    fn closing_a_chain_of_one_point_changes_nothing() {
        let mut chain = ShapeLineChain::from_points(vec![v(1, 1)], false);
        chain.set_closed(true);
        assert_eq!(chain.points, vec![v(1, 1)]);
    }

    #[test]
    fn closing_a_closed_chain_again_merges_nothing_more() {
        let mut chain = square(v(0, 0));
        chain.set_closed(true);
        let once = chain.clone();
        chain.set_closed(true);
        assert_eq!(chain, once);
        // A closed chain made closed with a repeated point merges it, and only once.
        let mut chain =
            ShapeLineChain::from_points(vec![v(0, 0), v(4, 0), v(0, 0), v(0, 0)], false);
        chain.set_closed(true);
        assert_eq!(chain.points, vec![v(0, 0), v(4, 0), v(0, 0)]);
    }

    #[test]
    fn an_arc_that_ends_on_the_first_point_gives_it_the_arc_as_its_first_shape() {
        let mut chain = two_arc_loop();
        assert_eq!(chain.points.len(), 5);
        chain.set_closed(true);
        assert_eq!(chain.points, vec![v(0, 0), v(5, 5), v(10, 0), v(5, -5)]);
        // The first point is shared: it ends the second arc and starts the first.
        assert_eq!(chain.shapes, vec![(1, 0), (0, -1), (0, 1), (1, -1)]);
        assert_eq!(chain.arc_index(0), Some(0));
    }

    #[test]
    fn a_closed_chain_turns_until_it_starts_on_an_arc_start_or_a_plain_point() {
        // The first point is the middle of the arc, so it can't start the chain.
        let mut chain = ShapeLineChain {
            points: vec![v(5, 5), v(10, 0), v(5, -5), v(0, 0), v(5, 5)],
            shapes: vec![(0, -1), (0, -1), (-1, -1), (0, -1), (-1, -1)],
            arcs: vec![ShapeArc {
                start: v(0, 0),
                mid: v(5, 5),
                end: v(10, 0),
                width: 0,
            }],
            closed: false,
            width: 0,
        };
        chain.set_closed(true);
        assert_eq!(chain.points, vec![v(0, 0), v(5, 5), v(10, 0), v(5, -5)]);
        assert_eq!(chain.shapes, vec![(0, -1), (0, -1), (0, -1), (-1, -1)]);
    }

    #[test]
    fn opening_a_chain_that_starts_on_a_shared_point_repeats_it_at_the_end() {
        let mut chain = two_arc_loop();
        chain.set_closed(true);
        chain.set_closed(false);
        assert!(!chain.is_closed());
        assert_eq!(chain, two_arc_loop());
    }

    #[test]
    fn from_points_merges_a_repeated_end_point_when_closed() {
        let chain = ShapeLineChain::from_points(vec![v(0, 0), v(5, 0), v(5, 5), v(0, 0)], true);
        assert_eq!(chain.points, vec![v(0, 0), v(5, 0), v(5, 5)]);
        assert_eq!(chain.shapes.len(), 3);
        assert!(chain.is_closed());
        let open = ShapeLineChain::from_points(vec![v(0, 0), v(5, 0), v(0, 0)], false);
        assert_eq!(open.points.len(), 3);
    }

    #[test]
    fn check_accepts_chains_built_by_the_constructors() {
        assert_eq!(ShapeLineChain::new().check(), Ok(()));
        assert_eq!(square(v(0, 10)).check(), Ok(()));
        let mut closed = two_arc_loop();
        assert_eq!(closed.check(), Ok(()));
        closed.set_closed(true);
        assert_eq!(closed.check(), Ok(()));
    }

    #[test]
    fn check_rejects_unequal_lengths() {
        let mut chain = square(v(0, 10));
        chain.shapes.pop();
        assert!(chain.check().unwrap_err().contains("shapes for"));
    }

    #[test]
    fn check_rejects_an_arc_index_out_of_range() {
        let mut chain = square(v(0, 10));
        chain.shapes[1] = (0, -1);
        assert!(chain.check().unwrap_err().contains("names arc 0"));
        let mut chain = square(v(0, 10));
        chain.shapes[1] = (-2, -1);
        assert!(chain.check().is_err());
    }

    #[test]
    fn check_rejects_a_second_end_without_a_first() {
        let mut chain = two_arc_loop();
        chain.shapes[0] = (-1, 0);
        assert!(chain.check().unwrap_err().contains("second arc end"));
    }
}
