// Ported from KiCad: none (Leadframe's checks that the engine follows edits)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The engine follows edits without being built again: after any run of moves, turns, undos and
//! redos it says the same as one built from the board as it is then.
//!
//! An undo or a redo is modelled as the app does it: the items the step recorded, nets and all,
//! are put back, and the engine is told which.
//!
//! One case differs from a fresh build, as it does in KiCad. A via with no drill of its own has
//! its net class's, so when its net changes its hole can too, and the contacts it made by its hole
//! are kept as they were found until it, or what it touched, is searched again. None of the boards
//! of the random runs has such a via, which they check, so there the engine must equal a fresh
//! build; the case has a test of its own.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use lf_board::{Board, BoardChild, BoardItem, ItemId, LayerSet, PcbLayerId};
use lf_connectivity::{Connectivity, NetChange};
use lf_geom::{EdaAngle, Vector2I};
use support::{board, board_with, footprint, id, smd, square, track, vendor, via, zone};

const NO_INNER: &str = "(remove_unused_layers yes) (keep_end_layers yes)";

fn mm(v: f64) -> i32 {
    (v * 1e6).round() as i32
}

fn at(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm(x), mm(y))
}

fn ids(numbers: &[u32]) -> Vec<ItemId> {
    numbers.iter().map(|n| id(*n)).collect()
}

fn net(board: &Board, n: u32) -> Option<&str> {
    board.item(&id(n)).expect("the item is there").net()
}

fn change(n: u32, net: Option<&str>) -> NetChange {
    NetChange {
        id: id(n),
        net: net.map(str::to_string),
    }
}

/// Fails with the first difference between the engine and one built from `board`.
#[track_caller]
fn assert_fresh(board: &Board, c: &Connectivity, context: &str) {
    let fresh = Connectivity::build(board);
    if let Some(difference) = c.difference(&fresh, board) {
        panic!("{context}: the engine differs from a fresh build: {difference}");
    }
    assert!(*c == fresh, "{context}: equal by item, yet not equal");
}

/// A part with one pad on A, a loose track whose far end is in a zone of A, and a second part of
/// A inside the zone. The first part is apart from the rest, so A has one missing connection.
fn part_track_and_zone() -> Board {
    board(&[
        zone(9, "F.Cu", "A", &[&square(15.0, -5.0, 10.0)], ""),
        footprint(1, (0.0, 0.0), &[smd(2, "1", (0.0, 0.0), "A")]),
        track(3, (10.0, 0.0), (20.0, 0.0), "F.Cu", ""),
        footprint(5, (22.0, 0.0), &[smd(6, "1", (0.0, 0.0), "A")]),
    ])
}

#[test]
fn moving_a_pad_onto_a_loose_track_changes_its_net() {
    let mut b = part_track_and_zone();
    let (mut c, changes) = Connectivity::load(&mut b);
    // Nets don't spread through a zone, so the track stays loose.
    assert!(changes.is_empty());
    assert_eq!(c.unconnected_count(), 1);

    b.move_items(&[id(1)], at(10.0, 0.0)).unwrap();
    let changes = c.commit(&mut b, &[id(1)]);
    assert_eq!(changes, [change(3, Some("A"))]);
    assert_eq!(net(&b, 3), Some("A"));
    assert_eq!(c.unconnected_count(), 0);
    assert_fresh(&b, &c, "after the move");
}

#[test]
fn moving_it_off_brings_the_missing_connection_back() {
    let mut b = part_track_and_zone();
    let (mut c, _) = Connectivity::load(&mut b);
    b.move_items(&[id(1)], at(10.0, 0.0)).unwrap();
    c.commit(&mut b, &[id(1)]);

    b.move_items(&[id(1)], at(-10.0, 0.0)).unwrap();
    let changes = c.commit(&mut b, &[id(1)]);
    assert!(changes.is_empty());
    assert_eq!(net(&b, 3), Some("A"));
    assert_eq!(c.unconnected_count(), 1);
    let line = c.unconnected().next().unwrap();
    assert!([line.from.id, line.to.id].contains(&id(2)));
    assert_fresh(&b, &c, "after the move back");
}

