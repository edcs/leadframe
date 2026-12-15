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

    /// `Append( VECTOR2I )`.
    pub fn append(&mut self, p: Vector2I) {
        self.points.push(p);
        self.shapes.push((-1, -1));
    }

    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn set_closed(&mut self, closed: bool) {
        self.closed = closed;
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
