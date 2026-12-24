// Ported from KiCad: none (tests for Leadframe's missing connections and dangling ends)
// Deliberate differences: the counts are those of `kicad-cli pcb drc`, with the fills the files hold.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lines that join what copper leaves apart, and the tracks and vias that end in nothing.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use lf_board::{Board, BoardItem, ItemId};
use lf_connectivity::{Connectivity, End, Unconnected};
use lf_geom::{Vector2I, maths};
use support::{board, footprint, id, line, pad, smd, square, track, vendor, via, zone};

fn mm(v: f64) -> i32 {
    lf_geom::units::mm_to_iu(v)
}

fn at(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm(x), mm(y))
}

/// A footprint numbered one below its pad, which is at `at`.
fn pad_at(n: u32, at: (f64, f64), on: &str) -> String {
    footprint(n - 1, (0.0, 0.0), &[smd(n, "1", at, on)])
}

/// The same on the back.
fn back_pad(n: u32, at: (f64, f64), on: &str) -> String {
    let body = "(size 1 1) (layers \"B.Cu\")";
    footprint(n - 1, (0.0, 0.0), &[pad(n, "1", "smd rect", at, body, on)])
}

type Ends = (ItemId, Vector2I, ItemId, Vector2I);

fn ends(line: &Unconnected) -> Ends {
    let End { id: a, pos: p } = line.from;
    let End { id: b, pos: q } = line.to;
    (a, p, b, q)
}

fn lines(c: &Connectivity) -> Vec<Ends> {
    c.unconnected().map(ends).collect()
}

/// The numbers of the items each line joins, lower first.
fn pairs(board: &Board, numbers: std::ops::Range<u32>) -> Vec<(u32, u32)> {
    let number = |of: ItemId| numbers.clone().find(|n| id(*n) == of).expect("an item");
    let c = Connectivity::build(board);
    let mut pairs: Vec<(u32, u32)> = c
        .unconnected()
        .map(|l| (number(l.from.id), number(l.to.id)))
        .map(|(a, b)| (a.min(b), a.max(b)))
        .collect();
    pairs.sort_unstable();
    pairs
}

#[test]
fn two_pads_one_line() {
    let b = board(&[
        pad_at(11, (0.0, 0.0), "A"),
        pad_at(21, (3.0, 4.0), "A"),
        pad_at(31, (9.0, 9.0), "B"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(11), at(0.0, 0.0), id(21), at(3.0, 4.0))]);
    let line = &c.unconnected_on("A")[0];
    assert_eq!(line.length(), i64::from(mm(5.0)));
    assert_eq!(c.net_name(line.net), "A");
    assert_eq!(c.unconnected_count(), 1);
    assert_eq!(c.unconnected_on("B"), []);
    assert_eq!(c.unconnected_on("nothing"), []);
    assert_eq!(c.unconnected_on(""), []);
}

#[test]
fn joined_pads_have_no_line() {
    let b = board(&[
        track(1, (0.0, 0.0), (3.0, 4.0), "F.Cu", "A"),
        pad_at(11, (0.0, 0.0), "A"),
        pad_at(21, (3.0, 4.0), "A"),
    ]);
    assert_eq!(Connectivity::build(&b).unconnected_count(), 0);
}

#[test]
fn items_without_a_net_have_no_line() {
    let b = board(&[
        track(1, (0.0, 0.0), (1.0, 0.0), "F.Cu", ""),
        track(2, (5.0, 0.0), (6.0, 0.0), "F.Cu", ""),
        pad_at(11, (9.0, 9.0), ""),
    ]);
    assert_eq!(Connectivity::build(&b).unconnected_count(), 0);
}