#[test]
fn moving_a_pad_off_ends_a_conflict() {
    // The track joins pads of A and B, so its net is left alone until one of them goes.
    let mut b = board(&[
        track(5, (0.0, 0.0), (10.0, 0.0), "F.Cu", ""),
        footprint(1, (0.0, 0.0), &[smd(2, "1", (0.0, 0.0), "A")]),
        footprint(3, (10.0, 0.0), &[smd(4, "1", (0.0, 0.0), "B")]),
    ]);
    let (mut c, changes) = Connectivity::load(&mut b);
    assert!(changes.is_empty());
    b.move_items(&[id(3)], at(0.0, 20.0)).unwrap();
    assert_eq!(c.commit(&mut b, &[id(3)]), [change(5, Some("A"))]);
    assert_fresh(&b, &c, "after the move");
}

#[test]
fn update_never_changes_a_net() {
    let mut b = part_track_and_zone();
    let (mut c, _) = Connectivity::load(&mut b);
    b.move_items(&[id(1)], at(10.0, 0.0)).unwrap();
    c.update(&b, &[id(1)]);
    assert_eq!(net(&b, 3), None);
    assert_eq!(c.touching(&id(3)), ids(&[9, 2]));
    // The track has no net, so it joins nothing on A.
    assert_eq!(c.unconnected_count(), 1);
    assert_fresh(&b, &c, "after the update");
}

/// The zones of `board` on a net.
fn zones_on(board: &Board, net: &str) -> Vec<ItemId> {
    board
        .items()
        .filter(|(_, item)| matches!(item, BoardItem::Zone(_)) && item.net() == Some(net))
        .map(|(id, _)| *id)
        .collect()
}

#[test]
fn a_via_left_on_one_zone_takes_its_net() {
    // `ZoneMovedOffViaTakesRemainingZoneNet`, with commits.
    let mut b = vendor("qa/data/pcbnew/issue24312/issue24312.kicad_pcb");
    let (via, _) = b
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Via(v) if v.position == at(151.8, 105.1)))
        .expect("the via is there");
    let via = *via;
    let on = |b: &Board| b.item(&via).unwrap().net().map(str::to_string);
    let (power, ground) = (zones_on(&b, "+3V3"), zones_on(&b, "GND"));
    let (mut c, _) = Connectivity::load(&mut b);
    assert_eq!(on(&b).as_deref(), Some("GND"));

    // A moved zone keeps its fill, which now covers the via too. The via keeps its net.
    b.move_items(&power, at(1.0, 0.0)).unwrap();
    assert!(c.commit(&mut b, &power).is_empty());
    assert_fresh(&b, &c, "after the first move");

    // The via lost a contact, so it is looked at again, and takes the zone it has left.
    b.move_items(&ground, at(100.0, 0.0)).unwrap();
    let changes = c.commit(&mut b, &ground);
    assert!(changes.contains(&NetChange {
        id: via,
        net: Some("+3V3".to_string())
    }));
    assert_eq!(on(&b).as_deref(), Some("+3V3"));
    assert_fresh(&b, &c, "after the second move");
}

#[test]
fn a_via_a_zone_lands_on_takes_its_net() {
    let mut b = board(&[
        zone(9, "F.Cu", "GND", &[&square(20.0, -5.0, 10.0)], ""),
        via(1, (0.0, 0.0), "", ""),
    ]);
    let (mut c, _) = Connectivity::load(&mut b);
    assert_eq!(net(&b, 1), None);
    b.move_items(&[id(9)], at(-25.0, 0.0)).unwrap();
    assert_eq!(c.commit(&mut b, &[id(9)]), [change(1, Some("GND"))]);
    assert_fresh(&b, &c, "after the move");
}

/// Three tracks of A end to end, each 10 mm long.
fn three_tracks() -> Board {
    board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        track(2, (10.0, 0.0), (20.0, 0.0), "F.Cu", "A"),
        track(3, (20.0, 0.0), (30.0, 0.0), "F.Cu", "A"),
    ])
}

#[test]
fn a_removed_item_is_forgotten() {
    let mut b = three_tracks();
    let (mut c, _) = Connectivity::load(&mut b);
    b.remove_item(&id(2)).unwrap();
    assert!(c.commit(&mut b, &[id(2)]).is_empty());
    assert!(c.touching(&id(2)).is_empty());
    assert!(c.anchors(&id(2)).is_empty());
    assert!(c.touching(&id(1)).is_empty());
    assert_eq!(c.unconnected_count(), 1);
    assert_fresh(&b, &c, "after the removal");

    // The last track it was joined to touches nothing, yet its net loses the line.
    b.remove_item(&id(3)).unwrap();
    c.update(&b, &[id(3)]);
    assert_eq!(c.unconnected_count(), 0);
    assert_fresh(&b, &c, "after the second removal");
}

