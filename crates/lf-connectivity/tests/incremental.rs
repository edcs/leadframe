// Ported from KiCad: none (Leadframe's checks that the engine follows edits)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The engine follows edits without being built again: after any run of moves, turns, undos and
//! redos it says the same as one built from the board as it is then.
//!
//! An undo or a redo is modelled as the app does it: the items the step recorded, nets and all,
//! are put back, and the engine is told which.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use lf_board::{Board, BoardChild, BoardItem, ItemId, LayerSet, PcbLayerId, ViaType};
use lf_connectivity::{Connectivity, NetChange, Unconnected};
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

/// Fails with the first difference between the engine, its missing connections worked out, and
/// one built from `board`.
#[track_caller]
fn assert_fresh(board: &Board, c: &mut Connectivity, context: &str) {
    c.refresh_unconnected(board);
    let fresh = Connectivity::build(board);
    if *c != fresh {
        let difference = c.difference(&fresh, board);
        let difference = difference
            .as_deref()
            .unwrap_or("nothing that can be written out");
        panic!("{context}: the engine differs from a fresh build: {difference}");
    }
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
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 0);
    assert_fresh(&b, &mut c, "after the move");
}

#[test]
fn an_engine_loaded_on_one_thread_follows_edits_on_more() {
    let mut b = part_track_and_zone();
    let (mut c, _) = Connectivity::load_on(&mut b, 1);
    c.set_threads(4);
    b.move_items(&[id(1)], at(10.0, 0.0)).unwrap();
    assert_eq!(c.commit(&mut b, &[id(1)]), [change(3, Some("A"))]);
    assert_fresh(&b, &mut c, "after the move");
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
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 1);
    let line = c.unconnected().next().unwrap();
    assert!([line.from.id, line.to.id].contains(&id(2)));
    assert_fresh(&b, &mut c, "after the move back");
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
    assert_fresh(&b, &mut c, "after the move");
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
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 1);
    assert_fresh(&b, &mut c, "after the update");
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
    assert_fresh(&b, &mut c, "after the first move");

    // The via lost a contact, so it is looked at again, and takes the zone it has left.
    b.move_items(&ground, at(100.0, 0.0)).unwrap();
    let changes = c.commit(&mut b, &ground);
    assert!(changes.contains(&NetChange {
        id: via,
        net: Some("+3V3".to_string())
    }));
    assert_eq!(on(&b).as_deref(), Some("+3V3"));
    assert_fresh(&b, &mut c, "after the second move");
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
    assert_fresh(&b, &mut c, "after the move");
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
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 1);
    assert_fresh(&b, &mut c, "after the removal");

    // The last track it was joined to touches nothing, yet its net loses the line.
    b.remove_item(&id(3)).unwrap();
    c.update(&b, &[id(3)]);
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 0);
    assert_fresh(&b, &mut c, "after the second removal");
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
    let nets = |c: &mut Connectivity, b: &Board| {
        c.refresh_unconnected(b);
        c.unconnected()
            .map(|l| c.net_name(l.net).to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(nets(&mut c, &b), ["A", "B"]);

    // A net the board's list doesn't have comes after the list.
    let renamed = |b: &mut Board, n: u32, net: &str| {
        b.item_mut(&id(n)).unwrap().set_net(Some(net.to_string()));
    };
    renamed(&mut b, 1, "C");
    renamed(&mut b, 3, "C");
    c.update(&b, &[id(1), id(3)]);
    assert_eq!(nets(&mut c, &b), ["B", "C"]);
    assert_fresh(&b, &mut c, "after a net the list doesn't have");

    // A net put first in the list numbers the others again.
    b.nets.insert(0, lf_board::NetInfo::new("C"));
    c.update(&b, &[]);
    assert_eq!(nets(&mut c, &b), ["C", "B"]);
    assert_fresh(&b, &mut c, "after the list changed");
}

/// Nets added at the end of the board's list, as a command that makes nets adds them, take the
/// next numbers, as a build gives them; taken off again, as an undo does, they leave the engine.
#[test]
fn nets_added_at_the_end_of_the_list_are_numbered_as_a_build_numbers_them() {
    let mut b = board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 5.0), (10.0, 5.0), "F.Cu", "B"),
        track(3, (0.0, 10.0), (10.0, 10.0), "F.Cu", "A"),
        track(4, (0.0, 15.0), (10.0, 15.0), "F.Cu", "B"),
    ]);
    let (mut c, _) = Connectivity::load(&mut b);
    let nets = |c: &mut Connectivity, b: &Board| {
        c.refresh_unconnected(b);
        c.unconnected()
            .map(|l| c.net_name(l.net).to_string())
            .collect::<Vec<_>>()
    };
    let renamed = |b: &mut Board, n: u32, net: &str| {
        b.item_mut(&id(n)).unwrap().set_net(Some(net.to_string()));
    };
    b.find_or_add_net("Z");
    b.find_or_add_net("D");
    for (n, net) in [(1, "D"), (2, "Z"), (3, "D"), (4, "Z")] {
        renamed(&mut b, n, net);
    }
    c.commit(&mut b, &ids(&[1, 2, 3, 4]));
    assert_eq!(nets(&mut c, &b), ["Z", "D"]);
    assert_fresh(&b, &mut c, "after two nets were added");

    // One net more, on one item only, and then taken back off.
    b.find_or_add_net("E");
    renamed(&mut b, 1, "E");
    c.commit(&mut b, &ids(&[1]));
    assert_fresh(&b, &mut c, "after a third net was added");
    renamed(&mut b, 1, "D");
    b.nets.retain(|n| n.name != "E");
    c.update(&b, &ids(&[1]));
    assert_eq!(nets(&mut c, &b), ["Z", "D"]);
    assert_fresh(&b, &mut c, "after the third net was taken off");
}

