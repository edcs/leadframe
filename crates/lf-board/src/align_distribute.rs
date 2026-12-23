// Ported from KiCad: pcbnew/tools/align_distribute_tool.cpp (ALIGN_DISTRIBUTE_TOOL::selectTarget, AlignTop, AlignBottom, doAlignLeft, doAlignRight, AlignCenterX, AlignCenterY, doDistributeGaps, doDistributeCenters), libs/kimath/src/geometry/distribute.cpp (GetDeltasForDistributeByGaps, GetDeltasForDistributeByPoints) @ 717864d
// Deliberate differences: the target is the extreme item (a locked one first), never the item under the cursor, which Leadframe has none of. The sorts are stable, so items that tie keep the order they were given in, where `std::sort` leaves ties in any order. Sums are worked in 64 bits.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The moves the editor's Align and Distribute commands make, from each item's box.

use lf_geom::{Box2I, Vector2I};

use crate::ItemId;

/// The edge or centre line an alignment lines items up on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alignment {
    Top,
    Bottom,
    Left,
    Right,
    /// The centres' X: items line up on a vertical line.
    CenterX,
    /// The centres' Y: items line up on a horizontal line.
    CenterY,
}

/// How a distribution spaces items out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distribution {
    HorizontalCenters,
    HorizontalGaps,
    VerticalCenters,
    VerticalGaps,
}

impl Alignment {
    /// The alignment's name in the interface: `top`, `bottom`, `left`, `right`, `center_x` or
    /// `center_y`.
    pub fn from_name(name: &str) -> Option<Alignment> {
        Some(match name {
            "top" => Alignment::Top,
            "bottom" => Alignment::Bottom,
            "left" => Alignment::Left,
            "right" => Alignment::Right,
            "center_x" => Alignment::CenterX,
            "center_y" => Alignment::CenterY,
            _ => return None,
        })
    }

    /// The coordinate of the box the alignment lines up.
    fn value(self, b: &Box2I) -> i32 {
        match self {
            Alignment::Top => b.origin.y,
            Alignment::Bottom => b.bottom(),
            Alignment::Left => b.origin.x,
            Alignment::Right => b.right(),
            Alignment::CenterX => b.center().x,
            Alignment::CenterY => b.center().y,
        }
    }

    /// Whether the extreme item is the one with the largest value: bottom and right sort
    /// greatest first, the others least first.
    fn greatest_first(self) -> bool {
        matches!(self, Alignment::Bottom | Alignment::Right)
    }

    fn vertical(self) -> bool {
        matches!(
            self,
            Alignment::Top | Alignment::Bottom | Alignment::CenterY
        )
    }
}

impl Distribution {
    /// The distribution's name in the interface: `horizontal_centers`, `horizontal_gaps`,
    /// `vertical_centers` or `vertical_gaps`.
    pub fn from_name(name: &str) -> Option<Distribution> {
        Some(match name {
            "horizontal_centers" => Distribution::HorizontalCenters,
            "horizontal_gaps" => Distribution::HorizontalGaps,
            "vertical_centers" => Distribution::VerticalCenters,
            "vertical_gaps" => Distribution::VerticalGaps,
            _ => return None,
        })
    }
}

fn along(x_axis: bool, d: i32) -> Vector2I {
    if x_axis {
        Vector2I::new(d, 0)
    } else {
        Vector2I::new(0, d)
    }
}