#[test]
fn an_unknown_id_is_ignored() {
    let mut b = three_tracks();
    let (mut c, _) = Connectivity::load(&mut b);
    let before = c.clone();
    assert!(c.commit(&mut b, &[id(99)]).is_empty());
    c.update(&b, &[id(99)]);
    assert!(c == before);
    assert!(c.take_flash_changes().is_empty());
}

#[test]
fn nets_are_numbered_as_a_build_numbers_them() {
    let mut b = board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 5.0), (10.0, 5.0), "F.Cu", "B"),
        track(3, (0.0, 10.0), (10.0, 10.0), "F.Cu", "A"),
        track(4, (0.0, 15.0), (10.0, 15.0), "F.Cu", "B"),
    ]);
    let (mut c, _) = Connectivity::load(&mut b);
    let nets = |c: &Connectivity| {
        c.unconnected()
            .map(|l| c.net_name(l.net).to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(nets(&c), ["A", "B"]);

    // A net the board's list doesn't have comes after the list.
    let renamed = |b: &mut Board, n: u32, net: &str| {
        b.item_mut(&id(n)).unwrap().set_net(Some(net.to_string()));
    };
    renamed(&mut b, 1, "C");
    renamed(&mut b, 3, "C");
    c.update(&b, &[id(1), id(3)]);
    assert_eq!(nets(&c), ["B", "C"]);
    assert_fresh(&b, &c, "after a net the list doesn't have");

    // A net put first in the list numbers the others again.
    b.nets.insert(0, lf_board::NetInfo::new("C"));
    c.update(&b, &[]);
    assert_eq!(nets(&c), ["C", "B"]);
    assert_fresh(&b, &c, "after the list changed");
}

#[test]
fn splitting_a_cluster() {
    let mut b = three_tracks();
    let (mut c, _) = Connectivity::load(&mut b);
    assert_eq!(c.clusters().len(), 1);
    b.move_items(&[id(2)], at(0.0, 50.0)).unwrap();
    c.commit(&mut b, &[id(2)]);
    let clusters = c.clusters();
    let of = |n: u32| {
        clusters
            .iter()
            .position(|(_, items)| items.contains(&id(n)))
    };
    assert_eq!(clusters.len(), 3);
    assert_ne!(of(1), of(3));
    assert_eq!(c.unconnected_count(), 2);
    assert_fresh(&b, &c, "after the split");

    // And joining it again.
    b.move_items(&[id(2)], at(0.0, -50.0)).unwrap();
    c.commit(&mut b, &[id(2)]);
    assert_eq!(c.clusters().len(), 1);
    assert_eq!(c.unconnected_count(), 0);
    assert_fresh(&b, &c, "after the join");
}

#[test]
fn flash_changes_name_the_via_not_the_track() {
    let mut b = board(&[
        via(1, (0.0, 0.0), "A", NO_INNER),
        track(2, (0.0, 0.0), (5.0, 0.0), "In1.Cu", "A"),
    ]);
    let (mut c, _) = Connectivity::load(&mut b);
    assert!(c.take_flash_changes().is_empty());
    let copper = |c: &Connectivity, b: &Board| c.flashing().copper_layers(b, &id(1)).seq().len();
    assert_eq!(copper(&c, &b), 3);

    b.move_items(&[id(2)], at(0.0, 10.0)).unwrap();
    c.commit(&mut b, &[id(2)]);
    assert_eq!(copper(&c, &b), 2);
    assert_eq!(c.take_flash_changes(), [id(1)]);
    assert!(c.take_flash_changes().is_empty());
    assert_fresh(&b, &c, "after the move");

    // Moving it back flashes the ring again.
    b.move_items(&[id(2)], at(0.0, -10.0)).unwrap();
    c.update(&b, &[id(2)]);
    assert_eq!(copper(&c, &b), 3);
    assert_eq!(c.take_flash_changes(), [id(1)]);

    // A via that goes is forgotten, and isn't named.
    b.remove_item(&id(1)).unwrap();
    c.commit(&mut b, &[id(1)]);
    assert!(c.take_flash_changes().is_empty());
    assert_fresh(&b, &c, "after the via went");
}

/// Two parts whose pads sit on one track of X.
fn two_parts_on_a_track() -> Board {
    board(&[
        track(5, (0.0, 0.0), (10.0, 0.0), "F.Cu", "X"),
        footprint(1, (0.0, 0.0), &[smd(2, "1", (0.0, 0.0), "X")]),
        footprint(3, (10.0, 0.0), &[smd(4, "1", (0.0, 0.0), "X")]),
    ])
}

#[test]
fn a_moved_part_keeps_its_jumpers() {
    // Pads with one number are joined by the part, wherever it goes.
    let mut b = board(&[footprint(
        1,
        (0.0, 0.0),
        &[
            "(duplicate_pad_numbers_are_jumpers yes)".to_string(),
            smd(2, "1", (0.0, 0.0), "A"),
            smd(3, "1", (5.0, 0.0), "A"),
            smd(4, "2", (10.0, 0.0), "A"),
        ],
    )]);
    let (mut c, _) = Connectivity::load(&mut b);
    assert_eq!(c.touching(&id(2)), ids(&[3]));
    b.move_items(&[id(1)], at(3.0, 3.0)).unwrap();
    c.commit(&mut b, &[id(1)]);
    assert_eq!(c.touching(&id(2)), ids(&[3]));
    assert_eq!(c.unconnected_count(), 1);
    assert_fresh(&b, &c, "after the move");
}

#[test]
fn an_item_named_twice_or_not_at_all() {
    let mut b = two_parts_on_a_track();
    let (mut c, _) = Connectivity::load(&mut b);
    let before = c.clone();
    assert!(c.commit(&mut b, &[]).is_empty());
    c.update(&b, &[]);
    assert!(c == before);

    // A footprint and its pad, both named.
    b.move_items(&[id(1)], at(0.0, 5.0)).unwrap();
    c.commit(&mut b, &[id(1), id(2), id(1)]);
    assert_eq!(c.touching(&id(5)), ids(&[4]));
    assert_fresh(&b, &c, "after the move");
}

#[test]
fn an_item_taken_away_and_put_back_goes_last() {
    let mut b = two_parts_on_a_track();
    let (mut c, _) = Connectivity::load(&mut b);
    assert_eq!(c.touching(&id(5)), ids(&[2, 4]));

    // Removed and added again in one change, the first part comes after the second.
    let part = b.remove_item(&id(1)).unwrap();
    b.add_item(id(1), part).unwrap();
    c.commit(&mut b, &[id(1)]);
    assert_eq!(c.touching(&id(5)), ids(&[4, 2]));
    assert_fresh(&b, &c, "after the first part");

    let track = b.remove_item(&id(5)).unwrap();
    b.add_item(id(5), track).unwrap();
    c.update(&b, &[id(5), id(5)]);
    assert_fresh(&b, &c, "after the track");
}

#[test]
fn far_and_copperless_items_do_not_panic() {
    let mut b = two_parts_on_a_track();
    let (mut c, _) = Connectivity::load(&mut b);

    // To the far corner of the coordinate range.
    let far = Vector2I::new(i32::MAX - mm(1.0), i32::MAX - mm(1.0));
    b.move_items(&[id(1)], far).unwrap();
    b.move_items(&[id(5)], Vector2I::new(i32::MIN + mm(11.0), 0))
        .unwrap();
    c.commit(&mut b, &[id(1), id(5)]);
    assert!(c.touching(&id(2)).is_empty());
    assert_fresh(&b, &c, "after the far moves");

    // A pad that loses its copper leaves the engine; a track on silkscreen stays as a node.
    if let Some(BoardItem::Pad(pad)) = b.item_mut(&id(4)) {
        pad.set_layer_set(LayerSet::from_layers(&[PcbLayerId::F_SILKS]));
    }
    if let Some(BoardItem::Track(track)) = b.item_mut(&id(5)) {
        track.layer = PcbLayerId::F_SILKS;
    }
    c.commit(&mut b, &[id(3), id(5)]);
    assert!(c.anchors(&id(4)).is_empty());
    assert_fresh(&b, &c, "after the copper went");
}

#[test]
fn a_via_that_takes_its_drill_from_its_net_keeps_the_contacts_it_had() {
    // On In1.Cu the via is its hole: 0.2 mm on no net, 1.0 mm on POWER, which reaches the
    // track. Its net changes in the commit that moves the part onto it, and KiCad doesn't search
    // it again, so it keeps the contacts it found with its old hole until something searches it
    // or the track.
    let classes = "(net_class \"Default\" \"\" (via_drill 0.2))
        (net_class \"Wide\" \"\" (via_drill 1.0) (add_net \"POWER\"))";
    let bare = format!(
        "(via (at 0 0) (size 1.2) (layers \"F.Cu\" \"B.Cu\") {NO_INNER}
          (uuid \"00000000-0000-4000-8000-000000000001\"))"
    );
    let mut b = board_with(
        "",
        classes,
        &[
            bare,
            track(2, (0.4, 0.0), (5.0, 0.0), "In1.Cu", ""),
            footprint(10, (-20.0, 0.0), &[smd(11, "1", (0.0, 0.0), "POWER")]),
        ],
    );
    let (mut c, changes) = Connectivity::load(&mut b);
    assert!(changes.is_empty());
    assert_fresh(&b, &c, "after the load");

    b.move_items(&[id(10)], at(20.0, 0.0)).unwrap();
    let changes = c.commit(&mut b, &[id(10)]);
    assert_eq!(changes, [change(1, Some("POWER"))]);
    assert_eq!(c.touching(&id(1)), ids(&[11]));
    let fresh = Connectivity::build(&b);
    assert_eq!(fresh.touching(&id(1)), ids(&[2, 11]));
    let difference = c.difference(&fresh, &b).expect("the via's old contacts");
    assert!(difference.contains(&id(1).to_string()), "{difference}");

    // Searching the track again finds the contact.
    c.update(&b, &[id(2)]);
    assert_eq!(c.touching(&id(1)), ids(&[2, 11]));
    assert_fresh(&b, &c, "after the track is searched");
}

// The random runs.

/// A repeatable run of numbers (PCG's multiplier, top bits).
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n.max(1) as u64) as usize
    }
}

