// Ported from KiCad: qa/tests/pcbnew/test_connectivity_clusters.cpp (checkClustersAreConnectedComponents, ZoneUpdateKeepsViaOnItsOwnZone, ZoneMovedOffViaTakesRemainingZoneNet), qa/tests/pcbnew/test_connectivity_arc_endpoint_in_pad.cpp (ArcEndingInsidePadIsConnected) @ 97647cd
// Deliberate differences: KiCad's tests fill the zones first; these use the fills the files hold, and leave out what needs a refill, a commit or a cancelled search. The components are checked over every net at once, as `connected` follows copper whatever the nets. The engine is loaded again after a zone moves, where KiCad updates the one it has.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What copper joins, and how nets spread through it.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::collections::{HashMap, HashSet, VecDeque};

use lf_board::{Board, BoardItem, ItemId, PcbLayerId, ZoneFillMode};
use lf_conformance::manifest::workspace_root;
use lf_conformance::{Allowlist, Manifest};
use lf_connectivity::{ConnectedOptions, Connectivity, NetChange, spread_nets};
use lf_geom::Vector2I;
use support::{board, board_with, footprint, id, line, pad, smd, square, track, vendor, via, zone};

const NO_INNER: &str = "(remove_unused_layers yes) (keep_end_layers yes)";

fn net(board: &Board, n: u32) -> Option<&str> {
    board.item(&id(n)).expect("the item is there").net()
}

fn change(n: u32, net: Option<&str>) -> NetChange {
    NetChange {
        id: id(n),
        net: net.map(str::to_string),
    }
}

/// Loads `board` and gives the changes.
fn load(board: &mut Board) -> Vec<NetChange> {
    Connectivity::load(board).1
}

fn ids(numbers: &[u32]) -> Vec<ItemId> {
    numbers.iter().map(|n| id(*n)).collect()
}

/// A footprint numbered one below its pad, which is at `at`.
fn pad_at(n: u32, at: (f64, f64), on: &str) -> String {
    footprint(n - 1, (0.0, 0.0), &[smd(n, "1", at, on)])
}

/// A pad the part leaves free, on the net KiCad makes for it.
fn free_pad(n: u32, at: (f64, f64), on: &str, pin_type: &str) -> String {
    let body = format!("(size 1 1) (layers \"F.Cu\") (pintype \"{pin_type}\")");
    footprint(n - 1, (0.0, 0.0), &[pad(n, "1", "smd rect", at, &body, on)])
}

#[test]
fn a_loose_track_takes_the_pads_net() {
    let mut b = board(&[
        track(1, (5.0, 0.0), (10.0, 0.0), "B.Cu", ""),
        track(2, (0.0, 0.0), (5.0, 0.0), "F.Cu", ""),
        via(3, (5.0, 0.0), "", ""),
        // A shape changes as a track does.
        line(4, (10.0, 0.0), (12.0, 0.0), "B.Cu", "OLD"),
        // It touches nothing.
        track(5, (0.0, 5.0), (5.0, 5.0), "F.Cu", ""),
        pad_at(11, (0.0, 0.0), "A"),
    ]);
    let expected = [1, 2, 3, 4].map(|n| change(n, Some("A")));
    assert_eq!(load(&mut b), expected);
    for n in [1, 2, 3, 4, 11] {
        assert_eq!(net(&b, n), Some("A"), "{n}");
    }
    assert_eq!(net(&b, 5), None);
}

#[test]
fn pads_that_disagree_change_nothing() {
    let items = |nets: [&str; 3]| {
        [
            track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", ""),
            pad_at(11, (0.0, 0.0), nets[0]),
            pad_at(21, (5.0, 0.0), nets[1]),
            pad_at(31, (10.0, 0.0), nets[2]),
        ]
    };
    // The order doesn't matter: two against one is still a conflict.
    for nets in [["A", "A", "B"], ["A", "B", "B"], ["B", "A", "A"]] {
        let mut b = board(&items(nets));
        assert_eq!(load(&mut b), [], "{nets:?}");
        assert_eq!(net(&b, 1), None);
    }
    let mut b = board(&items(["A", "A", "A"]));
    assert_eq!(load(&mut b), [change(1, Some("A"))]);
    // A pad with no net has no say.
    let mut b = board(&items(["", "A", ""]));
    assert_eq!(load(&mut b), [change(1, Some("A"))]);
    assert_eq!(net(&b, 11), None);
}