#[test]
fn three_clusters_two_lines() {
    // The far pads are joined to the near end of a track each, not to each other.
    let b = board(&[
        track(1, (0.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        pad_at(11, (0.0, 5.0), "A"),
        pad_at(21, (10.0, 4.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    let mut lengths: Vec<i64> = c.unconnected().map(Unconnected::length).collect();
    lengths.sort_unstable();
    assert_eq!(lengths, [i64::from(mm(4.0)), i64::from(mm(5.0))]);
    for line in c.unconnected() {
        let (_, p, _, q) = ends(line);
        assert_eq!(p.x, q.x, "{line:?}");
    }
    assert_eq!(pairs(&b, 1..22), [(1, 11), (1, 21)]);
}

#[test]
fn the_engines_order_is_by_net_and_then_place() {
    let b = board(&[
        pad_at(11, (0.0, 0.0), "B"),
        pad_at(21, (9.0, 0.0), "A"),
        pad_at(31, (1.0, 0.0), "A"),
        pad_at(41, (5.0, 1.0), "A"),
        pad_at(51, (0.0, 4.0), "B"),
    ]);
    let c = Connectivity::build(&b);
    let nets: Vec<&str> = c.unconnected().map(|l| c.net_name(l.net)).collect();
    let in_list: Vec<&str> = b.nets.iter().map(|n| n.name.as_str()).collect();
    let first = in_list.iter().position(|n| *n == "A") < in_list.iter().position(|n| *n == "B");
    let expected = if first {
        ["A", "A", "B"]
    } else {
        ["B", "A", "A"]
    };
    assert_eq!(nets, expected);
    let on_a = c.unconnected_on("A");
    assert_eq!(on_a.len(), 2);
    assert!(on_a.is_sorted_by_key(|l| (l.from.pos.x, l.from.pos.y)));
}

#[test]
fn lines_go_by_the_place_of_their_first_end() {
    // Not by length.
    let b = board(&[
        pad_at(11, (0.0, 0.0), "A"),
        pad_at(21, (9.0, 0.0), "A"),
        pad_at(31, (12.0, 0.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    let starts: Vec<Vector2I> = c.unconnected().map(|l| l.from.pos).collect();
    assert_eq!(starts, [at(0.0, 0.0), at(9.0, 0.0)]);
}

#[test]
fn points_on_one_line() {
    // Level, upright and at a slant, and not given in order.
    for (dx, dy) in [(2.0, 0.0), (0.0, 2.0), (2.0, -3.0)] {
        let items: Vec<String> = [3, 0, 4, 1, 2]
            .into_iter()
            .map(|i| pad_at(i * 2 + 1, (f64::from(i) * dx, f64::from(i) * dy), "A"))
            .collect();
        let b = board(&items);
        assert_eq!(pairs(&b, 0..10), [(1, 3), (3, 5), (5, 7), (7, 9)]);
    }
}

#[test]
fn two_items_on_one_spot() {
    // On opposite sides, so they don't touch.
    let front = || pad_at(11, (2.0, 2.0), "A");
    let back = || back_pad(21, (2.0, 2.0), "A");
    let b = board(&[front(), back()]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(11), at(2.0, 2.0), id(21), at(2.0, 2.0))]);
    assert_eq!(c.unconnected().next().map(Unconnected::length), Some(0));

    // With others elsewhere there is still a line between the two.
    let b = board(&[
        front(),
        back(),
        pad_at(31, (8.0, 2.0), "A"),
        pad_at(41, (8.0, 9.0), "A"),
    ]);
    let found = pairs(&b, 0..42);
    assert_eq!(found.len(), 3);
    assert!(found.contains(&(11, 21)) && found.contains(&(31, 41)));

    // And where everything is on the one spot.
    let inner = "(size 1 1) (layers \"In1.Cu\")";
    let inner = footprint(
        30,
        (0.0, 0.0),
        &[pad(31, "1", "smd rect", (2.0, 2.0), inner, "A")],
    );
    let b = board(&[front(), back(), inner]);
    assert_eq!(pairs(&b, 0..42), [(11, 21), (21, 31)]);
}

#[test]
fn a_line_to_a_zone_ends_at_its_nearest_edge() {
    // KiCad goes by the corners of the fill.
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        pad_at(11, (5.0, 5.0), "A"),
        pad_at(21, (20.0, 9.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(1), at(10.0, 10.0), id(21), at(20.0, 9.0))]);

    // A pad that can't reach the zone's layer keeps its line to the other pad.
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        pad_at(11, (5.0, 5.0), "A"),
        back_pad(21, (20.0, 9.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(11), at(5.0, 5.0), id(21), at(20.0, 9.0))]);

    // So does one that is nearer the pad than any corner.
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        pad_at(11, (9.0, 5.0), "A"),
        pad_at(21, (11.0, 5.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(11), at(9.0, 5.0), id(21), at(11.0, 5.0))]);
}

#[test]
fn zone_to_zone_uses_the_closest_points() {
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        zone(2, "F.Cu", "A", &[&square(14.0, 2.0, 6.0)], ""),
        pad_at(11, (5.0, 5.0), "A"),
        pad_at(21, (17.0, 5.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(1), at(10.0, 8.0), id(2), at(14.0, 8.0))]);
}

#[test]
fn zones_on_another_net_take_no_line() {
    // The pad touches a fill of the other net, whose corner is nearer.
    let b = board(&[
        zone(1, "F.Cu", "B", &[&square(0.0, 0.0, 10.0)], ""),
        track(2, (5.0, 5.0), (6.0, 5.0), "F.Cu", "A"),
        pad_at(21, (20.0, 9.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(21), at(20.0, 9.0), id(2), at(6.0, 5.0))]);
}

#[test]
fn a_zone_that_both_ends_are_on_takes_no_line() {
    // Both tracks touch one fill of another net.
    let b = board(&[
        zone(1, "F.Cu", "B", &[&square(0.0, 0.0, 10.0)], ""),
        track(2, (2.0, 5.0), (3.0, 5.0), "F.Cu", "A"),
        track(3, (7.0, 5.0), (8.0, 5.0), "F.Cu", "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(2), at(3.0, 5.0), id(3), at(7.0, 5.0))]);
}

#[test]
fn a_zone_with_a_farther_middle_can_be_closer() {
    let long = [(12.0, 5.0), (40.0, 5.0), (40.0, 7.0), (12.0, 7.0)];
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        zone(2, "F.Cu", "A", &[&square(16.0, 2.0, 6.0)], ""),
        zone(3, "F.Cu", "A", &[&long], ""),
        pad_at(11, (5.0, 5.0), "A"),
        pad_at(21, (18.0, 6.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(1), at(10.0, 7.0), id(3), at(12.0, 7.0))]);
}

#[test]
fn the_nearest_corner_need_not_be_the_last() {
    let corners = [(10.0, 10.0), (0.0, 10.0), (0.0, 0.0), (10.0, 0.0)];
    let b = board(&[
        zone(1, "F.Cu", "A", &[&corners], ""),
        pad_at(11, (5.0, 5.0), "A"),
        pad_at(21, (20.0, 9.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(1), at(10.0, 10.0), id(21), at(20.0, 9.0))]);
}

#[test]
fn a_blind_via_is_hit_only_on_the_layers_it_reaches() {
    // The track starts past the via's inner ring. The ring on the front would cover it, but the
    // via doesn't reach the front.
    let via = "(via blind (at 0 0) (size 1.2) (drill 0.2) (layers \"In1.Cu\" \"In2.Cu\")
        (padstack (mode front_inner_back) (layer \"Inner\" (size 0.5)) (layer \"B.Cu\" (size 1.2)))
        (net \"A\") (uuid \"00000000-0000-4000-8000-000000000001\"))";
    let track = track(2, (0.39, 0.0), (0.39, -8.0), "In1.Cu", "A").replace("0.2)", "0.3)");
    let hole = "(size 1.6 1.6) (drill 0.8) (layers \"*.Cu\")";
    let fill = [(5.0, -1.0), (15.0, -1.0), (15.0, 1.0), (5.0, 1.0)];
    let b = board(&[
        via.to_string(),
        track,
        zone(3, "In1.Cu", "A", &[&fill], ""),
        footprint(
            10,
            (0.0, 0.0),
            &[pad(11, "1", "thru_hole circle", (10.0, 0.0), hole, "A")],
        ),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(2), at(0.39, 0.0), id(3), at(5.0, -1.0))]);
}

#[test]
fn a_filled_arc_covers_its_whole_sector() {
    // The track starts inside the sector and crosses the arc, the only part that is copper.
    let end = |fill: &str| {
        let arc = format!(
            "(gr_arc (start -20 0) (mid 0 -20) (end 20 0) (stroke (width 0.2) (type solid))
              (fill {fill}) (layer \"F.Cu\") (net \"A\")
              (uuid \"00000000-0000-4000-8000-000000000001\"))"
        );
        let b = board(&[
            arc,
            track(2, (0.0, -5.0), (-30.0, -5.0), "F.Cu", "A"),
            zone(3, "F.Cu", "A", &[&square(-2.0, -10.0, 3.0)], ""),
            pad_at(11, (0.0, -9.0), "A"),
        ]);
        let c = Connectivity::build(&b);
        let line = *c.unconnected().next().expect("a line");
        [line.from.id, line.to.id]
    };
    assert_eq!(end("yes"), [id(2), id(11)]);
    assert_eq!(end("no"), [id(2), id(3)]);
}

#[test]
fn a_pad_on_a_nearly_straight_line_can_lose_its_connection() {
    // KiCad's triangulation drops a point that sees no edge of the hull, so one of these five
    // is given no line. Its DRC reports three too.
    let places = [
        (-76_399_331, 79_829_505),
        (-71_681_856, 74_900_225),
        (-56_633_220, 59_175_936),
        (-44_669_869, 46_675_455),
        (-4_160_346, 4_347_137),
    ];
    let pads: Vec<String> = (1..)
        .zip(places)
        .map(|(i, (x, y))| pad_at(i * 10 + 1, (f64::from(x) / 1e6, f64::from(y) / 1e6), "A"))
        .collect();
    let c = Connectivity::build(&board(&pads));
    assert_eq!(c.unconnected_count(), 3);
}

#[test]
fn equal_corners_go_by_place() {
    // Both right-hand corners are as far from the pad.
    let b = board(&[
        zone(
            1,
            "F.Cu",
            "A",
            &[&[(10.0, 10.0), (0.0, 10.0), (0.0, 0.0), (10.0, 0.0)]],
            "",
        ),
        pad_at(11, (5.0, 5.0), "A"),
        pad_at(21, (20.0, 5.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(1), at(10.0, 0.0), id(21), at(20.0, 5.0))]);
}

#[test]
fn two_islands_of_one_zone_are_joined() {
    let b = board(&[
        zone(
            1,
            "F.Cu",
            "A",
            &[&square(0.0, 0.0, 10.0), &square(14.0, 2.0, 6.0)],
            "",
        ),
        pad_at(11, (5.0, 5.0), "A"),
        pad_at(21, (17.0, 5.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(lines(&c), [(id(1), at(10.0, 8.0), id(1), at(14.0, 8.0))]);
}

#[test]
fn an_unfilled_zone_is_not_a_cluster() {
    let b = board(&[zone(1, "F.Cu", "A", &[], ""), pad_at(11, (5.0, 5.0), "A")]);
    assert_eq!(Connectivity::build(&b).unconnected_count(), 0);
    // Nor is an island that nothing touches.
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(20.0, 0.0, 5.0)], ""),
        pad_at(11, (5.0, 5.0), "A"),
    ]);
    assert_eq!(Connectivity::build(&b).unconnected_count(), 0);
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(20.0, 0.0, 5.0)], ""),
        track(2, (5.0, 5.0), (6.0, 5.0), "F.Cu", "A"),
    ]);
    assert_eq!(Connectivity::build(&b).unconnected_count(), 0);
}

#[test]
fn lines_across_the_whole_range() {
    // Nearly as far apart as coordinates go, where squared distances pass `i64`.
    let far = 2146.0;
    let b = board(&[
        pad_at(11, (-far, -far), "A"),
        pad_at(21, (far, -far), "A"),
        pad_at(31, (far, far), "A"),
        pad_at(41, (-far, far), "A"),
        pad_at(51, (0.0, 1.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(c.unconnected_count(), 4);
    // The middle one is nearer each corner than the corners are to each other.
    assert_eq!(pairs(&b, 0..52), [(11, 51), (21, 51), (31, 51), (41, 51)]);
    let longest = c.unconnected().map(Unconnected::length).max();
    let expected = (maths::hypot(2146.0, 2147.0) * 1e6).round() as i64;
    assert!(
        longest.is_some_and(|l| (l - expected).abs() <= 1),
        "{longest:?}"
    );
}

#[test]
fn a_loaded_board_has_the_lines_of_its_new_nets() {
    // The track has no net until it takes the pad's.
    let mut b = board(&[
        track(1, (0.0, 0.0), (6.0, 0.0), "F.Cu", ""),
        pad_at(11, (0.0, 0.0), "A"),
        pad_at(21, (9.0, 0.0), "A"),
    ]);
    let pads = (id(11), at(0.0, 0.0), id(21), at(9.0, 0.0));
    assert_eq!(lines(&Connectivity::build(&b)), [pads]);
    let (c, _) = Connectivity::load(&mut b);
    assert_eq!(lines(&c), [(id(1), at(6.0, 0.0), id(21), at(9.0, 0.0))]);
}

#[test]
fn threads_do_not_change_the_lines() {
    let b = vendor("qa/data/pcbnew/issue22267.kicad_pcb");
    let one = Connectivity::build_on(&b, 1);
    let all: Vec<&Unconnected> = one.unconnected().collect();
    for threads in [2, 7] {
        let many = Connectivity::build_on(&b, threads);
        assert_eq!(many.unconnected().collect::<Vec<_>>(), all);
    }
    let mut by_net: Vec<&Unconnected> = Vec::new();
    for net in b.nets.iter() {
        by_net.extend(one.unconnected_on(&net.name));
    }
    assert_eq!(by_net, all);
}

#[test]
fn counts_match_kicad() {
    for (name, expected) in [("issue22267", 81), ("issue17429", 35), ("issue16182", 16)] {
        let mut b = vendor(&format!("qa/data/pcbnew/{name}.kicad_pcb"));
        let (c, _) = Connectivity::load(&mut b);
        assert_eq!(c.unconnected_count(), expected, "{name}");
    }
}

#[test]
fn a_track_dangles_where_nothing_is() {
    let b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        pad_at(11, (0.0, 0.0), "A"),
        // Loose at both ends.
        track(2, (0.0, 20.0), (5.0, 20.0), "F.Cu", "A"),
        // Joined at both.
        track(3, (0.0, 0.0), (0.0, 9.0), "F.Cu", "A"),
        track(4, (0.0, 9.0), (5.0, 9.0), "F.Cu", "A"),
        // Wholly inside a pad.
        track(5, (30.0, 0.0), (30.2, 0.0), "F.Cu", "A"),
        pad_at(21, (30.0, 0.0), "A"),
        // Both ends are on one track only: nearer its start at the far end, and the other way.
        track(6, (40.0, 0.0), (50.0, 0.0), "F.Cu", "A"),
        track(7, (42.0, 0.0), (41.0, 0.0), "F.Cu", "A"),
        track(8, (48.0, 0.0), (47.0, 0.0), "F.Cu", "A"),
    ]);
    let c = Connectivity::build(&b);
    let dangling = |n: u32| c.dangling(&b, &id(n));
    assert_eq!(dangling(1), Some(at(5.0, 0.0)));
    assert_eq!(dangling(2), Some(at(0.0, 20.0)));
    assert_eq!(dangling(3), None);
    assert_eq!(dangling(4), Some(at(5.0, 9.0)));
    assert_eq!(dangling(5), None);
    assert_eq!(dangling(7), Some(at(42.0, 0.0)));
    assert_eq!(dangling(8), Some(at(47.0, 0.0)));
    // Only tracks and vias can.
    assert_eq!(dangling(11), None);
    assert_eq!(dangling(99), None);
}

/// The track cleaner's test: a track wholly inside a pad dangles at its end further from the
/// pad's centre, and items marked deleted hold nothing.
#[test]
fn a_track_in_a_pad_dangles_when_asked_and_deleted_items_hold_nothing() {
    let b = board(&[
        track(1, (30.2, 0.0), (30.0, 0.0), "F.Cu", "A"),
        pad_at(21, (30.0, 0.0), "A"),
        track(2, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        track(3, (5.0, 0.0), (10.0, 0.0), "F.Cu", "A"),
        pad_at(22, (0.0, 0.0), "A"),
        pad_at(23, (10.0, 0.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    let none = |_: &ItemId| false;
    assert_eq!(c.dangling(&b, &id(1)), None);
    assert_eq!(
        c.dangling_with(&b, &id(1), false, &none),
        Some(at(30.2, 0.0))
    );
    assert_eq!(c.dangling_with(&b, &id(2), false, &none), None);
    let gone = id(3);
    assert_eq!(
        c.dangling_with(&b, &id(2), false, &|i| *i == gone),
        Some(at(5.0, 0.0))
    );
}

#[test]
fn a_via_without_a_ring_holds_a_track_by_its_hole() {
    // The track runs over the hole from under the ring. On another net it gets no ring.
    let end = |on: &str| {
        let b = board(&[
            via(1, (0.0, 0.0), "A", "(remove_unused_layers yes)"),
            track(2, (0.36, 0.0), (-2.0, 0.0), "In1.Cu", on),
        ]);
        Connectivity::build(&b).dangling(&b, &id(2))
    };
    assert_eq!(end("A"), Some(at(-2.0, 0.0)));
    assert_eq!(end("B"), Some(at(0.36, 0.0)));
}

#[test]
fn a_track_in_a_zone_does_not_dangle() {
    let on = |from: (f64, f64), to: (f64, f64)| {
        let b = board(&[
            zone(
                1,
                "F.Cu",
                "A",
                &[&square(0.0, 0.0, 10.0), &square(14.0, 0.0, 10.0)],
                "",
            ),
            track(2, from, to, "F.Cu", "A"),
        ]);
        Connectivity::build(&b).dangling(&b, &id(2))
    };
    assert_eq!(on((1.0, 1.0), (5.0, 1.0)), None);
    assert_eq!(on((1.0, 1.0), (12.0, 1.0)), Some(at(12.0, 1.0)));
    assert_eq!(on((12.0, 1.0), (1.0, 1.0)), Some(at(12.0, 1.0)));
    // From one island to the other.
    assert_eq!(on((1.0, 1.0), (20.0, 1.0)), None);
}

#[test]
fn a_fill_on_another_layer_does_not_hold_a_track() {
    let back = "(filled_polygon (layer \"B.Cu\") (pts (xy 0 0) (xy 20 0) (xy 20 10) (xy 0 10)))";
    let both = zone(1, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], back).replacen(
        "(layer \"F.Cu\")",
        "(layers \"F.Cu\" \"B.Cu\")",
        1,
    );
    let b = board(&[both, track(2, (5.0, 5.0), (15.0, 5.0), "F.Cu", "A")]);
    let c = Connectivity::build(&b);
    assert_eq!(c.dangling(&b, &id(2)), Some(at(15.0, 5.0)));
}

#[test]
fn an_arc_dangles_as_a_track_does() {
    let arc = "(arc (start 0 0) (mid 5 5) (end 10 0) (width 0.2) (layer \"F.Cu\") (net \"A\")
        (uuid \"00000000-0000-4000-8000-000000000001\"))";
    let b = board(&[arc.to_string(), pad_at(11, (10.0, 0.0), "A")]);
    let c = Connectivity::build(&b);
    assert!(matches!(b.item(&id(1)), Some(BoardItem::Arc(_))));
    assert_eq!(c.dangling(&b, &id(1)), Some(at(0.0, 0.0)));
    let b = board(&[
        arc.to_string(),
        pad_at(11, (10.0, 0.0), "A"),
        line(2, (0.0, 0.0), (0.0, 5.0), "F.Cu", "A"),
    ]);
    assert_eq!(Connectivity::build(&b).dangling(&b, &id(1)), None);
}

#[test]
fn a_via_dangles_unless_it_joins_two_layers() {
    let b = board(&[
        // Alone, with a net and without.
        via(1, (0.0, 0.0), "A", ""),
        via(2, (5.0, 0.0), "", ""),
        // Two tracks on one layer.
        via(3, (10.0, 0.0), "A", ""),
        track(4, (10.0, 0.0), (10.0, 5.0), "F.Cu", "A"),
        track(5, (10.0, 0.0), (12.0, 0.0), "F.Cu", "A"),
        // And on two.
        via(6, (20.0, 0.0), "A", ""),
        track(7, (20.0, 0.0), (20.0, 5.0), "F.Cu", "A"),
        track(8, (20.0, 0.0), (22.0, 0.0), "B.Cu", "A"),
    ]);
    let c = Connectivity::build(&b);
    let dangling = |n: u32| c.dangling(&b, &id(n));
    assert_eq!(dangling(1), Some(at(0.0, 0.0)));
    assert_eq!(dangling(2), None);
    assert_eq!(dangling(3), Some(at(10.0, 0.0)));
    assert_eq!(dangling(6), None);
}

#[test]
fn dangling_ends_match_kicad() {
    for (name, tracks, vias) in [
        ("issue17429", 91, 2),
        ("issue16182", 20, 0),
        ("tracks_arcs_vias", 2, 0),
        ("issue22267", 0, 1),
        ("issue8909", 0, 1),
    ] {
        let mut b = vendor(&format!("qa/data/pcbnew/{name}.kicad_pcb"));
        let (c, _) = Connectivity::load(&mut b);
        let mut found = (0, 0);
        for (id, item) in b.items() {
            if c.dangling(&b, id).is_some() {
                match item {
                    BoardItem::Via(_) => found.1 += 1,
                    _ => found.0 += 1,
                }
            }
        }
        assert_eq!(found, (tracks, vias), "{name}");
    }
}

#[test]
fn clusters_are_what_the_lines_join() {
    // The zone has an island at each pad, and the track is on its own.
    let islands = [square(-1.0, -1.0, 2.0), square(9.0, -1.0, 2.0)];
    let b = board(&[
        zone(1, "F.Cu", "A", &[&islands[0], &islands[1]], ""),
        track(2, (20.0, 0.0), (25.0, 0.0), "F.Cu", "A"),
        track(3, (30.0, 0.0), (35.0, 0.0), "F.Cu", ""),
        pad_at(11, (0.0, 0.0), "A"),
        pad_at(21, (10.0, 0.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    let clusters = c.clusters();
    let on: Vec<&str> = clusters.iter().map(|(net, _)| c.net_name(*net)).collect();
    assert_eq!(on, ["A"; 3]);
    let items: Vec<&[ItemId]> = clusters.iter().map(|(_, items)| &items[..]).collect();
    assert_eq!(items, [&[id(1), id(11)][..], &[id(1), id(21)], &[id(2)]]);
    assert_eq!(c.unconnected_count(), 2);
}

#[test]
fn anchors_are_where_lines_can_end() {
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(-1.0, -1.0, 2.0)], ""),
        track(2, (20.0, 0.0), (25.0, 0.0), "F.Cu", "A"),
        pad_at(11, (0.0, 0.0), "A"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(c.anchors(&id(1)), []);
    assert_eq!(c.anchors(&id(2)), [at(20.0, 0.0), at(25.0, 0.0)]);
    assert_eq!(c.anchors(&id(11)), [at(0.0, 0.0)]);
    assert_eq!(c.anchors(&id(99)), []);
}