/// What a step changed: each item before and after, `None` where there was none.
type Record = Vec<(ItemId, Option<BoardItem>, Option<BoardItem>)>;

/// A board, its engine, and one on a single thread that follows the same edits.
struct Run {
    name: String,
    seed: u64,
    step: usize,
    board: Board,
    engine: Connectivity,
    single: (Board, Connectivity),
    numbers: Numbers,
    parts: Vec<ItemId>,
    /// Items with anchors a pad can be moved onto.
    targets: Vec<ItemId>,
    done: Vec<Record>,
    undone: Vec<Record>,
    /// How many times each thing happened, to show what a run covered.
    tally: Tally,
}

#[derive(Debug, Default)]
struct Tally {
    edits: usize,
    put_back: usize,
    undos: usize,
    redos: usize,
    net_changes: usize,
    flash_changes: usize,
    contacts_changed: usize,
    lines_changed: usize,
}

impl Run {
    fn new(name: &str, path: &str, seed: u64) -> Run {
        let mut board = vendor(path);
        for (id, item) in board.items() {
            assert!(
                !matches!(item, BoardItem::Via(v) if v.drill() <= 0),
                "{name}: via {id} has no drill, so the run can't compare with a fresh build"
            );
        }
        let mut single_board = board.clone();
        let (engine, _) = Connectivity::load(&mut board);
        let (single, _) = Connectivity::load_on(&mut single_board, 1);
        let parts: Vec<ItemId> = board
            .children
            .iter()
            .filter_map(|c| match c {
                BoardChild::Item(id) => Some(*id),
                BoardChild::Raw(_) => None,
            })
            .filter(|id| {
                matches!(board.item(id), Some(BoardItem::Footprint(fp))
                    if fp.pads.iter().any(|p| !engine.anchors(p).is_empty()))
            })
            .collect();
        let mut targets: Vec<ItemId> = board
            .items()
            .filter(|(_, item)| matches!(item, BoardItem::Pad(_) | BoardItem::Track(_)))
            .map(|(id, _)| *id)
            .filter(|id| !engine.anchors(id).is_empty())
            .collect();
        targets.sort_unstable();
        assert!(parts.len() > 3 && targets.len() > 10, "{name}");
        println!("{name}: seed {seed:#x}");
        let run = Run {
            name: name.to_string(),
            seed,
            step: 0,
            board,
            engine,
            single: (single_board, single),
            numbers: Numbers(seed),
            parts,
            targets,
            done: Vec::new(),
            undone: Vec::new(),
            tally: Tally::default(),
        };
        run.check("after the load");
        run
    }

