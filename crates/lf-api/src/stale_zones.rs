// Ported from KiCad: pcbnew/board_commit.cpp (BOARD_COMMIT::propagateDamage, and its calls in BOARD_COMMIT::Push) @ 2608f6001b
// Deliberate differences: KiCad works out the zones an edit damages only to refill them, and only with automatic refill on (off by default); Leadframe never refills, so it always works them out and marks their fills stale. The named-zone rule areas KiCad collects for DRC are left out, as there is no DRC. An item has a box here only when `lf_board::bounding_box` gives one, or it is a zone: a text, text box, dimension, footprint or group damages nothing itself, only through its children. The items whose net an edit spreads to, which `BOARD_COMMIT::Push` adds to the commit after it has worked out the damage, damage zones here as the edit's own items do: a zone's fill near copper whose net changed is out of date too. KiCad's undo and redo (`PutDataInPreviousState`) find no damaged zones; here they do, as for any commit, so a redo marks what its edit marked and an undo marks the zones near what it puts back.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The zones whose fills an edit leaves stale: those it changed, and those on a layer of copper
//! it changed whose box meets that copper's.

use std::collections::{BTreeSet, HashSet};

use lf_board::bounding_box::bounding_box;
use lf_board::{Board, BoardChild, BoardItem, Footprint, ItemId, LayerSet, PcbLayerId, Zone};
use lf_commit::Change;
use lf_geom::{Box2I, Vector2I};
use rustc_hash::{FxHashMap, FxHashSet};

/// The top-level zones of `board`, which edits can damage: `BOARD::Zones()`.
pub(crate) fn top_level_zones(board: &Board) -> BTreeSet<ItemId> {
    board
        .children
        .iter()
        .filter_map(|child| match child {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Zone(_))) => Some(*id),
            _ => None,
        })
        .collect()
}

/// Brings `zones`, the board's top-level zones, up to date after `changes` were applied.
pub(crate) fn follow_zones(zones: &mut BTreeSet<ItemId>, board: &Board, changes: &[Change]) {
    for change in changes {
        let was_zone = matches!(change.before, Some(BoardItem::Zone(_)));
        let is_zone = matches!(board.item(&change.id), Some(BoardItem::Zone(_)));
        if is_zone && footprint_of(board, &change.id).is_none() {
            zones.insert(change.id);
        } else if was_zone || is_zone {
            zones.remove(&change.id);
        }
    }
}

/// `propagateDamage` for every item `changes` added, removed or changed, before (from the
/// changes) and after (from `board`, which they were applied to): the zones whose fills the
/// edit leaves stale. `zones` are the board's top-level zones.
pub(crate) fn damaged_zones(
    board: &Board,
    zones: &BTreeSet<ItemId>,
    changes: &[Change],
) -> HashSet<ItemId> {
    damaged(board, zones, changes, true)
}

