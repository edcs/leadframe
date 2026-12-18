// Ported from KiCad: none (tests for Leadframe's port of Select Connection)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Select Connection (`U`): each press widens the selection along the copper, to the next
//! junctions, then to the pads, then over everything connected.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::collections::BTreeSet;

use lf_board::{Board, ItemId};
use lf_connectivity::{Connectivity, expand_connection, select_connection};
use support::{board, footprint, id, line, pad, smd, track, via, zone};

/// A pad on B.Cu.
fn back(n: u32, at: (f64, f64), on: &str) -> String {
    pad(n, "1", "smd rect", at, "(size 1 1) (layers \"B.Cu\")", on)
}

/// Net A: pad 11 at (0, 0), then track 1 to a T junction at (10, 0). From there track 3 goes
/// down to pad 21 at (10, 10) and on as track 7; track 2 goes on to (20, 0), where track 4
/// reaches via 40 at (30, 0). Track 5 goes on along B.Cu to pad 31 at (40, 0), and on as track 6.
fn t_net(more: &[String]) -> Board {
    let mut items = vec![
        footprint(10, (0.0, 0.0), &[smd(11, "1", (0.0, 0.0), "A")]),
        footprint(20, (10.0, 10.0), &[smd(21, "1", (0.0, 0.0), "A")]),
        footprint(30, (40.0, 0.0), &[back(31, (0.0, 0.0), "A")]),
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        track(2, (10.0, 0.0), (20.0, 0.0), "F.Cu", "A"),
        track(3, (10.0, 0.0), (10.0, 10.0), "F.Cu", "A"),
        track(4, (20.0, 0.0), (30.0, 0.0), "F.Cu", "A"),
        track(5, (30.0, 0.0), (40.0, 0.0), "B.Cu", "A"),
        track(6, (40.0, 0.0), (50.0, 0.0), "B.Cu", "A"),
        track(7, (10.0, 10.0), (10.0, 20.0), "F.Cu", "A"),
        via(40, (30.0, 0.0), "A", ""),
    ];
    items.extend(more.iter().cloned());
    board(&items)
}

fn ids(ns: &[u32]) -> Vec<ItemId> {
    ns.iter().map(|n| id(*n)).collect()
}

fn set(items: &[ItemId]) -> BTreeSet<ItemId> {
    items.iter().copied().collect()
}

#[test]
fn the_first_press_stops_at_a_junction() {
    let b = t_net(&[]);
    let c = Connectivity::build(&b);
    // Along track 2: the T junction stops it one way, the via the other.
    let got = expand_connection(&b, &c, &ids(&[2]));
    assert_eq!(got, ids(&[2, 4]));
}

#[test]
fn the_second_at_pads() {
    let b = t_net(&[]);
    let c = Connectivity::build(&b);
    let first = expand_connection(&b, &c, &ids(&[2]));
    let second = expand_connection(&b, &c, &first);
    // Past the junction and through the via, up to the three pads.
    assert_eq!(set(&second), set(&ids(&[1, 2, 3, 4, 5, 40])));
    // What was selected comes first.
    assert_eq!(second[..2], ids(&[2, 4]));
}

#[test]
fn the_third_takes_the_rest() {
    let b = t_net(&[]);
    let c = Connectivity::build(&b);
    let mut got = ids(&[2]);
    for _ in 0..3 {
        got = expand_connection(&b, &c, &got);
    }
    // Past the pads too; the pads themselves are never selected.
    assert_eq!(set(&got), set(&ids(&[1, 2, 3, 4, 5, 6, 7, 40])));
}

#[test]
fn zones_are_never_selected() {
    // A zone on F.Cu under track 1, and track 8, which only the zone joins to the net.
    let island = support::square(-2.0, -2.0, 6.0);
    let b = t_net(&[
        zone(50, "F.Cu", "A", &[&island], ""),
        track(8, (1.0, 1.0), (1.0, 3.0), "F.Cu", "A"),
    ]);
    let c = Connectivity::build(&b);
    let mut got = ids(&[2]);
    for _ in 0..3 {
        got = expand_connection(&b, &c, &got);
    }
    assert_eq!(set(&got), set(&ids(&[1, 2, 3, 4, 5, 6, 7, 40])));
    // A zone selected adds nothing.
    assert_eq!(expand_connection(&b, &c, &ids(&[50])), ids(&[50]));
}

