// Ported from KiCad: libs/kimath/include/geometry/shape_line_chain.h, libs/kimath/include/geometry/shape_poly_set.h, libs/kimath/include/geometry/shape_arc.h @ 2608f6001b
// Deliberate differences: Data only: no boolean operations, triangulation, hashing or queries. Arcs are stored as start, mid and end.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Line chains and polygon sets as plain data.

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
        ShapeLineChain {
            points,
            shapes,
            arcs: Vec::new(),
            closed,
            width: 0,
        }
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
    fn is_arc_segment(&self, segment: usize) -> bool {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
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
}