/// [`damaged_zones`]; with `kept_once` false, a footprint's kept children are visited before
/// and after too, as the tests compare.
fn damaged(
    board: &Board,
    zones: &BTreeSet<ItemId>,
    changes: &[Change],
    kept_once: bool,
) -> HashSet<ItemId> {
    let mut before_owner = FxHashMap::default();
    for change in changes {
        if let Some(item @ BoardItem::Footprint(fp)) = &change.before {
            for child in children(item) {
                before_owner.insert(child, &**fp);
            }
        }
    }
    let mut walk = Walk {
        board,
        before: changes
            .iter()
            .filter_map(|c| c.before.as_ref().map(|item| (c.id, item)))
            .collect(),
        before_owner,
        seen_before: FxHashSet::default(),
        seen_after: FxHashSet::default(),
        stale: HashSet::new(),
        damage: Vec::new(),
    };
    // A child a footprint kept through a change that left the footprint's own values alone,
    // and that didn't change itself, damages the same before as after: it is visited once.
    let changed: FxHashSet<ItemId> = changes.iter().map(|c| c.id).collect();
    for change in changes.iter().filter(|_| kept_once) {
        if let (Some(BoardItem::Footprint(before)), Some(BoardItem::Footprint(after))) =
            (&change.before, &change.after)
            && before.same_apart_from_children(after)
        {
            let kept: FxHashSet<&ItemId> = after.children().collect();
            walk.seen_before.extend(
                before
                    .children()
                    .filter(|id| kept.contains(id) && !changed.contains(*id)),
            );
        }
    }
    for change in changes {
        if let Some(item) = &change.before {
            let fp = walk
                .before_owner
                .get(&change.id)
                .copied()
                .or_else(|| footprint_of(board, &change.id));
            walk.visit(change.id, item, fp, Side::Before);
        }
        if change.after.is_some()
            && let Some(item) = board.item(&change.id)
        {
            let fp = footprint_of(board, &change.id);
            walk.visit(change.id, item, fp, Side::After);
        }
    }
    let Walk {
        mut stale, damage, ..
    } = walk;
    if !damage.is_empty() {
        for id in zones {
            let Some(BoardItem::Zone(zone)) = board.item(id) else {
                continue;
            };
            if zone.is_rule_area {
                continue;
            }
            let layers = zone.layer_set();
            let met: Vec<&Damage> = damage
                .iter()
                .filter(|d| d.layers.0 & layers.0 != 0)
                .collect();
            if met.is_empty() {
                continue;
            }
            if let Some(bbox) = zone_box(zone, None)
                && met.iter().any(|d| bbox.intersects(&d.bbox))
            {
                stale.insert(*id);
            }
        }
    }
    // A zone the edit removed has no fill left to be stale.
    stale.retain(|id| matches!(board.item(id), Some(BoardItem::Zone(_))));
    stale
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Before,
    After,
}

/// What an item damages: its box, on these layers.
struct Damage {
    bbox: Box2I,
    layers: LayerSet,
}

struct Walk<'a> {
    board: &'a Board,
    /// The states the changes replaced, by ID.
    before: FxHashMap<ItemId, &'a BoardItem>,
    /// The footprint each child of a replaced footprint belonged to, as it was.
    before_owner: FxHashMap<ItemId, &'a Footprint>,
    seen_before: FxHashSet<ItemId>,
    seen_after: FxHashSet<ItemId>,
    stale: HashSet<ItemId>,
    damage: Vec<Damage>,
}

impl<'a> Walk<'a> {
    /// `propagateDamage` of `item`, the state of `id` on `side`, whose footprint is `fp`.
    fn visit(&mut self, id: ItemId, item: &'a BoardItem, fp: Option<&'a Footprint>, side: Side) {
        let seen = match side {
            Side::Before => &mut self.seen_before,
            Side::After => &mut self.seen_after,
        };
        if !seen.insert(id) {
            return;
        }
        if matches!(item, BoardItem::Zone(_)) {
            self.stale.insert(id);
        }
        let child_fp = match item {
            BoardItem::Footprint(own) => Some(&**own),
            _ => fp,
        };
        for child in children(item) {
            let seen = match side {
                Side::Before => &self.seen_before,
                Side::After => &self.seen_after,
            };
            if seen.contains(&child) {
                continue;
            }
            let state = match side {
                Side::Before => self
                    .before
                    .get(&child)
                    .copied()
                    .or_else(|| self.board.item(&child)),
                Side::After => self.board.item(&child),
            };
            if let Some(state) = state {
                self.visit(child, state, child_fp, side);
            }
        }
        let bbox = match item {
            BoardItem::Zone(zone) => zone_box(zone, fp),
            // A footprint's shape is stored in the library frame, which `bounding_box` keeps.
            BoardItem::Shape(_) => bounding_box(self.board, item, None).and_then(|b| match fp {
                Some(fp) => placed_box(&b, fp),
                None => Some(b),
            }),
            _ => bounding_box(self.board, item, fp),
        };
        let Some(bbox) = bbox else {
            return;
        };
        let mut layers = self.board.layer_set_of(item);
        if layers.contains(PcbLayerId::EDGE_CUTS) || layers.contains(PcbLayerId::MARGIN) {
            layers = LayerSet::physical_layers_mask();
        } else {
            layers.0 &= LayerSet::all_cu_mask().0;
        }
        if layers.0 != 0 {
            self.damage.push(Damage { bbox, layers });
        }
    }
}