/// A pad of A with a loose track on it, and a part of B far off.
fn a_track_to_spread() -> Board {
    board(&[
        footprint(1, (0.0, 0.0), &[smd(2, "1", (0.0, 0.0), "A")]),
        track(3, (0.0, 0.0), (10.0, 0.0), "F.Cu", ""),
        footprint(5, (50.0, 0.0), &[smd(6, "1", (0.0, 0.0), "B")]),
    ])
}

#[test]
fn a_built_engine_spreads_every_cluster_on_its_first_commit() {
    let mut b = a_track_to_spread();
    let mut c = Connectivity::build(&b);
    assert_eq!(net(&b, 3), None);
    // The edit is far from the track, yet the first commit spreads every net, as KiCad's does.
    b.move_items(&[id(5)], at(1.0, 0.0)).unwrap();
    assert_eq!(c.commit(&mut b, &[id(5)]), [change(3, Some("A"))]);
    assert_fresh(&b, &mut c, "after the first commit");
    b.move_items(&[id(5)], at(1.0, 0.0)).unwrap();
    assert!(c.commit(&mut b, &[id(5)]).is_empty());

    // With nothing named too.
    let mut b = a_track_to_spread();
    let mut c = Connectivity::build(&b);
    assert_eq!(c.commit(&mut b, &[]), [change(3, Some("A"))]);
    assert_fresh(&b, &mut c, "after an empty commit");
}

#[test]
fn an_update_that_leaves_nets_to_spread_is_spread_by_the_next_commit() {
    let mut b = a_track_to_spread();
    let (mut c, changes) = Connectivity::load(&mut b);
    assert_eq!(changes, [change(3, Some("A"))]);

    // A change set takes the track's net away, and nets don't spread in an update.
    b.item_mut(&id(3)).unwrap().set_net(None);
    c.update(&b, &[id(3)]);
    assert_eq!(net(&b, 3), None);
    assert_fresh(&b, &mut c, "after the update");

    // The next commit spreads it, though it names something else.
    b.move_items(&[id(5)], at(1.0, 0.0)).unwrap();
    assert_eq!(c.commit(&mut b, &[id(5)]), [change(3, Some("A"))]);
    assert_fresh(&b, &mut c, "after the commit");

    // An update whose nets have spread leaves nothing to spread.
    b.item_mut(&id(3)).unwrap().set_net(None);
    c.update(&b, &[id(3)]);
    b.item_mut(&id(3)).unwrap().set_net(Some("A".to_string()));
    c.update(&b, &[id(3)]);
    assert!(c.commit(&mut b, &[]).is_empty());
}