#[test]
fn a_pad_wins_over_tracks_that_came_first() {
    let mut b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        track(2, (5.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        pad_at(11, (10.0, 0.0), "B"),
    ]);
    assert_eq!(load(&mut b), [change(1, Some("B")), change(2, Some("B"))]);
}

#[test]
fn without_pads_the_first_item_wins() {
    let mut b = board(&[
        track(3, (0.0, 0.0), (0.0, 5.0), "F.Cu", ""),
        track(2, (0.0, 0.0), (5.0, 0.0), "F.Cu", "B"),
        track(1, (5.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
    ]);
    assert_eq!(load(&mut b), [change(3, Some("B")), change(1, Some("B"))]);
}

#[test]
fn a_free_pad_does_not_count() {
    const FREE: &str = "/sheet/unconnected-(U1-NC-Pad1)";
    // With no other pad the first item has the say, and here that is a track.
    let on_track = |pad: String| board(&[track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"), pad]);
    let mut b = on_track(free_pad(11, (0.0, 0.0), FREE, "free"));
    assert_eq!(load(&mut b), []);
    // It is the pin type and the net's name together that make a pad free.
    let mut b = on_track(free_pad(11, (0.0, 0.0), FREE, "passive"));
    assert_eq!(load(&mut b), [change(1, Some(FREE))]);
    let mut b = on_track(free_pad(11, (0.0, 0.0), "B", "free"));
    assert_eq!(load(&mut b), [change(1, Some("B"))]);

    // A free pad doesn't conflict with a pad, and keeps its net.
    let mut b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", ""),
        free_pad(11, (0.0, 0.0), FREE, "free"),
        pad_at(21, (5.0, 0.0), "B"),
    ]);
    assert_eq!(load(&mut b), [change(1, Some("B"))]);
    assert_eq!(net(&b, 11), Some(FREE));
}

#[test]
fn a_free_via_keeps_its_net() {
    let items = [
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", ""),
        via(2, (5.0, 0.0), "X", "(free yes)"),
        pad_at(11, (0.0, 0.0), "A"),
    ];
    let mut b = board(&items);
    assert_eq!(load(&mut b), [change(1, Some("A"))]);
    assert_eq!(net(&b, 2), Some("X"));
    // It can still give its own.
    let mut b = board(&items[..2]);
    assert_eq!(load(&mut b), [change(1, Some("X"))]);
    // A zone doesn't change it either.
    let mut b = board(&[
        zone(9, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        via(2, (5.0, 5.0), "", "(free yes)"),
    ]);
    assert_eq!(Connectivity::build(&b).touching(&id(2)), []);
    assert_eq!(load(&mut b), []);
}

/// A via on `on`, over a zone on "B" and one on "A". The net list has "A" before "B".
fn via_over_zones(on: &str) -> Board {
    let fill = square(0.0, 0.0, 10.0);
    board(&[
        track(1, (50.0, 50.0), (60.0, 50.0), "F.Cu", "A"),
        zone(8, "F.Cu", "B", &[&fill], ""),
        zone(9, "B.Cu", "A", &[&fill], ""),
        via(2, (5.0, 5.0), on, ""),
    ])
}

#[test]
fn a_via_between_zones_keeps_a_net_it_touches() {
    for on in ["A", "B"] {
        let mut b = via_over_zones(on);
        assert_eq!(load(&mut b), [], "{on}");
    }
    for on in ["", "C"] {
        let mut b = via_over_zones(on);
        assert_eq!(load(&mut b), [change(2, Some("A"))], "{on:?}");
    }
}

#[test]
fn a_via_never_takes_a_thieving_zones_net() {
    let mut b = via_over_zones("C");
    let thieve = |b: &mut Board, n: u32| match b.item_mut(&id(n)) {
        Some(BoardItem::Zone(z)) => z.set_fill_mode(ZoneFillMode::CopperThieving),
        _ => panic!("no zone {n}"),
    };
    thieve(&mut b, 9);
    assert_eq!(net(&b, 9), None);
    assert_eq!(load(&mut b), [change(2, Some("B"))]);
    // Over thieving zones alone it keeps what it has.
    let mut b = via_over_zones("C");
    thieve(&mut b, 8);
    thieve(&mut b, 9);
    assert_eq!(load(&mut b), []);
    assert_eq!(Connectivity::build(&b).touching(&id(2)), ids(&[8, 9]));
}

#[test]
fn a_via_over_a_zone_without_a_net_loses_its_own() {
    // No net is KiCad's lowest net code.
    let fill = square(0.0, 0.0, 10.0);
    let mut b = board(&[
        zone(8, "F.Cu", "B", &[&fill], ""),
        zone(9, "B.Cu", "", &[&fill], ""),
        via(2, (5.0, 5.0), "C", ""),
    ]);
    assert_eq!(load(&mut b), [change(2, None)]);
    assert_eq!(net(&b, 2), None);
}

#[test]
fn a_via_with_a_track_leaves_the_zones_alone() {
    let mut b = board(&[
        zone(9, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        via(2, (5.0, 5.0), "", ""),
        track(1, (5.0, 5.0), (20.0, 5.0), "B.Cu", "C"),
    ]);
    assert_eq!(load(&mut b), [change(2, Some("C"))]);
}

fn mm(v: f64) -> i32 {
    (v * 1e6).round() as i32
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
fn a_via_keeps_or_changes_its_zones_net_as_the_zones_move() {
    let mut b = vendor("qa/data/pcbnew/issue24312/issue24312.kicad_pcb");
    let at = Vector2I::new(mm(151.8), mm(105.1));
    let (via, _) = b
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Via(v) if v.position == at))
        .expect("the via is there");
    let via = *via;
    // The nets of what the via touches, when that is only zones.
    let zone_nets = |b: &Board, c: &Connectivity| -> HashSet<String> {
        let touching: Vec<_> = c
            .touching(&via)
            .iter()
            .map(|i| b.item(i).unwrap())
            .collect();
        assert!(touching.iter().all(|i| matches!(i, BoardItem::Zone(_))));
        touching
            .iter()
            .filter_map(|i| i.net().map(str::to_string))
            .collect()
    };
    let nets = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<HashSet<_>>();
    let on = |b: &Board| b.item(&via).unwrap().net().map(str::to_string);
    let (power, ground) = (zones_on(&b, "+3V3"), zones_on(&b, "GND"));
    assert!(!power.is_empty() && !ground.is_empty());

    let (c, _) = Connectivity::load(&mut b);
    assert_eq!(zone_nets(&b, &c), nets(&["GND"]));
    assert_eq!(on(&b).as_deref(), Some("GND"));

    // `ZoneUpdateKeepsViaOnItsOwnZone`: a moved zone keeps its old fill, which now covers the
    // via.
    b.move_items(&power, Vector2I::new(mm(1.0), 0)).unwrap();
    let (c, _) = Connectivity::load(&mut b);
    assert_eq!(zone_nets(&b, &c), nets(&["GND", "+3V3"]));
    assert_eq!(on(&b).as_deref(), Some("GND"));

    // `ZoneMovedOffViaTakesRemainingZoneNet`.
    let away = Vector2I::new(mm(100.0), 0);
    let back = Vector2I::new(-away.x, 0);
    b.move_items(&ground, away).unwrap();
    let (c, changes) = Connectivity::load(&mut b);
    assert_eq!(zone_nets(&b, &c), nets(&["+3V3"]));
    assert_eq!(on(&b).as_deref(), Some("+3V3"));
    assert!(changes.contains(&NetChange {
        id: via,
        net: Some("+3V3".to_string())
    }));

    b.move_items(&power, away).unwrap();
    b.move_items(&ground, back).unwrap();
    let (c, _) = Connectivity::load(&mut b);
    assert_eq!(on(&b).as_deref(), Some("GND"));
    let joined = c.connected(&via, ConnectedOptions::default());
    assert!(joined.iter().any(|i| ground.contains(i)));
}

#[test]
fn nets_do_not_spread_through_a_zone() {
    let mut b = board(&[
        zone(9, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        track(1, (2.0, 2.0), (4.0, 2.0), "F.Cu", ""),
        track(2, (2.0, 8.0), (4.0, 8.0), "F.Cu", "C"),
        pad_at(11, (7.0, 7.0), "A"),
    ]);
    assert_eq!(load(&mut b), []);
    let c = Connectivity::build(&b);
    assert_eq!(c.touching(&id(9)), ids(&[1, 2, 11]));
}

/// A part with pads "1", "1", "2", "3", "" and "", 5 mm apart, the first on net A, and a
/// loose track on each of the others. `more` goes inside it.
fn jumper(more: &str) -> Board {
    let pads = ["1", "1", "2", "3", "", ""]
        .iter()
        .enumerate()
        .map(|(i, number)| {
            let (n, on) = (11 + i as u32, if i == 0 { "A" } else { "" });
            smd(n, number, (5.0 * i as f64, 0.0), on)
        });
    let mut parts = vec![more.to_string()];
    parts.extend(pads);
    let mut items: Vec<String> = (2..=6)
        .map(|n| {
            let x = 5.0 * f64::from(n - 1);
            track(n, (x, 0.0), (x, 5.0), "F.Cu", "")
        })
        .collect();
    items.push(footprint(10, (0.0, 0.0), &parts));
    board(&items)
}

#[test]
fn jumper_pads_join() {
    let duplicates = "(duplicate_pad_numbers_are_jumpers yes)";
    let mut b = jumper(duplicates);
    let (c, changes) = Connectivity::load(&mut b);
    assert_eq!(changes, [change(2, Some("A"))]);
    assert_eq!(c.touching(&id(11)), ids(&[12]));
    assert_eq!(c.touching(&id(12)), ids(&[2, 11]));
    // KiCad counts no number as a number like any other.
    assert_eq!(c.touching(&id(15)), ids(&[5, 16]));
    assert_eq!(
        c.connected(&id(2), ConnectedOptions::default()),
        ids(&[11, 12])
    );

    let mut b = jumper("(duplicate_pad_numbers_are_jumpers no)");
    let (c, changes) = Connectivity::load(&mut b);
    assert_eq!(changes, []);
    assert_eq!(c.touching(&id(11)), ids(&[]));

    // A group joins every pad with one of its numbers, so both of "1" join too.
    let mut b = jumper("(jumper_pad_groups (\"1\" \"3\" \"9\"))");
    let (c, changes) = Connectivity::load(&mut b);
    assert_eq!(changes, [change(2, Some("A")), change(4, Some("A"))]);
    assert_eq!(c.touching(&id(11)), ids(&[12, 14]));
    assert_eq!(c.touching(&id(12)), ids(&[2, 11, 14]));
    assert_eq!(c.touching(&id(14)), ids(&[4, 11, 12]));
}

#[test]
fn jumper_pads_on_two_nets_disagree() {
    let mut b = board(&[
        track(1, (5.0, 0.0), (5.0, 5.0), "F.Cu", ""),
        footprint(
            10,
            (0.0, 0.0),
            &[
                "(duplicate_pad_numbers_are_jumpers yes)".to_string(),
                smd(11, "1", (0.0, 0.0), "A"),
                smd(12, "1", (5.0, 0.0), "B"),
            ],
        ),
        // A jumper stays within its part.
        pad_at(21, (20.0, 0.0), "A"),
    ]);
    let (c, changes) = Connectivity::load(&mut b);
    assert_eq!(changes, []);
    assert_eq!(c.touching(&id(11)), ids(&[12]));
}

#[test]
fn items_without_a_net_join_nothing_into_a_net() {
    let mut b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", ""),
        via(2, (5.0, 0.0), "", ""),
        pad_at(11, (0.0, 0.0), ""),
    ]);
    assert_eq!(load(&mut b), []);
    assert_eq!(spread_nets(&mut b), 0);
}

#[test]
fn connected_follows_copper_whatever_the_nets() {
    let b = board(&[
        zone(
            9,
            "F.Cu",
            "A",
            &[&square(0.0, 0.0, 10.0), &square(20.0, 0.0, 10.0)],
            "",
        ),
        track(1, (5.0, 5.0), (5.0, 20.0), "F.Cu", "A"),
        track(2, (5.0, 20.0), (9.0, 20.0), "F.Cu", "B"),
        track(3, (2.0, 2.0), (2.0, -20.0), "F.Cu", "C"),
        // On the zone's other island.
        track(4, (25.0, 5.0), (25.0, 20.0), "F.Cu", "A"),
        pad_at(11, (9.0, 20.0), "B"),
    ]);
    let c = Connectivity::build(&b);
    let connected = |n: u32, direct, exclude_zones| {
        c.connected(
            &id(n),
            ConnectedOptions {
                direct,
                exclude_zones,
            },
        )
    };
    assert_eq!(connected(2, false, false), ids(&[9, 1, 3, 11]));
    assert_eq!(connected(2, true, false), ids(&[1, 11]));
    assert_eq!(connected(2, false, true), ids(&[1, 11]));
    assert_eq!(connected(1, true, true), ids(&[2]));
    assert_eq!(connected(3, false, true), ids(&[]));
    // The two islands aren't joined, though both are the zone's.
    assert_eq!(connected(4, false, false), ids(&[9]));
    assert_eq!(connected(9, false, false), ids(&[1, 2, 3, 4, 11]));
    assert_eq!(connected(9, true, false), ids(&[1, 3, 4]));
    // A zone has no part in a search without zones.
    assert_eq!(connected(9, false, true), ids(&[]));
    assert_eq!(connected(9, true, true), ids(&[]));
    assert_eq!(connected(99, false, false), ids(&[]));
}

/// The layers of item `n` with copper.
fn copper(board: &Board, c: &Connectivity, n: u32) -> Vec<PcbLayerId> {
    c.flashing().copper_layers(board, &id(n)).seq()
}

#[test]
fn flashing_follows_the_nets_that_spread() {
    let (f, in1, in2, b_cu) = (
        PcbLayerId::F_CU,
        PcbLayerId::IN1_CU,
        PcbLayerId(6),
        PcbLayerId::B_CU,
    );
    let mut b = board(&[
        via(1, (0.0, 0.0), "A", NO_INNER),
        track(2, (0.0, 0.0), (5.0, 0.0), "In1.Cu", ""),
        // The via and its track both take the pad's net.
        via(3, (20.0, 0.0), "A", NO_INNER),
        track(4, (20.0, 0.0), (25.0, 0.0), "In2.Cu", "A"),
        pad_at(11, (20.0, 0.0), "B"),
    ]);
    let before = Connectivity::build(&b);
    assert_eq!(copper(&b, &before, 1), [f, b_cu]);
    let (c, _) = Connectivity::load(&mut b);
    assert_eq!(copper(&b, &c, 1), [f, b_cu, in1]);
    assert_eq!(copper(&b, &c, 3), [f, b_cu, in2]);
    assert_same(&b, &c, &Connectivity::build(&b));
}

#[test]
fn flashing_uses_the_drill_of_the_vias_new_net() {
    // Neither via has copper of its own on the inner layers: there it is its hole. The first
    // has no drill, so its hole is its net class's, and reaches the other only on POWER.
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
            via(2, (0.6, 0.0), "", NO_INNER),
            pad_at(11, (0.0, 0.0), "POWER"),
        ],
    );
    assert_eq!(copper(&b, &Connectivity::build(&b), 2).len(), 2);
    let (c, changes) = Connectivity::load(&mut b);
    assert_eq!(changes.len(), 2);
    assert_eq!(copper(&b, &c, 1).len(), 4);
    assert_eq!(copper(&b, &c, 2).len(), 4);
    assert_same(&b, &c, &Connectivity::build(&b));
}

