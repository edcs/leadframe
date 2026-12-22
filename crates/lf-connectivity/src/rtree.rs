// Ported from KiCad: pcbnew/connectivity/connectivity_rtree.h (CN_RTREE: BulkLoad, Query) @ 2608f6001b
// Deliberate differences: KiCad keeps one three-dimensional R*-tree with the layer as its first axis; this keeps a packed tree of boxes for each span of layers in use, its entries in the order of their centres along a Hilbert curve, and asks the ones that reach the layers asked about. Both give every entry whose layers and box overlap the query's, edges included, and no caller reads them in any order. A box is four `int` edges; one that would pass the range stops at its end, where KiCad's keeps its origin and clamps its size.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The spatial index of connectivity items, by layer and box.

use lf_geom::{Box2I, Vector2I};

/// How many entries or nodes share a parent.
const FANOUT: usize = 16;

/// A box by its edges, each inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bounds {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Bounds {
    pub fn of_point(p: Vector2I) -> Bounds {
        Bounds {
            x0: p.x,
            y0: p.y,
            x1: p.x,
            y1: p.y,
        }
    }

    /// The edges of `Shape::bbox`, where a size of `i32::MAX` has no end.
    pub fn of_box(b: &Box2I) -> Bounds {
        let far = |size: i32, edge: i32| if size == i32::MAX { i32::MAX } else { edge };
        Bounds {
            x0: b.origin.x,
            y0: b.origin.y,
            x1: far(b.size.x, b.right()),
            y1: far(b.size.y, b.bottom()),
        }
    }

    pub fn merge(self, o: Bounds) -> Bounds {
        Bounds {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    pub fn intersects(&self, o: &Bounds) -> bool {
        self.x0 <= o.x1 && o.x0 <= self.x1 && self.y0 <= o.y1 && o.y0 <= self.y1
    }

    pub fn contains(&self, p: Vector2I) -> bool {
        self.x0 <= p.x && p.x <= self.x1 && self.y0 <= p.y && p.y <= self.y1
    }
}

/// An item to index: the copper layer ordinals it spans, its box and its node.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry {
    pub start: u8,
    pub end: u8,
    pub bounds: Bounds,
    pub node: u32,
}

/// The entries of one span of layers.
#[derive(Debug, Clone)]
struct Span {
    start: u8,
    end: u8,
    entries: Vec<(Bounds, u32)>,
    /// The boxes over each run of `FANOUT` entries, then over each run of those, up to one.
    levels: Vec<Vec<Bounds>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CnRtree {
    spans: Vec<Span>,
}

impl CnRtree {
    /// `BulkLoad`.
    pub fn bulk_load(mut all: Vec<Entry>) -> CnRtree {
        all.sort_unstable_by_key(|e| (e.start, e.end, e.node));
        let spans = all
            .chunk_by(|a, b| (a.start, a.end) == (b.start, b.end))
            .map(|run| {
                let entries = run.iter().map(|e| (e.bounds, e.node)).collect();
                Span::pack(run[0].start, run[0].end, entries)
            })
            .collect();
        CnRtree { spans }
    }

    /// `Query`: every entry that spans one of the layers and whose box meets `bounds`.
    pub fn query(&self, bounds: &Bounds, start: u8, end: u8, visit: &mut impl FnMut(u32)) {
        for span in &self.spans {
            if span.start <= end && start <= span.end {
                span.visit(span.levels.len(), 0, bounds, visit);
            }
        }
    }
}

impl Span {
    /// Packs the entries in the order of their centres along a Hilbert curve over the span,
    /// so that each run of neighbours, at every level, lies close together.
    fn pack(start: u8, end: u8, mut entries: Vec<(Bounds, u32)>) -> Span {
        let reach = entries
            .iter()
            .map(|e| e.0)
            .reduce(Bounds::merge)
            .unwrap_or(Bounds::of_point(Vector2I::new(0, 0)));
        // Each centre as a cell of a 2^16 by 2^16 grid over the span.
        let cell = |lo: i32, hi: i32, at: i64| -> u32 {
            let (lo, size) = (2 * i64::from(lo), 2 * (i64::from(hi) - i64::from(lo)));
            if size == 0 {
                return 0;
            }
            ((at - lo) * i64::from(HILBERT_SIDE - 1) / size) as u32
        };
        let key = |b: &Bounds| {
            let x = cell(reach.x0, reach.x1, i64::from(b.x0) + i64::from(b.x1));
            let y = cell(reach.y0, reach.y1, i64::from(b.y0) + i64::from(b.y1));
            hilbert(x, y)
        };
        entries.sort_by_cached_key(|(b, node)| (key(b), *node));

        let cover = |boxes: &mut dyn Iterator<Item = Bounds>| {
            boxes.reduce(Bounds::merge).expect("a run is never empty")
        };
        let mut levels: Vec<Vec<Bounds>> = vec![
            entries
                .chunks(FANOUT)
                .map(|run| cover(&mut run.iter().map(|e| e.0)))
                .collect(),
        ];
        while let Some(last) = levels.last()
            && last.len() > 1
        {
            let next = last
                .chunks(FANOUT)
                .map(|run| cover(&mut run.iter().copied()))
                .collect();
            levels.push(next);
        }
        Span {
            start,
            end,
            entries,
            levels,
        }
    }