/// `RunOnChildren`: a footprint's items, or a group's or generator's members.
fn children(item: &BoardItem) -> Vec<ItemId> {
    match item {
        BoardItem::Footprint(fp) => [
            &fp.fields,
            &fp.drawings,
            &fp.pads,
            &fp.zones,
            &fp.points,
            &fp.groups,
        ]
        .into_iter()
        .flatten()
        .copied()
        .collect(),
        BoardItem::Group(group) => group.members.clone(),
        BoardItem::Generator(generator) => generator.members.clone(),
        _ => Vec::new(),
    }
}

/// The footprint that holds `id` on the board, if one does.
fn footprint_of<'a>(board: &'a Board, id: &ItemId) -> Option<&'a Footprint> {
    board
        .index()
        .listed_by(id)
        .iter()
        .find_map(|owner| match board.item(owner) {
            Some(BoardItem::Footprint(fp)) => Some(&**fp),
            _ => None,
        })
}

/// `ZONE::GetBoundingBox`: the box of the outline, in the board frame. A footprint's zone is
/// stored in the library frame, so `fp` places it.
fn zone_box(zone: &Zone, fp: Option<&Footprint>) -> Option<Box2I> {
    let place = |p: Vector2I| fp.map_or(p, |fp| fp.transform.apply(p));
    points_box(zone.vertices().map(place))
}

/// The board-frame box round a library-frame box of one of `fp`'s children: the box of its
/// placed corners, which holds the child however the footprint is turned or scaled.
fn placed_box(b: &Box2I, fp: &Footprint) -> Option<Box2I> {
    let (s, e) = (b.origin, b.end());
    let corners = [s, Vector2I::new(e.x, s.y), e, Vector2I::new(s.x, e.y)];
    points_box(corners.into_iter().map(|p| fp.transform.apply(p)))
}