#[test]
fn a_load_searches_a_via_again_with_its_new_nets_drill() {
    // On In1.Cu the via is its hole: 0.2 mm until it is on POWER, then 1.0 mm, which reaches
    // the track. KiCad doesn't search again and finds the contact at the next load; here the
    // load searches the via again, so the engine is one built from the board. Nets don't spread
    // again, so the track takes POWER at the next load, as in KiCad.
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
            pad_at(11, (0.0, 0.0), "POWER"),
        ],
    );
    let (c, changes) = Connectivity::load(&mut b);
    assert_eq!(changes, [change(1, Some("POWER"))]);
    assert_eq!(c.touching(&id(1)), ids(&[2, 11]));
    assert!(c.unconnected_current());
    assert!(c == Connectivity::build(&b));
    let (c, changes) = Connectivity::load(&mut b);
    assert_eq!(changes, [change(2, Some("POWER"))]);
    assert_eq!(c.touching(&id(1)), ids(&[2, 11]));
}

/// Two engines for `board` that say the same of every item.
fn assert_same(board: &Board, a: &Connectivity, b: &Connectivity) {
    for (id, _) in board.items() {
        assert_eq!(a.touching(id), b.touching(id), "{id}");
        assert_eq!(
            a.flashing().copper_layers(board, id),
            b.flashing().copper_layers(board, id),
            "{id}"
        );
    }
}