    /// Visits the children of node `at` of the level above `depth`.
    fn visit(&self, depth: usize, at: usize, bounds: &Bounds, visit: &mut impl FnMut(u32)) {
        let first = at * FANOUT;
        if depth == 0 {
            for (b, node) in self.entries.iter().skip(first).take(FANOUT) {
                if b.intersects(bounds) {
                    visit(*node);
                }
            }
            return;
        }
        let level = &self.levels[depth - 1];
        for (i, b) in level.iter().enumerate().skip(first).take(FANOUT) {
            if b.intersects(bounds) {
                self.visit(depth - 1, i, bounds, visit);
            }
        }
    }
}

/// The cells along each side of the grid [`hilbert`] orders.
const HILBERT_SIDE: u32 = 1 << 16;

/// The place of the cell `(x, y)` along a Hilbert curve through a grid of `HILBERT_SIDE` cells
/// a side.
fn hilbert(mut x: u32, mut y: u32) -> u64 {
    let n = HILBERT_SIDE;
    let mut d = 0_u64;
    let mut s = n / 2;
    while s > 0 {
        let rx = u32::from(x & s > 0);
        let ry = u32::from(y & s > 0);
        d += u64::from(s) * u64::from(s) * u64::from((3 * rx) ^ ry);
        // Turn the quadrant so the curve runs on through it.
        if ry == 0 {
            if rx == 1 {
                x = n - 1 - x;
                y = n - 1 - y;
            }
            std::mem::swap(&mut x, &mut y);
        }
        s /= 2;
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repeatable run of numbers.
    fn numbers() -> impl FnMut(i32) -> i32 {
        let mut state = 12_345_u64;
        move |below| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) % below as u64) as i32
        }
    }

    #[test]
    fn a_query_finds_what_a_search_of_every_entry_does() {
        let mut next = numbers();
        let mut bounds = || {
            let (x, y) = (next(1000), next(1000));
            Bounds::of_box(&Box2I::new(
                Vector2I::new(x, y),
                Vector2I::new(next(60), next(60)),
            ))
        };
        let spans = [(0, 0), (31, 31), (0, 31), (1, 3)];
        for count in [0, 1, 15, 16, 17, 300, 5000] {
            let entries: Vec<Entry> = (0..count)
                .map(|n| Entry {
                    start: spans[n as usize % 4].0,
                    end: spans[n as usize % 4].1,
                    bounds: bounds(),
                    node: n,
                })
                .collect();
            let tree = CnRtree::bulk_load(entries.clone());
            let mut found_any = 0;
            for (start, end) in [(0, 0), (2, 2), (0, 31), (31, 31), (4, 9)] {
                let ask = bounds();
                let mut found = Vec::new();
                tree.query(&ask, start, end, &mut |n| found.push(n));
                found.sort_unstable();
                let expected: Vec<u32> = entries
                    .iter()
                    .filter(|e| e.start <= end && start <= e.end && e.bounds.intersects(&ask))
                    .map(|e| e.node)
                    .collect();
                assert_eq!(found, expected, "{count} entries, layers {start} to {end}");
                found_any += found.len();
            }
            assert!(count < 5000 || found_any > 0);
        }
    }

    /// Along the curve, each cell is next to the one before it, and every cell is visited.
    #[test]
    fn the_hilbert_curve_steps_from_cell_to_neighbouring_cell() {
        let side = 64_u32;
        let shift = HILBERT_SIDE / side;
        let mut cells: Vec<(u64, u32, u32)> = (0..side)
            .flat_map(|x| (0..side).map(move |y| (x, y)))
            .map(|(x, y)| (hilbert(x * shift, y * shift), x, y))
            .collect();
        cells.sort_unstable();
        cells.dedup_by_key(|c| c.0);
        assert_eq!(cells.len(), (side * side) as usize);
        for pair in cells.windows(2) {
            let (dx, dy) = (pair[0].1.abs_diff(pair[1].1), pair[0].2.abs_diff(pair[1].2));
            assert_eq!(dx + dy, 1, "{pair:?}");
        }
    }

    #[test]
    fn boxes_that_share_an_edge_meet() {
        let square = |x: i32, y: i32| {
            Bounds::of_box(&Box2I::new(Vector2I::new(x, y), Vector2I::new(10, 10)))
        };
        assert!(square(0, 0).intersects(&square(10, 10)));
        assert!(!square(0, 0).intersects(&square(11, 0)));
    }

    #[test]
    fn a_box_with_no_end_reaches_the_end_of_the_range() {
        let wide = Box2I::new(Vector2I::new(-2_000_000_000, 0), Vector2I::new(i32::MAX, 5));
        assert_eq!(Bounds::of_box(&wide).x1, i32::MAX);
        assert_eq!(Bounds::of_box(&wide).y1, 5);
    }
}