#[test]
fn nets_the_list_lacks_are_numbered_by_their_first_item() {
    // X's first item is track 2 and Y's is track 3, so a build numbers X before Y.
    let mut b = board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 5.0), (10.0, 5.0), "F.Cu", "X"),
        track(3, (0.0, 10.0), (10.0, 10.0), "F.Cu", "Y"),
        track(4, (0.0, 15.0), (10.0, 15.0), "F.Cu", "X"),
        track(5, (0.0, 20.0), (10.0, 20.0), "F.Cu", "Y"),
    ]);
    b.nets.retain(|n| n.name == "A");
    let (mut c, _) = Connectivity::load(&mut b);
    let nets = |c: &mut Connectivity, b: &Board| {
        c.refresh_unconnected(b);
        c.unconnected()
            .map(|l| c.net_name(l.net).to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(nets(&mut c, &b), ["X", "Y"]);

    // Taken away and put back, track 2 goes last, and Y's first item comes before X's.
    let item = b.remove_item(&id(2)).unwrap();
    b.add_item(id(2), item).unwrap();
    c.update(&b, &[id(2)]);
    assert_eq!(nets(&mut c, &b), ["Y", "X"]);
    assert_fresh(&b, &mut c, "after the put back");

    // A name whose last item goes is numbered no more.
    b.remove_item(&id(3)).unwrap();
    b.remove_item(&id(5)).unwrap();
    c.commit(&mut b, &[id(3), id(5)]);
    assert_eq!(nets(&mut c, &b), ["X"]);
    assert_fresh(&b, &mut c, "after Y went");

    // Spreading X onto the first track puts X's first item before Y's.
    let mut b = board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", ""),
        track(2, (0.0, 5.0), (10.0, 5.0), "F.Cu", "Y"),
        track(3, (0.0, 10.0), (10.0, 10.0), "F.Cu", "Y"),
        footprint(4, (0.0, 0.0), &[smd(5, "1", (0.0, 0.0), "X")]),
        footprint(6, (50.0, 0.0), &[smd(7, "1", (0.0, 0.0), "X")]),
    ]);
    b.nets.clear();
    let mut c = Connectivity::build(&b);
    assert_eq!(nets(&mut c, &b), ["Y", "X"]);
    assert_eq!(c.commit(&mut b, &[]), [change(1, Some("X"))]);
    assert_eq!(nets(&mut c, &b), ["X", "Y"]);
    assert_fresh(&b, &mut c, "after X spread");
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
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 2);
    assert_fresh(&b, &mut c, "after the split");

    // And joining it again.
    b.move_items(&[id(2)], at(0.0, -50.0)).unwrap();
    c.commit(&mut b, &[id(2)]);
    assert_eq!(c.clusters().len(), 1);
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 0);
    assert_fresh(&b, &mut c, "after the join");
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
    assert_fresh(&b, &mut c, "after the move");

    // Moving it back flashes the ring again.
    b.move_items(&[id(2)], at(0.0, -10.0)).unwrap();
    c.update(&b, &[id(2)]);
    assert_eq!(copper(&c, &b), 3);
    assert_eq!(c.take_flash_changes(), [id(1)]);

    // A via that goes is forgotten, and isn't named.
    b.remove_item(&id(1)).unwrap();
    c.commit(&mut b, &[id(1)]);
    assert!(c.take_flash_changes().is_empty());
    assert_fresh(&b, &mut c, "after the via went");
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
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 1);
    assert_fresh(&b, &mut c, "after the move");
}

#[test]
fn an_item_put_back_after_one_was_taken_away_goes_last() {
    let mut b = board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 5.0), (10.0, 5.0), "F.Cu", "A"),
        track(3, (0.0, 10.0), (10.0, 10.0), "F.Cu", "A"),
        track(4, (0.0, 15.0), (10.0, 15.0), "F.Cu", "A"),
    ]);
    let (mut c, _) = Connectivity::load(&mut b);
    b.remove_item(&id(2)).unwrap();
    c.commit(&mut b, &[id(2)]);
    assert_fresh(&b, &mut c, "after track 2 went");

    // Track 3 is second now, and goes third, the place it had before track 2 went.
    let item = b.remove_item(&id(3)).unwrap();
    b.add_item(id(3), item).unwrap();
    c.commit(&mut b, &[id(3)]);
    assert_fresh(&b, &mut c, "after track 3 was put back");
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
    assert_fresh(&b, &mut c, "after the move");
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
    assert_fresh(&b, &mut c, "after the first part");

    let track = b.remove_item(&id(5)).unwrap();
    b.add_item(id(5), track).unwrap();
    c.update(&b, &[id(5), id(5)]);
    assert_fresh(&b, &mut c, "after the track");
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
    assert_fresh(&b, &mut c, "after the far moves");

    // A pad that loses its copper leaves the engine; a track on silkscreen stays as a node.
    if let Some(BoardItem::Pad(pad)) = b.item_mut(&id(4)) {
        pad.set_layer_set(LayerSet::from_layers(&[PcbLayerId::F_SILKS]));
    }
    if let Some(BoardItem::Track(track)) = b.item_mut(&id(5)) {
        track.layer = PcbLayerId::F_SILKS;
    }
    c.commit(&mut b, &[id(3), id(5)]);
    assert!(c.anchors(&id(4)).is_empty());
    assert_fresh(&b, &mut c, "after the copper went");
}