#[test]
fn a_loaded_engine_is_the_one_its_board_builds() {
    for path in [
        "demos/pic_programmer/pic_programmer.kicad_pcb",
        "qa/data/pcbnew/issue24312/issue24312.kicad_pcb",
    ] {
        let (mut one, mut eight) = (vendor(path), vendor(path));
        let (a, changes) = Connectivity::load_on(&mut one, 1);
        let (b, same) = Connectivity::load_on(&mut eight, 8);
        assert_eq!(changes, same);
        assert_same(&one, &a, &b);
        assert_same(&one, &a, &Connectivity::build(&one));
    }
}

#[test]
fn spreading_twice_changes_nothing() {
    const LARGEST: u64 = 5_000_000;
    let root = workspace_root();
    let (mut checked, mut spread) = (0, 0);
    for entry in Manifest::load(&root).unwrap().boards {
        let path = root.join(&entry.path);
        if entry.tier != 1 || std::fs::metadata(&path).unwrap().len() >= LARGEST {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let mut board = lf_pcb_io::read_board(&text).unwrap();
        spread_nets(&mut board);
        assert_eq!(load(&mut board), [], "{}", entry.path);
        // Few files hold a net that KiCad changes, so take some away first.
        let ids: Vec<ItemId> = board.items().map(|(id, _)| *id).collect();
        for id in ids.iter().step_by(2) {
            if let Some(item) = board.item_mut(id)
                && !matches!(item, BoardItem::Pad(_) | BoardItem::Zone(_))
            {
                item.set_net(None);
            }
        }
        spread += spread_nets(&mut board);
        assert_eq!(load(&mut board), [], "{}", entry.path);
        checked += 1;
    }
    assert!(checked > 100, "only {checked} boards");
    assert!(spread > 10_000, "only {spread} changes");
}

/// Every item is in one cluster, each cluster can be reached from any of its items, and no
/// contact leads out of one.
#[test]
fn clusters_are_the_connected_components() {
    for name in [
        "issue22267",
        "issue17429",
        "issue16182",
        "issue14559",
        "issue8909",
    ] {
        let mut b = vendor(&format!("qa/data/pcbnew/{name}.kicad_pcb"));
        let (c, _) = Connectivity::load(&mut b);
        let is_zone = |id: &ItemId| matches!(b.item(id), Some(BoardItem::Zone(_)));
        let options = ConnectedOptions {
            direct: false,
            exclude_zones: true,
        };
        // Leaving out zones, whose islands can be in several clusters.
        let mut cluster_of: HashMap<ItemId, usize> = HashMap::new();
        let mut largest = 0;
        for (n, (item, _)) in b.items().enumerate() {
            if is_zone(item) || cluster_of.contains_key(item) {
                continue;
            }
            let mut members: HashSet<ItemId> = c.connected(item, options).into_iter().collect();
            assert!(members.insert(*item), "{name}: {item} is in its own answer");
            largest = largest.max(members.len());
            let mut seen = HashSet::from([*item]);
            let mut queue = VecDeque::from([*item]);
            while let Some(current) = queue.pop_front() {
                for next in c.touching(&current) {
                    if !is_zone(&next) && seen.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
            assert!(seen == members, "{name}: the cluster of {item}");
            for member in members {
                let other = cluster_of.insert(member, n);
                assert_eq!(other, None, "{name}: {member} is in two clusters");
            }
        }
        assert!(largest > 2, "{name}: no cluster of any size");
    }
}

#[test]
fn vcu118_reassigns_as_kicad_does() {
    let path = "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb";
    let mut b = vendor(path);
    let reassigned = Allowlist::load(&workspace_root()).unwrap().nets_reassigned;
    let expected = reassigned[&format!("vendor/kicad/{path}")].count;
    let segment = lf_board::Kiid::parse("3cfcce3c-a4ee-4b91-9c16-7403a6ec3992").unwrap();
    assert_eq!(b.item(&segment).unwrap().net(), Some("GND"));
    assert_eq!(spread_nets(&mut b), expected);
    assert_eq!(b.item(&segment).unwrap().net(), Some("17N1576"));
}

/// KiCad's `ArcEndingInsidePadIsConnected`: an arc track whose end lies inside a rectangular
/// pad, and whose start lies outside it, is in the pad's cluster, and nothing is left
/// unconnected.
#[test]
fn an_arc_ending_inside_a_pad_is_connected() {
    let mut b = vendor("qa/data/pcbnew/arc_endpoint_in_pad.kicad_pcb");
    let pads: Vec<ItemId> = b
        .items()
        .filter(|(_, item)| matches!(item, BoardItem::Pad(_)))
        .map(|(id, _)| *id)
        .collect();
    let arcs: Vec<ItemId> = b
        .items()
        .filter(|(_, item)| matches!(item, BoardItem::Arc(_)))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!((pads.len(), arcs.len()), (1, 1));
    let (c, _) = Connectivity::load(&mut b);
    assert_eq!(
        b.item(&pads[0]).unwrap().net(),
        b.item(&arcs[0]).unwrap().net()
    );
    assert!(
        c.connected_on_net(&pads[0]).contains(&arcs[0]),
        "the arc ending inside the pad is not in the pad's cluster"
    );
    assert_eq!(c.unconnected_count(), 0);
}