/// The box round `points`; `None` when there are none.
fn points_box(points: impl Iterator<Item = Vector2I>) -> Option<Box2I> {
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let mut any = false;
    for p in points {
        any = true;
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    any.then(|| {
        Box2I::new(
            Vector2I::new(x0, y0),
            Vector2I::new(x1.saturating_sub(x0), y1.saturating_sub(y0)),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str) -> Board {
        let path = format!("{}/../../vendor/kicad/{path}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).expect("the board is in vendor/kicad");
        lf_pcb_io::read_board(&text).expect("the board reads")
    }

    /// Each footprint's ID and pad count, the most pads first.
    fn footprints(board: &Board) -> Vec<(ItemId, usize)> {
        let mut footprints: Vec<(ItemId, usize)> = board
            .footprints()
            .filter(|(_, fp)| !fp.pads.is_empty())
            .map(|(id, fp)| (*id, fp.pads.len()))
            .collect();
        footprints.sort_by_key(|(id, pads)| (std::cmp::Reverse(*pads), *id));
        footprints
    }

    /// The changes that delete the pad at `at` of footprint `fp_id`, applied to `board`.
    fn delete_pad(board: &mut Board, fp_id: ItemId, at: usize) -> Vec<Change> {
        let before = board.item(&fp_id).cloned().unwrap();
        let BoardItem::Footprint(fp) = &before else {
            panic!("a footprint");
        };
        let mut after = (**fp).clone();
        let pad = after.pads.remove(at);
        let after = BoardItem::Footprint(Box::new(after));
        board.replace_item(&fp_id, after.clone());
        let gone = board.remove_owned_item(&pad).unwrap();
        vec![
            Change {
                id: fp_id,
                before: Some(before),
                after: Some(after),
            },
            Change {
                id: pad,
                before: Some(gone),
                after: None,
            },
        ]
    }

    /// Puts back what `changes` did to `board`, and gives the changes that do so.
    fn undo(board: &mut Board, changes: &[Change]) -> Vec<Change> {
        let back: Vec<Change> = changes
            .iter()
            .map(|c| Change {
                id: c.id,
                before: c.after.clone(),
                after: c.before.clone(),
            })
            .collect();
        for c in &back {
            match &c.after {
                Some(item) if c.before.is_some() => {
                    board.replace_item(&c.id, item.clone());
                }
                Some(item) => board.add_owned_item(c.id, item.clone()).unwrap(),
                None => {
                    board.remove_owned_item(&c.id);
                }
            }
        }
        back
    }

    /// Deleting a pad, and putting it back, damages the same zones whether the children its
    /// footprint kept are visited once or before and after: each pad of pic_programmer, whose
    /// footprints sit among zones, and a pad of each of VCU118's three largest footprints.
    #[test]
    fn a_footprints_kept_children_visited_once_damage_the_same_zones() {
        let mut pic = read("demos/pic_programmer/pic_programmer.kicad_pcb");
        let mut vcu118 = read(
            "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
        );
        let mut damaging = 0;
        for (board, all) in [(&mut pic, true), (&mut vcu118, false)] {
            let zones = top_level_zones(board);
            let edits: Vec<(ItemId, usize)> = if all {
                footprints(board)
                    .into_iter()
                    .flat_map(|(id, pads)| (0..pads).map(move |at| (id, at)))
                    .collect()
            } else {
                footprints(board)
                    .into_iter()
                    .take(3)
                    .map(|(id, pads)| (id, pads / 2))
                    .collect()
            };
            for (fp_id, at) in edits {
                let changes = delete_pad(board, fp_id, at);
                let once = damaged(board, &zones, &changes, true);
                assert_eq!(once, damaged(board, &zones, &changes, false));
                let back = undo(board, &changes);
                assert_eq!(
                    damaged(board, &zones, &back, true),
                    damaged(board, &zones, &back, false)
                );
                damaging += usize::from(!once.is_empty());
            }
        }
        assert!(damaging > 0, "some pad deleted damages a zone");
    }

    /// A zone over one pad of a footprint goes stale when another pad of it, far from the
    /// zone, is deleted: the footprint changed, and each of its children damages what it
    /// meets, as `propagateDamage` has it.
    #[test]
    fn a_zone_over_a_kept_pad_goes_stale_when_another_pad_is_deleted() {
        let mut board = read("demos/pic_programmer/pic_programmer.kicad_pcb");
        let (fp_id, pads) = footprints(&board)[0];
        let BoardItem::Footprint(fp) = board.item(&fp_id).unwrap() else {
            panic!("a footprint");
        };
        let first = board.item(&fp.pads[0]).unwrap();
        let b = bounding_box(&board, first, Some(fp)).unwrap();
        let zone_id = *top_level_zones(&board).first().unwrap();
        let Some(BoardItem::Zone(zone)) = board.item(&zone_id).cloned() else {
            panic!("a zone");
        };
        let mut small = zone;
        let (s, e) = (b.origin, b.end());
        small.outline.polys = vec![vec![lf_geom::poly::ShapeLineChain::from_points(
            vec![s, Vector2I::new(e.x, s.y), e, Vector2I::new(s.x, e.y)],
            true,
        )]];
        small.uuid = None;
        let small_id = lf_board::Kiid::from_bytes([0x5A; 16]);
        board
            .add_owned_item(small_id, BoardItem::Zone(small))
            .unwrap();
        let zones = BTreeSet::from([small_id]);
        let last = delete_pad(&mut board, fp_id, pads - 1);
        let stale = damaged_zones(&board, &zones, &last);
        assert_eq!(stale, HashSet::from([small_id]));
        let back = undo(&mut board, &last);
        assert_eq!(
            damaged_zones(&board, &zones, &back),
            HashSet::from([small_id])
        );
    }
}