#[test]
fn a_via_that_takes_its_drill_from_its_net_is_searched_again() {
    // On In1.Cu the via is its hole: 0.2 mm on no net, 1.0 mm on POWER, which reaches the
    // track. Its net changes in the commit that moves the part onto it. KiCad doesn't search it
    // again; here the commit does, so it finds the contact its new hole makes.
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
    assert_fresh(&b, &mut c, "after the load");

    b.move_items(&[id(10)], at(20.0, 0.0)).unwrap();
    let changes = c.commit(&mut b, &[id(10)]);
    assert_eq!(changes, [change(1, Some("POWER"))]);
    assert_eq!(c.touching(&id(1)), ids(&[2, 11]));
    assert_fresh(&b, &mut c, "after the commit");
}

#[test]
fn missing_connections_are_worked_out_when_asked() {
    let mut b = part_track_and_zone();
    let (mut c, _) = Connectivity::load(&mut b);
    assert!(c.unconnected_current());
    b.move_items(&[id(1)], at(10.0, 0.0)).unwrap();
    c.commit(&mut b, &[id(1)]);
    assert!(!c.unconnected_current());
    c.refresh_unconnected(&b);
    assert!(c.unconnected_current());
    assert_eq!(c.unconnected_count(), 0);

    // An update leaves them to be worked out too.
    b.move_items(&[id(1)], at(-10.0, 0.0)).unwrap();
    c.update(&b, &[id(1)]);
    assert!(!c.unconnected_current());
    c.refresh_unconnected(&b);
    assert_eq!(c.unconnected_count(), 1);
}

#[test]
#[should_panic(expected = "the missing connections are out of date")]
fn reading_missing_connections_an_edit_left_fails() {
    let mut b = part_track_and_zone();
    let (mut c, _) = Connectivity::load(&mut b);
    b.move_items(&[id(1)], at(10.0, 0.0)).unwrap();
    c.commit(&mut b, &[id(1)]);
    c.unconnected_count();
}

#[test]
fn missing_connections_left_over_several_edits_are_those_of_each_edit() {
    // Nets are numbered again on the way, as in `nets_the_list_lacks_are_numbered_by_their_first_item`.
    let mut b = board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 5.0), (10.0, 5.0), "F.Cu", "X"),
        track(3, (0.0, 10.0), (10.0, 10.0), "F.Cu", "Y"),
        track(4, (0.0, 15.0), (10.0, 15.0), "F.Cu", "X"),
        track(5, (0.0, 20.0), (10.0, 20.0), "F.Cu", "Y"),
    ]);
    b.nets.retain(|n| n.name == "A");
    let (mut each, _) = Connectivity::load(&mut b);
    let mut last = each.clone();
    let item = b.remove_item(&id(2)).unwrap();
    b.add_item(id(2), item).unwrap();
    for c in [&mut each, &mut last] {
        c.update(&b, &[id(2)]);
    }
    each.refresh_unconnected(&b);
    b.remove_item(&id(3)).unwrap();
    let mut other = b.clone();
    each.commit(&mut b, &[id(3)]);
    each.refresh_unconnected(&b);
    last.commit(&mut other, &[id(3)]);
    assert!(b == other);
    last.refresh_unconnected(&b);
    assert!(last == each, "{:?}", last.difference(&each, &b));
    assert_fresh(&b, &mut last, "after the edits");

    // Small moves of the parts of a demo board, one after another.
    let mut b = vendor("demos/pic_programmer/pic_programmer.kicad_pcb");
    let parts: Vec<ItemId> = b
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) if matches!(b.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .take(12)
        .collect();
    let (mut each, _) = Connectivity::load(&mut b);
    let mut last = each.clone();
    let mut other = b.clone();
    for (i, part) in parts.iter().enumerate() {
        let step = at(if i % 2 == 0 { 1.5 } else { -0.7 }, 0.4);
        b.move_items(&[*part], step).unwrap();
        other.move_items(&[*part], step).unwrap();
        let changes = each.commit(&mut b, &[*part]);
        assert_eq!(last.commit(&mut other, &[*part]), changes);
        each.refresh_unconnected(&b);
    }
    assert!(b == other);
    last.refresh_unconnected(&b);
    assert!(last == each, "{:?}", last.difference(&each, &b));
    assert_fresh(&b, &mut last, "after the moves");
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

/// One change to a board, worked out once and made to both boards of a run.
enum Op {
    Move(ItemId, Vector2I),
    Turn(ItemId, f64),
    /// Taken away and added again, which puts it at the end of the board's list.
    PutBack(ItemId),
    /// An item and all it owns taken away.
    Delete(ItemId),
    /// New items, and whether each is top-level.
    Add(Vec<(ItemId, BoardItem, bool)>),
    Replace(ItemId, BoardItem),
}

fn apply(board: &mut Board, op: &Op) {
    match op {
        // A move out of the range is refused and changes nothing.
        Op::Move(id, by) => {
            let _ = board.move_items(&[*id], *by);
        }
        Op::Turn(id, angle) => {
            let Some(BoardItem::Footprint(fp)) = board.item(id) else {
                unreachable!()
            };
            let centre = fp.position();
            let _ = board.rotate_footprint(id, centre, EdaAngle(*angle));
        }
        Op::PutBack(id) => {
            let item = board.remove_item(id).unwrap();
            board.add_item(*id, item).unwrap();
        }
        Op::Delete(id) => {
            let item = board.item(id).cloned().unwrap();
            for child in Board::referenced_ids(&item) {
                board.remove_owned_item(&child);
            }
            board.remove_item(id).unwrap();
        }
        Op::Add(items) => {
            for (id, item, top) in items {
                if *top {
                    board.add_item(*id, item.clone()).unwrap();
                } else {
                    board.add_owned_item(*id, item.clone()).unwrap();
                }
            }
        }
        Op::Replace(id, item) => {
            board.replace_item(id, item.clone()).unwrap();
        }
    }
}

/// What a step changed: each item before and after, `None` where there was none, and whether
/// it is top-level.
type Record = Vec<(ItemId, Option<BoardItem>, Option<BoardItem>, bool)>;

/// The items of a board's list of one kind, in its order.
fn top_level(board: &Board, kind: impl Fn(&BoardItem) -> bool) -> Vec<ItemId> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .filter(|id| board.item(id).is_some_and(&kind))
        .collect()
}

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
    tracks: Vec<ItemId>,
    vias: Vec<ItemId>,
    zones: Vec<ItemId>,
    /// The vias the run made blind.
    blind: Vec<ItemId>,
    /// Items with anchors a pad can be moved onto.
    targets: Vec<ItemId>,
    /// The number of the next new ID.
    next_id: u32,
    done: Vec<Record>,
    undone: Vec<Record>,
    /// How many times each thing happened, to show what a run covered.
    tally: Tally,
    /// The missing connections as last checked.
    lines: Vec<Unconnected>,
}

