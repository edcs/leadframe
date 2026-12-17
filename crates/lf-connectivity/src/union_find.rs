// Ported from KiCad: libs/core/include/core/union_find.h (KI_UNION_FIND) @ 2608f6001b
// Deliberate differences: it isn't shared between threads, so its parents aren't atomic and no link is ever lost to another thread. `Reset`, `Size` and `Find`, which nothing calls, aren't here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Disjoint sets over a range of indices. Each tree's root is its smallest index.

pub(crate) struct UnionFind {
    parent: Vec<u32>,
    components: usize,
}

impl UnionFind {
    /// `count` sets of one element.
    pub fn new(count: usize) -> UnionFind {
        let count = u32::try_from(count).expect("a node's index is a u32");
        UnionFind {
            parent: (0..count).collect(),
            components: count as usize,
        }
    }

    /// `ComponentCount`: how many sets are left.
    pub fn component_count(&self) -> usize {
        self.components
    }

    /// `Connected`: whether one set holds both. Shortens the paths to it, which KiCad's doesn't.
    pub fn connected(&mut self, a: u32, b: u32) -> bool {
        self.find_compress(a) == self.find_compress(b)
    }

    /// `Unite`: merges the sets that hold `a` and `b`. False when they are one already.
    pub fn unite(&mut self, a: u32, b: u32) -> bool {
        let (mut u, mut v) = (a, b);
        let (mut pu, mut pv) = (self.parent[u as usize], self.parent[v as usize]);
        while pu != pv {
            // Work on the side with the larger parent, so that a root always links downwards.
            if pu < pv {
                std::mem::swap(&mut u, &mut v);
                std::mem::swap(&mut pu, &mut pv);
            }
            if u == pu {
                self.parent[u as usize] = pv;
                self.components -= 1;
                return true;
            }
            // Lift `u` one level and climb.
            self.parent[u as usize] = self.parent[pu as usize];
            u = pu;
            pu = self.parent[u as usize];
        }
        false
    }

    /// `FindCompress`: the smallest index in the set that holds `x`. Shortens the path to it.
    pub fn find_compress(&mut self, x: u32) -> u32 {
        let mut x = x;
        let mut p = self.parent[x as usize];
        while p != x {
            let grandparent = self.parent[p as usize];
            self.parent[x as usize] = grandparent;
            x = p;
            p = grandparent;
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(sets: &mut UnionFind) -> Vec<u32> {
        let count = sets.parent.len() as u32;
        (0..count).map(|x| sets.find_compress(x)).collect()
    }

    #[test]
    fn the_smallest_index_stands_for_the_set() {
        let mut sets = UnionFind::new(7);
        for (a, b, merged) in [
            (5, 3, true),
            (3, 5, false),
            (6, 5, true),
            (1, 4, true),
            (2, 2, false),
        ] {
            assert_eq!(sets.unite(a, b), merged);
        }
        assert_eq!(sets.component_count(), 4);
        assert!(sets.connected(3, 6) && !sets.connected(3, 4));
        assert_eq!(roots(&mut sets), [0, 1, 2, 3, 1, 3, 3]);
        sets.unite(4, 6);
        assert_eq!(roots(&mut sets), [0, 1, 2, 1, 1, 1, 1]);
    }

    #[test]
    fn a_long_chain_is_one_set_in_any_order() {
        const LENGTH: u32 = 200_000;
        let up: Vec<u32> = (1..LENGTH).collect();
        let down: Vec<u32> = up.iter().rev().copied().collect();
        let odd_first: Vec<u32> = (1..LENGTH)
            .step_by(2)
            .chain((2..LENGTH).step_by(2))
            .collect();
        for order in [up, down, odd_first] {
            let mut sets = UnionFind::new(LENGTH as usize);
            for x in order {
                sets.unite(x - 1, x);
            }
            assert!(roots(&mut sets).iter().all(|r| *r == 0));
        }
    }
}