    fn context(&self, what: &str) -> String {
        format!(
            "{}, seed {:#x}, step {}: {what}",
            self.name, self.seed, self.step
        )
    }

    /// The engine equals a fresh build, and the one on one thread equals it.
    fn check(&self, what: &str) {
        let context = self.context(what);
        assert_fresh(&self.board, &self.engine, &context);
        if let Some(difference) = self.engine.difference(&self.single.1, &self.board) {
            panic!("{context}: one thread differs: {difference}");
        }
        assert!(self.board == self.single.0, "{context}: the boards differ");
    }

    /// The item and every item it owns, as they are now.
    fn snapshot(&self, ids: &[ItemId]) -> Vec<(ItemId, Option<BoardItem>)> {
        let mut out = Vec::new();
        for id in ids {
            let item = self.board.item(id).cloned();
            if let Some(item) = &item {
                for child in Board::referenced_ids(item) {
                    out.push((child, self.board.item(&child).cloned()));
                }
            }
            out.push((*id, item));
        }
        out
    }

    /// Moves a part onto another item's anchor, or by a little.
    fn move_part(&mut self, part: ItemId) {
        let pads: Vec<ItemId> = match self.board.item(&part) {
            Some(BoardItem::Footprint(fp)) => fp.pads.clone(),
            _ => unreachable!(),
        };
        let offset = if self.numbers.below(3) > 0 {
            let pad = pads[self.numbers.below(pads.len())];
            let target = self.targets[self.numbers.below(self.targets.len())];
            let (from, to) = (self.engine.anchors(&pad), self.engine.anchors(&target));
            match (from.first(), to.first()) {
                (Some(from), Some(to)) => *to - *from,
                _ => at(1.0, 0.0),
            }
        } else {
            let mut d = || mm(self.numbers.below(2001) as f64 / 100.0 - 10.0);
            Vector2I::new(d(), d())
        };
        // A move out of the range is refused and changes nothing.
        let _ = self.board.move_items(&[part], offset);
    }