fn to_i32(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// The moves an alignment makes: each of `items` (the unlocked ones, with their boxes) by the
/// difference between its edge or centre and the target's. The target is the extreme of the
/// `locked` items if there are any, which never move, else the extreme of `items`
/// (`selectTarget`). Gives every item of `items`, in sorted order, with its move, zero
/// included; the caller drops those the editor skips.
pub fn align_moves(
    items: &[(ItemId, Box2I)],
    locked: &[(ItemId, Box2I)],
    to: Alignment,
) -> Vec<(ItemId, Vector2I)> {
    let sorted = |list: &[(ItemId, Box2I)]| {
        let mut list = list.to_vec();
        if to.greatest_first() {
            list.sort_by_key(|(_, b)| std::cmp::Reverse(to.value(b)));
        } else {
            list.sort_by_key(|(_, b)| to.value(b));
        }
        list
    };
    let items = sorted(items);
    let locked = sorted(locked);
    let Some((_, target)) = locked.first().or(items.first()) else {
        return Vec::new();
    };
    let target = to.value(target);
    items
        .iter()
        .map(|(id, b)| {
            let d = to_i32(i64::from(target) - i64::from(to.value(b)));
            let delta = if to.vertical() {
                Vector2I::new(0, d)
            } else {
                Vector2I::new(d, 0)
            };
            (*id, delta)
        })
        .collect()
}

/// The moves a distribution makes: the items between the first and the last, once sorted,
/// each by its delta, only those that move. Fewer than three items make none.
pub fn distribute_moves(items: &[(ItemId, Box2I)], by: Distribution) -> Vec<(ItemId, Vector2I)> {
    if items.len() < 3 {
        return Vec::new();
    }
    let mut items = items.to_vec();
    let (x_axis, gaps) = match by {
        Distribution::HorizontalCenters => (true, false),
        Distribution::HorizontalGaps => (true, true),
        Distribution::VerticalCenters => (false, false),
        Distribution::VerticalGaps => (false, true),
    };
    let deltas = if gaps {
        // `doDistributeGaps`: by start, then the spans.
        let span = |b: &Box2I| {
            if x_axis {
                (b.origin.x, b.right())
            } else {
                (b.origin.y, b.bottom())
            }
        };
        items.sort_by_key(|(_, b)| span(b).0);
        let spans: Vec<(i32, i32)> = items.iter().map(|(_, b)| span(b)).collect();
        deltas_for_distribute_by_gaps(&spans)
    } else {
        let centre = |b: &Box2I| if x_axis { b.center().x } else { b.center().y };
        items.sort_by_key(|(_, b)| centre(b));
        let centres: Vec<i32> = items.iter().map(|(_, b)| centre(b)).collect();
        deltas_for_distribute_by_points(&centres)
    };
    items[1..items.len() - 1]
        .iter()
        .zip(&deltas[1..])
        .filter(|(_, d)| **d != 0)
        .map(|((id, _), d)| (*id, along(x_axis, *d)))
        .collect()
}

/// `KiROUND`: to the nearest integer, halves away from zero.
fn ki_round(v: f64) -> i64 {
    v.round() as i64
}

/// `GetDeltasForDistributeByGaps`: for items given as (start, end) spans, sorted by start, the
/// move of each that leaves equal gaps between them. The first and last don't move.
pub fn deltas_for_distribute_by_gaps(spans: &[(i32, i32)]) -> Vec<i32> {
    let mut deltas = vec![0; spans.len()];
    if spans.len() < 3 {
        return deltas;
    }
    let (first, last) = (spans[0], spans[spans.len() - 1]);
    let total_space = i64::from(last.0) - i64::from(first.1);
    let mut total_gap = total_space;
    for &(start, end) in &spans[1..spans.len() - 1] {
        total_gap -= i64::from(end) - i64::from(start);
    }
    let per_item_gap = total_gap as f64 / (spans.len() - 1) as f64;
    let mut target = i64::from(first.1);
    for (i, &(start, end)) in spans.iter().enumerate().take(spans.len() - 1).skip(1) {
        let accumulated = i as f64 * per_item_gap;
        deltas[i] = to_i32(target - i64::from(start) + ki_round(accumulated));
        target += i64::from(end) - i64::from(start);
    }
    deltas
}

/// `GetDeltasForDistributeByPoints`: for sorted positions, the move of each that spaces them
/// evenly. The first and last don't move.
pub fn deltas_for_distribute_by_points(positions: &[i32]) -> Vec<i32> {
    let mut deltas = vec![0; positions.len()];
    if positions.len() < 3 {
        return deltas;
    }
    let start = i64::from(positions[0]);
    let total = i64::from(positions[positions.len() - 1]) - start;
    let gap = total as f64 / (positions.len() - 1) as f64;
    for (i, &p) in positions
        .iter()
        .enumerate()
        .take(positions.len() - 1)
        .skip(1)
    {
        let target = start + ki_round(i as f64 * gap);
        deltas[i] = to_i32(target - i64::from(p));
    }
    deltas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kiid;

    fn id(n: u8) -> ItemId {
        Kiid::from_bytes([n; 16])
    }

    fn b(x0: i32, y0: i32, x1: i32, y1: i32) -> Box2I {
        Box2I::new(Vector2I::new(x0, y0), Vector2I::new(x1 - x0, y1 - y0))
    }

    #[test]
    fn gaps_come_out_even_without_stacking_rounding() {
        // Spans 0..10, 11..13, 14..15, 30..40: 20 of space less 3 of items is 17 over 3 gaps.
        let d = deltas_for_distribute_by_gaps(&[(0, 10), (11, 13), (14, 15), (30, 40)]);
        // 10 + round(5.667) = 16 for the second; 16 + 2 - 14 + ... : 12 + round(11.333) = 23.
        assert_eq!(d, vec![0, 16 - 11, 23 - 14, 0]);
    }

    #[test]
    fn points_round_halves_away_from_zero() {
        assert_eq!(
            deltas_for_distribute_by_points(&[0, 0, 0, 5]),
            vec![0, 2, 3, 0]
        );
        // A gap of 2.5 puts the middle at 3 from the start, and of -2.5 at -3.
        assert_eq!(deltas_for_distribute_by_points(&[0, 0, 5]), vec![0, 3, 0]);
        assert_eq!(deltas_for_distribute_by_points(&[0, 0, -5]), vec![0, -3, 0]);
    }

    #[test]
    fn a_locked_item_is_the_target_and_stays() {
        let items = [(id(1), b(0, 10, 5, 20)), (id(2), b(10, 0, 15, 5))];
        let locked = [(id(3), b(20, 30, 25, 40))];
        let moves = align_moves(&items, &locked, Alignment::Top);
        assert_eq!(
            moves,
            vec![(id(2), Vector2I::new(0, 30)), (id(1), Vector2I::new(0, 20))]
        );
        let moves = align_moves(&items, &[], Alignment::Right);
        assert_eq!(
            moves,
            vec![(id(2), Vector2I::new(0, 0)), (id(1), Vector2I::new(10, 0))]
        );
    }

    #[test]
    fn the_outer_items_keep_their_places() {
        let items = [
            (id(1), b(100, 0, 110, 1)),
            (id(2), b(0, 0, 10, 1)),
            (id(3), b(20, 0, 30, 1)),
        ];
        let moves = distribute_moves(&items, Distribution::HorizontalCenters);
        assert_eq!(moves, vec![(id(3), Vector2I::new(30, 0))]);
        assert!(distribute_moves(&items[..2], Distribution::HorizontalGaps).is_empty());
    }
}
