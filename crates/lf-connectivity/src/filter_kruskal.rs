// Ported from KiCad: libs/core/include/core/filter_kruskal.h (KI_MST::FilterKruskal), qa/tests/common/test_filter_kruskal.cpp @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lightest set of edges that joins a graph, by Filter-Kruskal.

use std::cmp::Ordering;

use crate::union_find::UnionFind;

/// `KRUSKAL_THRESHOLD`: no more edges than this are sorted and scanned, not split again.
const KRUSKAL_THRESHOLD: usize = 1024;

/// `FilterKruskal`: gives `emit` the edges of a minimum spanning forest, lightest first, and
/// says how many there were. `edges` is put in another order.
///
/// `forest` may hold joined pairs already, which makes the edges they imply useless. `order` must
/// tell any two edges apart, not only their weights, or the tree depends on how the edges came.
/// `ends` gives the places of an edge's ends in `forest`.
pub(crate) fn filter_kruskal<E>(
    edges: &mut [E],
    forest: &mut UnionFind,
    order: &impl Fn(&E, &E) -> Ordering,
    ends: &impl Fn(&E) -> (u32, u32),
    emit: &mut impl FnMut(&E),
) -> usize {
    // Nothing later can be selected once everything is joined.
    if edges.is_empty() || forest.component_count() == 1 {
        return 0;
    }
    if edges.len() <= KRUSKAL_THRESHOLD {
        edges.sort_unstable_by(order);
        let mut emitted = 0;
        for edge in &*edges {
            let (u, v) = ends(edge);
            if forest.unite(u, v) {
                emit(edge);
                emitted += 1;
            }
        }
        return emitted;
    }
    // The median, with the lighter edges ahead of it, so both halves shrink.
    let mid = edges.len() / 2;
    edges.select_nth_unstable_by(mid, order);
    let (light, heavy) = edges.split_at_mut(mid);
    let emitted = filter_kruskal(light, forest, order, ends, emit);
    if forest.component_count() == 1 {
        return emitted;
    }
    // An edge whose ends are joined closes a cycle, so nothing needs to sort it.
    let mut kept = 0;
    for i in 0..heavy.len() {
        let (u, v) = ends(&heavy[i]);
        if !forest.connected(u, v) {
            heavy.swap(i, kept);
            kept += 1;
        }
    }
    emitted + filter_kruskal(&mut heavy[..kept], forest, order, ends, emit)
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Edge {
        u: u32,
        v: u32,
        weight: i64,
    }

    const fn edge(u: u32, v: u32, weight: i64) -> Edge {
        Edge { u, v, weight }
    }

    fn order(a: &Edge, b: &Edge) -> Ordering {
        (a.weight, a.u, a.v).cmp(&(b.weight, b.u, b.v))
    }

    /// The same for an edge given either way round.
    fn canonical(e: &Edge) -> (i64, u32, u32) {
        (e.weight, e.u.min(e.v), e.u.max(e.v))
    }

    /// A repeatable run of numbers below a limit.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, limit: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % limit
        }

        fn edges(&mut self, nodes: usize, count: usize, weights: usize) -> Vec<Edge> {
            (0..count)
                .map(|_| {
                    let (u, v) = (self.below(nodes) as u32, self.below(nodes) as u32);
                    edge(u, v, self.below(weights) as i64)
                })
                .collect()
        }
    }

    fn forest(nodes: usize, seeds: &[(u32, u32)]) -> UnionFind {
        let mut forest = UnionFind::new(nodes);
        for (a, b) in seeds {
            forest.unite(*a, *b);
        }
        forest
    }

    /// Plain sort-then-scan Kruskal, which Filter-Kruskal must agree with on every input.
    fn plain(edges: &[Edge], nodes: usize, seeds: &[(u32, u32)]) -> Vec<Edge> {
        let mut forest = forest(nodes, seeds);
        let mut edges = edges.to_vec();
        edges.sort_by(order);
        edges.retain(|e| forest.unite(e.u, e.v));
        edges
    }

    fn filtered(
        edges: &[Edge],
        nodes: usize,
        seeds: &[(u32, u32)],
        order: impl Fn(&Edge, &Edge) -> Ordering,
    ) -> Vec<Edge> {
        let mut tree = Vec::new();
        let count = filter_kruskal(
            &mut edges.to_vec(),
            &mut forest(nodes, seeds),
            &order,
            &|e| (e.u, e.v),
            &mut |e| tree.push(*e),
        );
        assert_eq!(count, tree.len());
        tree
    }

    /// The edges and their order are those of plain Kruskal, not only their total weight.
    fn check(edges: &[Edge], nodes: usize, seeds: &[(u32, u32)]) {
        assert_eq!(
            filtered(edges, nodes, seeds, order),
            plain(edges, nodes, seeds)
        );
    }

    #[test]
    fn matches_plain_kruskal() {
        // The sizes are on both sides of the threshold.
        let mut next = Numbers(555);
        let mut large = 0;
        for _ in 0..60 {
            let nodes = 2 + next.below(2000);
            let count = next.below(5 * nodes);
            check(&next.edges(nodes, count, 100_000), nodes, &[]);
            large += usize::from(count > KRUSKAL_THRESHOLD);
        }
        assert!((10..50).contains(&large), "{large}");
    }

    #[test]
    fn all_weights_equal() {
        let mut next = Numbers(12);
        for _ in 0..8 {
            let nodes = 500 + next.below(2000);
            check(&next.edges(nodes, 5 * nodes, 1), nodes, &[]);
        }
    }

    #[test]
    fn few_distinct_weights() {
        let mut next = Numbers(606);
        for _ in 0..8 {
            let nodes = 1000 + next.below(1500);
            check(&next.edges(nodes, 6 * nodes, 2), nodes, &[]);
        }
    }

    #[test]
    fn a_disconnected_graph_gives_a_forest() {
        const NODES: usize = 4000;
        const ISLAND: usize = NODES / 8;
        let mut next = Numbers(808);
        let mut edges = next.edges(ISLAND, 20_000, 1000);
        for e in &mut edges {
            let island = (next.below(8) * ISLAND) as u32;
            e.u += island;
            e.v += island;
        }
        check(&edges, NODES, &[]);
    }

    #[test]
    fn honours_a_seeded_forest() {
        const NODES: usize = 3000;
        let mut next = Numbers(909);
        let seeds: Vec<(u32, u32)> = (0..2000)
            .map(|_| (next.below(NODES) as u32, next.below(NODES) as u32))
            .collect();
        check(&next.edges(NODES, 15_000, 5000), NODES, &seeds);
    }

    #[test]
    fn the_selection_is_reproducible() {
        let edges = Numbers(246).edges(5000, 25_000, 50);
        let first = filtered(&edges, 5000, &[], order);
        for _ in 0..4 {
            assert_eq!(filtered(&edges, 5000, &[], order), first);
        }
    }

    #[test]
    fn the_selection_ignores_input_order_and_direction() {
        const NODES: usize = 4000;
        let mut next = Numbers(1357);
        let mut edges = next.edges(NODES, 20_000, 40);
        let select = |edges: &[Edge]| -> Vec<(i64, u32, u32)> {
            let tree = filtered(edges, NODES, &[], |a, b| canonical(a).cmp(&canonical(b)));
            tree.iter().map(canonical).collect()
        };
        let expected = select(&edges);
        for _ in 0..8 {
            for i in (1..edges.len()).rev() {
                edges.swap(i, next.below(i + 1));
            }
            for e in &mut edges {
                if next.below(2) == 1 {
                    std::mem::swap(&mut e.u, &mut e.v);
                }
            }
            assert_eq!(select(&edges), expected);
        }
    }

    #[test]
    fn degenerate_inputs() {
        check(&[], 1, &[]);
        check(&[], 0, &[]);
        check(&[edge(0, 1, 5)], 2, &[]);
        // A loop is never selected.
        let loops = [edge(0, 0, 1), edge(1, 1, 2), edge(0, 1, 3)];
        assert_eq!(filtered(&loops, 2, &[], order), [edge(0, 1, 3)]);
        // Of parallel edges only the lightest is.
        let parallel = [edge(0, 1, 9), edge(0, 1, 2), edge(0, 1, 7)];
        assert_eq!(filtered(&parallel, 2, &[], order), [edge(0, 1, 2)]);
    }
}