    fn turn_part(&mut self, part: ItemId) {
        let angle = [90.0, -90.0, 180.0, 45.0, 30.0][self.numbers.below(5)];
        let centre = match self.board.item(&part) {
            Some(BoardItem::Footprint(fp)) => fp.position(),
            _ => unreachable!(),
        };
        let _ = self.board.rotate_footprint(&part, centre, EdaAngle(angle));
    }

    /// One edit: moves and turns of `count` parts in one commit, a pad named now and then.
    /// With `put_back`, the first part is also taken away and added again, which puts it at the
    /// end of the board's list.
    fn edit(&mut self, count: usize, put_back: bool) -> String {
        let mut named = Vec::new();
        let mut before = Vec::new();
        let mut what = Vec::new();
        for _ in 0..count {
            let part = self.parts[self.numbers.below(self.parts.len())];
            if !named.contains(&part) {
                before.extend(self.snapshot(&[part]));
            }
            if self.numbers.below(2) == 0 {
                what.push("move");
                self.move_part(part);
            } else {
                what.push("turn");
                self.turn_part(part);
            }
            named.push(part);
            if self.numbers.below(4) == 0
                && let Some(BoardItem::Footprint(fp)) = self.board.item(&part)
            {
                named.push(fp.pads[0]);
            }
        }
        if put_back {
            what.push("put back");
            self.tally.put_back += 1;
        }
        self.tally.edits += 1;
        // The single-threaded board takes the same items.
        for board in [&mut self.board, &mut self.single.0] {
            if put_back {
                let item = board.remove_item(&named[0]).unwrap();
                board.add_item(named[0], item).unwrap();
            }
        }
        for (id, _) in &before {
            if let Some(item) = self.board.item(id) {
                self.single.0.replace_item(id, item.clone());
            }
        }
        let net_board = self.board.clone();
        let changes = self.engine.commit(&mut self.board, &named);
        let single = self.single.1.commit(&mut self.single.0, &named);
        assert_eq!(changes, single, "{}", self.context("net changes"));
        self.tally.net_changes += changes.len();

        let mut record: Record = before
            .into_iter()
            .map(|(id, before)| (id, before, self.board.item(&id).cloned()))
            .collect();
        for change in &changes {
            if !record.iter().any(|(id, _, _)| *id == change.id) {
                record.push((
                    change.id,
                    net_board.item(&change.id).cloned(),
                    self.board.item(&change.id).cloned(),
                ));
            }
        }
        self.done.push(record);
        self.undone.clear();
        let named: Vec<String> = named.iter().map(ItemId::to_string).collect();
        format!(
            "{} of {}, {} nets changed",
            what.join(" and "),
            named.join(", "),
            changes.len()
        )
    }