#[derive(Debug, Default)]
struct Tally {
    edits: usize,
    undos: usize,
    redos: usize,
    net_changes: usize,
    flash_changes: usize,
    contacts_changed: usize,
    lines_changed: usize,
    /// Each kind of change made.
    kinds: std::collections::BTreeMap<&'static str, usize>,
}

impl Run {
    fn new(name: &str, path: &str, seed: u64) -> Run {
        let mut board = vendor(path);
        let mut single_board = board.clone();
        let (engine, _) = Connectivity::load_on(&mut board, 4);
        let (single, _) = Connectivity::load_on(&mut single_board, 1);
        let parts = top_level(&board, |item| {
            matches!(item, BoardItem::Footprint(fp)
                if fp.pads.iter().any(|p| !engine.anchors(p).is_empty()))
        });
        let tracks = top_level(&board, |item| {
            matches!(item, BoardItem::Track(_) | BoardItem::Arc(_))
        });
        let vias = top_level(&board, |item| matches!(item, BoardItem::Via(_)));
        let zones = top_level(&board, |item| matches!(item, BoardItem::Zone(_)));
        let mut targets: Vec<ItemId> = board
            .items()
            .filter(|(_, item)| matches!(item, BoardItem::Pad(_) | BoardItem::Track(_)))
            .map(|(id, _)| *id)
            .filter(|id| !engine.anchors(id).is_empty())
            .collect();
        targets.sort_unstable();
        assert!(parts.len() > 3 && targets.len() > 10, "{name}");
        println!("{name}: seed {seed:#x}");
        let lines = engine.unconnected().copied().collect();
        let mut run = Run {
            name: name.to_string(),
            seed,
            step: 0,
            board,
            engine,
            single: (single_board, single),
            numbers: Numbers(seed),
            parts,
            tracks,
            vias,
            zones,
            blind: Vec::new(),
            targets,
            next_id: 3_000_000_000,
            done: Vec::new(),
            undone: Vec::new(),
            tally: Tally::default(),
            lines,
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

    /// The engine equals a fresh build, and the one on one thread equals it. Their missing
    /// connections are worked out on copies, so the engines keep the nets left dirty.
    fn check(&mut self, what: &str) {
        let context = self.context(what);
        let mut engine = self.engine.clone();
        assert_fresh(&self.board, &mut engine, &context);
        let mut single = self.single.1.clone();
        single.refresh_unconnected(&self.single.0);
        if engine != single {
            let difference = engine.difference(&single, &self.board);
            panic!("{context}: one thread differs: {difference:?}");
        }
        assert!(self.board == self.single.0, "{context}: the boards differ");
        let lines: Vec<Unconnected> = engine.unconnected().copied().collect();
        if lines != self.lines {
            self.tally.lines_changed += 1;
            self.lines = lines;
        }
    }

    /// An item of `list` that is on the board now.
    fn pick(&mut self, list: fn(&Run) -> &Vec<ItemId>) -> Option<ItemId> {
        let here: Vec<ItemId> = list(self)
            .iter()
            .copied()
            .filter(|id| self.board.item(id).is_some())
            .collect();
        let at = self.numbers.below(here.len());
        here.get(at).copied()
    }

    fn new_id(&mut self) -> ItemId {
        loop {
            self.next_id += 1;
            let id = id(self.next_id);
            if self.board.item(&id).is_none() {
                return id;
            }
        }
    }

    /// An offset that puts one of `from`'s anchors onto another item's, or a little one.
    fn offset(&mut self, from: &ItemId, little: f64) -> Vector2I {
        if self.numbers.below(3) > 0 {
            let anchors = self.engine.anchors(from).to_vec();
            let target = self.targets[self.numbers.below(self.targets.len())];
            let to = self.engine.anchors(&target).to_vec();
            if !anchors.is_empty() && !to.is_empty() {
                let a = anchors[self.numbers.below(anchors.len())];
                let b = to[self.numbers.below(to.len())];
                return b - a;
            }
        }
        let mut d = || mm((self.numbers.below(2001) as f64 / 1000.0 - 1.0) * little);
        Vector2I::new(d(), d())
    }

    /// A part's own pad, to name beside it now and then.
    fn pad_of(&mut self, part: &ItemId) -> Option<ItemId> {
        match self.board.item(part) {
            Some(BoardItem::Footprint(fp)) if !fp.pads.is_empty() => {
                let pads = fp.pads.clone();
                Some(pads[self.numbers.below(pads.len())])
            }
            _ => None,
        }
    }

    /// A copy of a top-level item under new IDs, with all it owns that has copper or a field.
    fn copy(&mut self, from: ItemId) -> Op {
        let mut item = self.board.item(&from).cloned().unwrap();
        let mut owned = Vec::new();
        if let BoardItem::Footprint(fp) = &mut item {
            for list in [&mut fp.fields, &mut fp.drawings, &mut fp.pads] {
                for child in list.iter_mut() {
                    let copy = self.board.item(child).cloned().unwrap();
                    *child = self.new_id();
                    owned.push((*child, copy, false));
                }
            }
            fp.zones.clear();
            fp.points.clear();
            fp.groups.clear();
            fp.constraints.clear();
        }
        let id = self.new_id();
        owned.push((id, item, true));
        Op::Add(owned)
    }

    /// One edit, as a list of changes and the IDs to name: moves and turns of parts, a part
    /// put back at the end of the list, moves of tracks, vias and zones, a via's layers, items
    /// taken away and copies added under new IDs.
    fn plan(&mut self) -> Option<(Vec<Op>, Vec<ItemId>, Vec<&'static str>)> {
        let (mut ops, mut named, mut what) = (Vec::new(), Vec::new(), Vec::new());
        match self.numbers.below(14) {
            0..=3 => {
                let count = 1 + self.numbers.below(3);
                for _ in 0..count {
                    let part = self.pick(|r| &r.parts)?;
                    if self.numbers.below(2) == 0 {
                        what.push("move part");
                        let pad = self.pad_of(&part)?;
                        let by = self.offset(&pad, 10.0);
                        ops.push(Op::Move(part, by));
                    } else {
                        what.push("turn part");
                        let angle = [90.0, -90.0, 180.0, 45.0, 30.0][self.numbers.below(5)];
                        ops.push(Op::Turn(part, angle));
                    }
                    named.push(part);
                    if self.numbers.below(4) == 0 {
                        named.extend(self.pad_of(&part));
                    }
                }
                if self.numbers.below(4) == 0 {
                    what.push("put back part");
                    ops.push(Op::PutBack(named[0]));
                }
            }
            4 | 12 => {
                let track = self.pick(|r| &r.tracks)?;
                what.push("move track");
                let by = self.offset(&track, 2.0);
                ops.push(Op::Move(track, by));
                named.push(track);
            }
            5 => {
                let via = self.pick(|r| &r.vias)?;
                what.push("move via");
                let by = self.offset(&via, 2.0);
                ops.push(Op::Move(via, by));
                named.push(via);
            }
            6 => {
                let zone = self.pick(|r| &r.zones)?;
                what.push("move zone");
                let by = self.offset(&zone, 5.0);
                ops.push(Op::Move(zone, by));
                named.push(zone);
            }
            7 => {
                // A via made blind is made through again now and then.
                let kind = self.numbers.below(3);
                let via = if kind == 2 {
                    self.pick(|r| &r.blind)?
                } else {
                    self.pick(|r| &r.vias)?
                };
                let Some(BoardItem::Via(v)) = self.board.item(&via) else {
                    unreachable!()
                };
                let mut v = v.clone();
                if kind == 0 {
                    what.push("via's unused layers");
                    let remove = !v.remove_unconnected();
                    v.set_remove_unconnected(remove);
                } else if v.via_type == ViaType::Through {
                    what.push("via made blind");
                    v.via_type = ViaType::Blind;
                    v.set_layer_pair(PcbLayerId::F_CU, PcbLayerId::IN1_CU);
                    self.blind.push(via);
                } else {
                    what.push("via made through");
                    v.via_type = ViaType::Through;
                    v.set_layer_pair(PcbLayerId::F_CU, PcbLayerId::B_CU);
                }
                ops.push(Op::Replace(via, BoardItem::Via(v)));
                named.push(via);
            }
            8..=9 => {
                let (kind, id) = match self.numbers.below(3) {
                    0 => ("delete track", self.pick(|r| &r.tracks)?),
                    1 => ("delete via", self.pick(|r| &r.vias)?),
                    _ => ("delete part", self.pick(|r| &r.parts)?),
                };
                what.push(kind);
                ops.push(Op::Delete(id));
                named.push(id);
            }
            10..=11 => {
                let (kind, from) = match self.numbers.below(4) {
                    0 => ("copy track", self.pick(|r| &r.tracks)?),
                    1 => ("copy via", self.pick(|r| &r.vias)?),
                    2 => ("copy zone", self.pick(|r| &r.zones)?),
                    _ => ("copy part", self.pick(|r| &r.parts)?),
                };
                what.push(kind);
                let op = self.copy(from);
                let Op::Add(items) = &op else { unreachable!() };
                let id = items.last().unwrap().0;
                ops.push(op);
                named.push(id);
                // Left where it is, it lies on the item it copies.
                if self.numbers.below(2) == 0 {
                    let by = self.offset(&from, 2.0);
                    ops.push(Op::Move(id, by));
                }
                let list = match kind {
                    "copy track" => &mut self.tracks,
                    "copy via" => &mut self.vias,
                    "copy zone" => &mut self.zones,
                    _ => &mut self.parts,
                };
                list.push(id);
            }
            _ => {
                let part = self.pick(|r| &r.parts)?;
                what.push("put back part");
                ops.push(Op::PutBack(part));
                named.push(part);
            }
        }
        Some((ops, named, what))
    }

    /// The items and all they own, as they are now, and whether each is top-level.
    fn snapshot(&self, ids: &[ItemId]) -> Vec<(ItemId, Option<BoardItem>, bool)> {
        let mut out = Vec::new();
        for id in ids {
            let item = self.board.item(id).cloned();
            if let Some(item) = &item {
                for child in Board::referenced_ids(item) {
                    out.push((child, self.board.item(&child).cloned(), false));
                }
            }
            out.push((*id, item, true));
        }
        out
    }

    fn edit(&mut self) -> String {
        let (ops, named, what) = loop {
            if let Some(plan) = self.plan() {
                break plan;
            }
        };
        self.tally.edits += 1;
        for kind in &what {
            *self.tally.kinds.entry(*kind).or_default() += 1;
        }
        // The items as they were, with every item the edit adds, which wasn't there.
        let mut before = self.snapshot(&named);
        for op in &ops {
            if let Op::Add(items) = op {
                for (id, _, top) in items {
                    before.push((*id, None, *top));
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        before.retain(|(id, _, _)| seen.insert(*id));
        for board in [&mut self.board, &mut self.single.0] {
            for op in &ops {
                apply(board, op);
            }
        }
        let net_board = self.board.clone();
        let changes = self.engine.commit(&mut self.board, &named);
        let single = self.single.1.commit(&mut self.single.0, &named);
        assert_eq!(changes, single, "{}", self.context("net changes"));
        self.tally.net_changes += changes.len();

        let mut record: Record = before
            .into_iter()
            .map(|(id, before, top)| (id, before, self.board.item(&id).cloned(), top))
            .collect();
        for change in &changes {
            if seen.insert(change.id) {
                record.push((
                    change.id,
                    net_board.item(&change.id).cloned(),
                    self.board.item(&change.id).cloned(),
                    false,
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

    /// Puts back the items of a record, as before or after: those that weren't there go, those
    /// that were come back, at the end of the board's list.
    fn restore(&mut self, record: &Record, after: bool) {
        let ids: Vec<ItemId> = record.iter().map(|(id, _, _, _)| *id).collect();
        for board in [&mut self.board, &mut self.single.0] {
            for (id, before, later, top) in record {
                let want = if after { later } else { before };
                match (board.item(id).is_some(), want) {
                    (true, None) if *top => {
                        board.remove_item(id);
                    }
                    (true, None) => {
                        board.remove_owned_item(id);
                    }
                    (true, Some(item)) => {
                        board.replace_item(id, item.clone());
                    }
                    (false, Some(item)) if *top => board.add_item(*id, item.clone()).unwrap(),
                    (false, Some(item)) => board.add_owned_item(*id, item.clone()).unwrap(),
                    (false, None) => {}
                }
            }
        }
        self.engine.update(&self.board, &ids);
        self.single.1.update(&self.single.0, &ids);
    }

    fn step(&mut self) {
        self.step += 1;
        let touching = pad_contacts(&self.parts, &self.engine, &self.board);
        // A redo can follow only an undo, so it comes more often when it can.
        let what = match self.numbers.below(10) {
            6..=7 if !self.done.is_empty() => {
                let record = self.done.pop().unwrap();
                self.restore(&record, false);
                self.undone.push(record);
                "undo".to_string()
            }
            0..=1 | 8..=9 if !self.undone.is_empty() => {
                let record = self.undone.pop().unwrap();
                self.restore(&record, true);
                self.done.push(record);
                "redo".to_string()
            }
            _ => self.edit(),
        };
        let flashed = self.engine.take_flash_changes();
        assert_eq!(flashed, self.single.1.take_flash_changes());
        self.tally.flash_changes += flashed.len();
        self.tally.undos += usize::from(what == "undo");
        self.tally.redos += usize::from(what == "redo");
        if pad_contacts(&self.parts, &self.engine, &self.board) != touching {
            self.tally.contacts_changed += 1;
        }
        // The engines work out their missing connections on every third step only, so dirty
        // nets build up across the edits, undos, redos and renumbering in between.
        if self.step.is_multiple_of(3) {
            self.engine.refresh_unconnected(&self.board);
            self.single.1.refresh_unconnected(&self.single.0);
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

/// The kinds of change a run makes when the board has the items for them.
const KINDS: &[&str] = &[
    "move part",
    "turn part",
    "put back part",
    "move track",
    "move via",
    "move zone",
    "via's unused layers",
    "via made blind",
    "via made through",
    "delete track",
    "delete via",
    "delete part",
    "copy track",
    "copy via",
    "copy zone",
    "copy part",
];

/// A run of `steps` steps. With `every_kind`, it must make every kind of change, and with
/// `flashing`, change the copper layers of a pad or via.
fn random_run(name: &str, path: &str, seed: u64, steps: usize, every_kind: bool, flashing: bool) {
    let mut run = Run::new(name, path, seed);
    let zones = !run.zones.is_empty();
    for _ in 0..steps {
        run.step();
    }
    println!("{name}: {:?}", run.tally);
    // The run must reach what it is there to check.
    let t = &run.tally;
    assert!(t.undos > 0 && t.redos > 0, "{name}: {t:?}");
    assert!(
        t.contacts_changed > steps / 10 && t.lines_changed > steps / 10,
        "{name}: {t:?}"
    );
    assert!(!flashing || t.flash_changes > 0, "{name}: {t:?}");
    for kind in KINDS.iter().filter(|_| every_kind) {
        if zones || !kind.contains("zone") {
            assert!(t.kinds.contains_key(kind), "{name}: no {kind}: {t:?}");
        }
    }
}

#[test]
fn incremental_equals_full() {
    for (name, path, seed, flashing) in [
        (
            "pic_programmer",
            "demos/pic_programmer/pic_programmer.kicad_pcb",
            0x5eed_0001,
            false,
        ),
        (
            "issue22267",
            "qa/data/pcbnew/issue22267.kicad_pcb",
            0x5eed_0002,
            false,
        ),
        (
            "issue24312",
            "qa/data/pcbnew/issue24312/issue24312.kicad_pcb",
            0x5eed_0003,
            false,
        ),
        // Zones, and pads and vias with copper only where something touches them.
        (
            "connect",
            "qa/data/pcbnew/connect/connect.kicad_pcb",
            0x5eed_0006,
            true,
        ),
    ] {
        random_run(name, path, seed, 300, true, flashing);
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
        random_run(name, path, seed, 40, false, name == "vme-wren");
    }
}