#[test]
fn a_footprint_starts_from_all_its_pads() {
    let b = board(&[
        footprint(
            50,
            (0.0, 50.0),
            &[smd(51, "1", (0.0, 0.0), "A"), smd(52, "2", (5.0, 0.0), "B")],
        ),
        track(53, (0.0, 50.0), (0.0, 60.0), "F.Cu", "A"),
        track(54, (5.0, 50.0), (5.0, 60.0), "F.Cu", "B"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(expand_connection(&b, &c, &ids(&[50])), ids(&[50, 53, 54]));
    // A pad starts from itself alone.
    assert_eq!(expand_connection(&b, &c, &ids(&[52])), ids(&[52, 54]));
}

#[test]
fn a_stacked_microvia_is_walked_hop_by_hop() {
    let micro = |n: u32, from: &str, to: &str| {
        format!(
            "(via micro (at 0 0) (size 0.3) (drill 0.1) (layers \"{from}\" \"{to}\") (net \"A\")
             (uuid \"00000000-0000-4000-8000-{n:012}\"))"
        )
    };
    let b = board(&[
        track(1, (-10.0, 0.0), (0.0, 0.0), "F.Cu", "A"),
        micro(41, "F.Cu", "In1.Cu"),
        micro(42, "In1.Cu", "In2.Cu"),
        track(2, (0.0, 0.0), (10.0, 0.0), "In2.Cu", "A"),
    ]);
    let c = Connectivity::build(&b);
    // The walk to the junctions stops at the stack at once, so the press goes on to the pads:
    // down the stack, one hop at a time, to the track on In2.Cu.
    let first = expand_connection(&b, &c, &ids(&[1]));
    assert_eq!(set(&first), set(&ids(&[1, 2, 41, 42])));
}

#[test]
fn nothing_to_add_gives_the_same_items() {
    let b = t_net(&[track(9, (60.0, 60.0), (70.0, 60.0), "F.Cu", "C")]);
    let c = Connectivity::build(&b);
    assert_eq!(expand_connection(&b, &c, &ids(&[9])), ids(&[9]));
    let all = ids(&[2, 4, 1, 3, 5, 40, 6, 7]);
    assert_eq!(expand_connection(&b, &c, &all), all);
    // Nothing connected selected: nothing, so the caller looks under the pointer.
    assert_eq!(expand_connection(&b, &c, &[]), Vec::<ItemId>::new());
}

#[test]
fn a_graphic_shape_off_copper_is_given_back() {
    // KiCad follows such shapes, which isn't ported: the selection stays as it is, and the
    // caller doesn't look under the pointer instead.
    let b = t_net(&[line(60, (0.0, 30.0), (10.0, 30.0), "F.SilkS", "")]);
    let c = Connectivity::build(&b);
    assert_eq!(expand_connection(&b, &c, &ids(&[60])), ids(&[60]));
}

#[test]
fn under_the_pointer_the_first_press_stops_at_the_first_junction() {
    let b = t_net(&[]);
    let c = Connectivity::build(&b);
    // With nothing selected, track 2 under the pointer is selected and walked to the
    // junctions, as from a selection.
    assert_eq!(select_connection(&b, &c, &ids(&[10, 2])), ids(&[2, 4]));
    // From via 40 the walk stops at once, at the via itself. The via picked counts as what the
    // press added, so the press ends there, where a selected via goes on to the pads.
    assert_eq!(select_connection(&b, &c, &ids(&[40])), ids(&[40]));
    assert_eq!(
        set(&expand_connection(&b, &c, &ids(&[40]))),
        set(&ids(&[1, 2, 3, 4, 5, 40]))
    );
    // Nothing connected under the pointer.
    assert_eq!(select_connection(&b, &c, &ids(&[10])), Vec::<ItemId>::new());
}