    /// Puts back the items of a record, as before or after.
    fn restore(&mut self, record: &Record, after: bool) {
        let ids: Vec<ItemId> = record.iter().map(|(id, _, _)| *id).collect();
        for board in [&mut self.board, &mut self.single.0] {
            for (id, before, later) in record {
                let item = if after { later } else { before };
                if let Some(item) = item {
                    board.replace_item(id, item.clone());
                }
            }
        }
        self.engine.update(&self.board, &ids);
        self.single.1.update(&self.single.0, &ids);
    }

    fn step(&mut self) {
        self.step += 1;
        let before = self.engine.clone();
        let touching = pad_contacts(&self.parts, &before, &self.board);
        let what = match self.numbers.below(10) {
            0..=2 => self.edit(1, false),
            3 => {
                let count = 1 + self.numbers.below(3);
                let put_back = self.numbers.below(2) == 0;
                self.edit(count, put_back)
            }
            4..=5 => {
                let n = self.numbers.below(3);
                self.edit(1 + n, false)
            }
            6..=7 if !self.done.is_empty() => {
                let record = self.done.pop().unwrap();
                self.restore(&record, false);
                self.undone.push(record);
                "undo".to_string()
            }
            8..=9 if !self.undone.is_empty() => {
                let record = self.undone.pop().unwrap();
                self.restore(&record, true);
                self.done.push(record);
                "redo".to_string()
            }
            _ => self.edit(1, false),
        };
        let flashed = self.engine.take_flash_changes();
        assert_eq!(flashed, self.single.1.take_flash_changes());
        self.tally.flash_changes += flashed.len();
        self.tally.undos += usize::from(what == "undo");
        self.tally.redos += usize::from(what == "redo");
        if pad_contacts(&self.parts, &self.engine, &self.board) != touching {
            self.tally.contacts_changed += 1;
        }
        let lines = |c: &Connectivity| c.unconnected().copied().collect::<Vec<_>>();
        if lines(&self.engine) != lines(&before) {
            self.tally.lines_changed += 1;
        }
        self.check(&what);
    }
}

/// What the pads of `parts` touch.
fn pad_contacts(parts: &[ItemId], c: &Connectivity, board: &Board) -> Vec<Vec<ItemId>> {
    parts
        .iter()
        .filter_map(|p| match board.item(p) {
            Some(BoardItem::Footprint(fp)) => Some(fp.pads.clone()),
            _ => None,
        })
        .flatten()
        .map(|pad| c.touching(&pad))
        .collect()
}

fn random_run(name: &str, path: &str, seed: u64, steps: usize) {
    let mut run = Run::new(name, path, seed);
    for _ in 0..steps {
        run.step();
    }
    println!("{name}: {:?}", run.tally);
    // The run must reach what it is there to check.
    let t = &run.tally;
    assert!(
        t.undos > 0 && t.redos > 0 && t.put_back > 0,
        "{name}: {t:?}"
    );
    assert!(
        t.contacts_changed > steps / 10 && t.lines_changed > steps / 10,
        "{name}: {t:?}"
    );
}

#[test]
fn incremental_equals_full() {
    for (name, path, seed) in [
        (
            "pic_programmer",
            "demos/pic_programmer/pic_programmer.kicad_pcb",
            0x5eed_0001,
        ),
        (
            "issue22267",
            "qa/data/pcbnew/issue22267.kicad_pcb",
            0x5eed_0002,
        ),
        (
            "issue24312",
            "qa/data/pcbnew/issue24312/issue24312.kicad_pcb",
            0x5eed_0003,
        ),
    ] {
        random_run(name, path, seed, 300);
    }
}

/// Run with `cargo test --release -p lf-connectivity --test incremental -- --ignored`.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn incremental_equals_full_on_large_boards() {
    for (name, path, seed) in [
        (
            "VCU118",
            "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
            0x5eed_0004,
        ),
        ("vme-wren", "demos/vme-wren/vme-wren.kicad_pcb", 0x5eed_0005),
    ] {
        random_run(name, path, seed, 40);
    }
}
