// Ported from KiCad: qa/tests/pcbnew/test_issue25621_via_flashing_contact_layer.cpp, qa/tests/pcbnew/test_issue25474.cpp (PadsCopperShapeConnectsPad) @ 2608f6001b
// Deliberate differences: KiCad's tests build a BOARD in code; these read one from text. KiCad's `PadsCopperShapeConnectsPad` imports a PADS board and fills its zones, which isn't ported; here a custom pad's own copper shape reaches the via.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What touches what.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use lf_board::{Board, ItemId, PcbLayerId};
use lf_connectivity::Connectivity;
use support::{
    board, board_with, footprint, id, line, mask_board, pad, smd, square, track, vendor, via, zone,
};

const F_CU: PcbLayerId = PcbLayerId::F_CU;
const IN1_CU: PcbLayerId = PcbLayerId::IN1_CU;
const IN2_CU: PcbLayerId = PcbLayerId(6);
const B_CU: PcbLayerId = PcbLayerId::B_CU;

const NO_INNER: &str = "(remove_unused_layers yes) (keep_end_layers yes)";

/// What touches item `n`, by number.
fn touching(board: &Board, n: u32) -> Vec<ItemId> {
    Connectivity::build(board).touching(&id(n))
}

fn ids(numbers: &[u32]) -> Vec<ItemId> {
    numbers.iter().map(|n| id(*n)).collect()
}

/// A footprint at the origin with the one pad.
fn one_pad(n: u32, pad: String) -> String {
    footprint(n, (0.0, 0.0), &[pad])
}

#[test]
fn track_end_on_a_pad_touches() {
    let b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        one_pad(10, smd(11, "1", (0.0, 0.0), "A")),
        // Its end stops 0.1 mm of copper short of the pad's edge.
        track(2, (0.0, 0.7), (0.0, 5.0), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 11), ids(&[1]));
    assert_eq!(touching(&b, 1), ids(&[11]));
    assert_eq!(touching(&b, 2), ids(&[]));
}

#[test]
fn track_crossing_mid_segment_touches() {
    // Tracks can change net, so the two nets don't matter.
    let b = board(&[
        track(1, (-5.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, -5.0), (0.0, 5.0), "F.Cu", "B"),
        track(3, (-5.0, 5.0), (5.0, 6.0), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 1), ids(&[2]));
    assert_eq!(touching(&b, 2), ids(&[1]));
    assert_eq!(touching(&b, 3), ids(&[]));
}

#[test]
fn round_ends_that_only_meet_do_not_touch() {
    // Both are 0.2 mm wide: at 0.2 mm apart the edges meet, and KiCad asks for less.
    let b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 0.2), (5.0, 0.2), "F.Cu", "A"),
        track(3, (0.0, 0.399999), (5.0, 0.399999), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 2), ids(&[3]));
}

#[test]
fn an_arc_touches_where_it_passes() {
    let arc = "(arc (start -2 0) (mid 0 -2) (end 2 0) (width 0.2) (layer \"F.Cu\") (net \"A\")
        (uuid \"00000000-0000-4000-8000-000000000005\"))"
        .to_string();
    let b = board(&[
        arc,
        track(1, (0.0, -5.0), (0.0, -2.0), "F.Cu", "A"),
        // Inside the arc's box, and clear of its copper.
        track(2, (-0.5, -0.5), (0.5, -0.5), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 5), ids(&[1]));
    assert_eq!(touching(&b, 2), ids(&[]));
}

#[test]
fn tracks_on_different_layers_do_not_touch() {
    let b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 0.0), (0.0, 5.0), "B.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 1), ids(&[]));
    assert_eq!(touching(&b, 2), ids(&[]));
}

#[test]
fn a_via_joins_both() {
    let b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        via(3, (0.0, 0.0), "A", ""),
        track(2, (0.0, 0.0), (0.0, 5.0), "B.Cu", "A"),
        // A blind via that stops above B.Cu.
        "(via blind (at 0 5) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"In1.Cu\") (net \"A\")
          (uuid \"00000000-0000-4000-8000-000000000004\"))"
            .to_string(),
    ]);
    assert_eq!(touching(&b, 3), ids(&[1, 2]));
    assert_eq!(touching(&b, 4), ids(&[]));
}

#[test]
fn contacts_come_in_the_engines_order() {
    // The file's order is drawing, footprint, track, zone; the engine's is zones, tracks,
    // pads, drawings.
    let b = board(&[
        line(7, (0.0, 0.0), (3.0, 0.0), "F.Cu", "A"),
        one_pad(10, smd(6, "1", (0.0, 0.0), "A")),
        track(5, (0.0, 0.0), (0.0, 3.0), "F.Cu", "A"),
        track(3, (0.0, 0.0), (0.0, -3.0), "F.Cu", "A"),
        zone(9, "F.Cu", "A", &[&square(-1.0, -1.0, 2.0)], ""),
        via(1, (0.0, 0.0), "A", ""),
    ]);
    assert_eq!(touching(&b, 1), ids(&[9, 5, 3, 6, 7]));
    assert_eq!(touching(&b, 9), ids(&[5, 3, 1, 6, 7]));
}

#[test]
fn pads_of_two_nets_that_overlap_do_not_touch() {
    let b = board(&[
        one_pad(10, smd(11, "1", (0.0, 0.0), "A")),
        one_pad(20, smd(21, "1", (0.5, 0.0), "B")),
    ]);
    assert_eq!(touching(&b, 11), ids(&[]));
    assert_eq!(touching(&b, 21), ids(&[]));
}

#[test]
fn with_one_net_they_do() {
    let b = board(&[
        one_pad(10, smd(11, "1", (0.0, 0.0), "A")),
        one_pad(20, smd(21, "1", (0.5, 0.0), "A")),
        // No net at all is one net too.
        one_pad(30, smd(31, "1", (9.0, 0.0), "")),
        one_pad(40, smd(41, "1", (9.5, 0.0), "")),
    ]);
    assert_eq!(touching(&b, 11), ids(&[21]));
    assert_eq!(touching(&b, 21), ids(&[11]));
    assert_eq!(touching(&b, 31), ids(&[41]));
}

#[test]
fn a_free_via_keeps_its_net() {
    let pads = one_pad(10, smd(11, "1", (0.0, 0.0), "A"));
    let free = board(&[pads.clone(), via(1, (0.0, 0.0), "B", "(free yes)")]);
    assert_eq!(touching(&free, 1), ids(&[]));
    let tied = board(&[pads, via(1, (0.0, 0.0), "B", "")]);
    assert_eq!(touching(&tied, 1), ids(&[11]));
}

#[test]
fn copper_shape_on_the_board_touches() {
    let b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        line(2, (2.0, -3.0), (2.0, 3.0), "F.Cu", ""),
    ]);
    assert_eq!(touching(&b, 2), ids(&[1]));
    assert_eq!(touching(&b, 1), ids(&[2]));
}

#[test]
fn a_silkscreen_shape_is_not_an_item() {
    let b = board(&[
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        line(2, (2.0, -3.0), (2.0, 3.0), "F.SilkS", ""),
    ]);
    assert_eq!(touching(&b, 2), ids(&[]));
    assert_eq!(touching(&b, 1), ids(&[]));
}

#[test]
fn a_footprints_own_copper_is_not_an_item() {
    let copper =
        "(fp_line (start -3 0) (end 3 0) (stroke (width 0.2) (type solid)) (layer \"F.Cu\")
        (uuid \"00000000-0000-4000-8000-000000000012\"))"
            .to_string();
    let b = board(&[
        footprint(
            10,
            (0.0, 0.0),
            &[
                copper,
                zone(13, "F.Cu", "A", &[&square(-5.0, -5.0, 10.0)], ""),
            ],
        ),
        track(1, (2.0, -3.0), (2.0, 3.0), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 1), ids(&[]));
}

#[test]
fn zone_island_touches_the_pad_inside_it() {
    let b = board(&[
        zone(
            9,
            "F.Cu",
            "A",
            &[&square(-5.0, -5.0, 10.0), &square(20.0, 0.0, 10.0)],
            "",
        ),
        one_pad(10, smd(11, "1", (0.0, 0.0), "A")),
        // Between the islands.
        one_pad(20, smd(21, "1", (12.0, 0.0), "A")),
        // Another net, which neither the pad nor the zone can change.
        one_pad(30, smd(31, "1", (3.0, 3.0), "B")),
    ]);
    assert_eq!(touching(&b, 9), ids(&[11]));
    assert_eq!(touching(&b, 11), ids(&[9]));
    assert_eq!(touching(&b, 21), ids(&[]));
    assert_eq!(touching(&b, 31), ids(&[]));
}

#[test]
fn a_zone_touches_only_on_its_own_layer() {
    let b = board(&[
        zone(9, "In1.Cu", "A", &[&square(-5.0, -5.0, 10.0)], ""),
        track(1, (0.0, 0.0), (1.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 0.0), (1.0, 0.0), "In1.Cu", "A"),
        via(3, (3.0, 3.0), "A", ""),
    ]);
    assert_eq!(touching(&b, 9), ids(&[2, 3]));
}

#[test]
fn a_track_that_grazes_a_fill_touches_it() {
    let b = board(&[
        zone(9, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        // Both ends are outside; the copper reaches 0.1 mm past the centre line.
        track(1, (3.0, -0.099999), (5.0, -0.099999), "F.Cu", "A"),
        track(2, (3.0, -0.1), (5.0, -0.1), "F.Cu", "A"),
        // Right through, with both ends outside.
        track(3, (-5.0, 5.0), (15.0, 5.0), "F.Cu", "A"),
        // An end exactly on the fill's edge.
        track(4, (10.0, 2.0), (15.0, 2.0), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 9), ids(&[1, 3, 4]));
}

/// A plane with a hole, as a file holds it: one outline, with a slit that joins the hole to
/// the edge.
const SLIT: [(f64, f64); 10] = [
    (-10.0, -10.0),
    (10.0, -10.0),
    (10.0, 10.0),
    (-10.0, 10.0),
    (-10.0, 0.0),
    (-2.0, 0.0),
    (-2.0, 2.0),
    (2.0, 2.0),
    (2.0, -2.0),
    (-2.0, -2.0),
];

fn plane_with_a_hole() -> Vec<(f64, f64)> {
    let mut points = SLIT.to_vec();
    points.extend([(-2.0, 0.0), (-10.0, 0.0)]);
    points
}

#[test]
fn a_hole_joined_by_a_slit_stays_empty_and_the_slit_is_copper() {
    let b = board(&[
        zone(9, "F.Cu", "A", &[&plane_with_a_hole()], ""),
        via(1, (0.0, 0.0), "A", ""),
        via(2, (-6.0, 0.0), "A", ""),
        via(3, (1.9, 0.0), "A", ""),
        // On the slit itself, and 1 nm to each side of it.
        track(4, (-5.0, 0.0), (-5.0, 0.0), "F.Cu", "A"),
        track(5, (-4.0, 0.000001), (-4.0, 0.000001), "F.Cu", "A"),
        track(6, (-3.0, -0.000001), (-3.0, -0.000001), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 9), ids(&[2, 3, 4, 5, 6]));
}

#[test]
fn a_fill_with_no_area_touches_nothing() {
    // KiCad makes no triangles of either, so nothing can touch them.
    let flat: &[(f64, f64)] = &[(0.0, 0.0), (10.0, 0.0), (5.0, 0.0)];
    let spike: &[(f64, f64)] = &[
        (0.0, 5.0),
        (5.0, 5.0),
        (20.0, 5.0),
        (5.0, 5.0),
        (5.0, 10.0),
        (0.0, 10.0),
    ];
    let b = board(&[
        zone(8, "F.Cu", "A", &[flat], ""),
        zone(9, "F.Cu", "A", &[spike], ""),
        track(1, (2.0, 0.0), (2.0, 1.0), "F.Cu", "A"),
        // On the spike, which is a line out and back.
        track(2, (12.0, 5.0), (12.0, 6.0), "F.Cu", "A"),
        track(3, (2.0, 7.0), (3.0, 7.0), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 8), ids(&[]));
    assert_eq!(touching(&b, 9), ids(&[3]));
}

#[test]
fn a_teardrop_touches_what_its_outline_holds() {
    let b = board(&[
        zone(
            9,
            "F.Cu",
            "A",
            &[&square(0.0, 0.0, 2.0)],
            "(attr (teardrop (type padvia)))",
        ),
        track(1, (1.0, 1.0), (5.0, 1.0), "F.Cu", "A"),
        track(2, (-3.0, -0.05), (5.0, -0.05), "F.Cu", "A"),
        track(3, (-3.0, -0.15), (5.0, -0.15), "F.Cu", "B"),
    ]);
    assert_eq!(touching(&b, 9), ids(&[1, 2]));
}

#[test]
fn an_unfilled_zone_touches_nothing() {
    let b = board(&[
        zone(9, "F.Cu", "A", &[], ""),
        one_pad(10, smd(11, "1", (0.0, 0.0), "A")),
    ]);
    assert_eq!(touching(&b, 9), ids(&[]));
    assert_eq!(touching(&b, 11), ids(&[]));
}

#[test]
fn no_zone_connection_override_is_respected() {
    // `zone_layer_connections` names the layers flashed for a zone; every other is kept
    // unconnected.
    let round = |layers: &str| {
        format!(
            "(size 1 1) (drill 0.5) (layers \"*.Cu\") {NO_INNER} (zone_layer_connections {layers})"
        )
    };
    let b = board(&[
        zone(8, "In1.Cu", "A", &[&square(-10.0, -10.0, 20.0)], ""),
        zone(9, "F.Cu", "A", &[&square(-10.0, -10.0, 20.0)], ""),
        via(
            1,
            (0.0, 0.0),
            "A",
            &format!("{NO_INNER} (zone_layer_connections)"),
        ),
        via(
            2,
            (3.0, 0.0),
            "A",
            &format!("{NO_INNER} (zone_layer_connections \"In1.Cu\")"),
        ),
        footprint(
            10,
            (0.0, 0.0),
            &[
                pad(11, "1", "thru_hole circle", (0.0, 5.0), &round(""), "A"),
                pad(
                    12,
                    "2",
                    "thru_hole circle",
                    (3.0, 5.0),
                    &round("\"In1.Cu\""),
                    "A",
                ),
            ],
        ),
    ]);
    assert_eq!(touching(&b, 8), ids(&[2, 12]));
    // The outer layers are always flashed, so the override means nothing there.
    assert_eq!(touching(&b, 9), ids(&[1, 2, 11, 12]));
}

#[test]
fn a_backdrilled_layer_does_not_join_a_zone() {
    let drill = "(backdrill (size 0.5) (layers \"B.Cu\" \"In2.Cu\"))";
    let b = board(&[
        zone(7, "In1.Cu", "A", &[&square(-10.0, -10.0, 20.0)], ""),
        zone(8, "In2.Cu", "A", &[&square(-10.0, -10.0, 20.0)], ""),
        via(1, (0.0, 0.0), "A", drill),
        one_pad(
            10,
            pad(
                11,
                "1",
                "thru_hole circle",
                (3.0, 0.0),
                &format!("(size 1 1) (drill 0.5) (layers \"*.Cu\") {drill}"),
                "A",
            ),
        ),
    ]);
    assert_eq!(touching(&b, 7), ids(&[1, 11]));
    assert_eq!(touching(&b, 8), ids(&[]));
}

#[test]
fn two_zones_of_one_net_touch_where_outlines_overlap() {
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        // A corner inside the first.
        zone(2, "F.Cu", "A", &[&square(9.0, 9.0, 10.0)], ""),
        // Wholly inside the first.
        zone(3, "F.Cu", "A", &[&square(2.0, 2.0, 1.0)], ""),
        // Inside the first, on another net or another layer.
        zone(4, "F.Cu", "B", &[&square(4.0, 4.0, 1.0)], ""),
        zone(5, "B.Cu", "A", &[&square(4.0, 4.0, 1.0)], ""),
        // An edge on the first's edge.
        zone(6, "F.Cu", "A", &[&square(-5.0, 2.0, 5.0)], ""),
    ]);
    assert_eq!(touching(&b, 1), ids(&[2, 3, 6]));
    assert_eq!(touching(&b, 2), ids(&[1]));
    assert_eq!(touching(&b, 4), ids(&[]));
    assert_eq!(touching(&b, 5), ids(&[]));
}

#[test]
fn a_zone_inside_another_touches_it_whichever_comes_first() {
    let (small, large) = ([square(2.0, 2.0, 1.0)], [square(0.0, 0.0, 10.0)]);
    for (first, second) in [(&small, &large), (&large, &small)] {
        let b = board(&[
            zone(1, "F.Cu", "A", &[&first[0]], ""),
            zone(2, "F.Cu", "A", &[&second[0]], ""),
        ]);
        assert_eq!(touching(&b, 1), ids(&[2]));
    }
}

#[test]
fn zones_that_cross_with_no_corner_inside_do_not_touch() {
    // KiCad looks only for an outline point of one inside the other.
    let b = board(&[
        zone(1, "F.Cu", "A", &[&square(0.0, 0.0, 10.0)], ""),
        zone(
            2,
            "F.Cu",
            "A",
            &[&[(-5.0, 4.0), (15.0, 4.0), (15.0, 6.0), (-5.0, 6.0)]],
            "",
        ),
    ]);
    assert_eq!(touching(&b, 1), ids(&[]));
}

/// `PadsCopperShapeConnectsPad`.
#[test]
fn custom_pad_shape_connects() {
    let body = "(size 0.5 0.5) (layers \"F.Cu\") (options (clearance outline) (anchor rect))
        (primitives (gr_poly (pts (xy 0 0) (xy 4 -1) (xy 4 1)) (width 0) (fill yes)))";
    let b = board(&[
        via(1, (4.0, 0.0), "A", ""),
        // In the shape's box, and clear of its slope.
        via(2, (1.0, -0.8), "A", ""),
        one_pad(10, pad(11, "1", "smd custom", (0.0, 0.0), body, "A")),
    ]);
    assert_eq!(touching(&b, 11), ids(&[1]));
}

#[test]
fn a_pads_centre_joins_a_zone_its_copper_misses() {
    // KiCad's anchor is the pad's position, which an offset moves the copper away from.
    let b = board(&[
        zone(9, "F.Cu", "A", &[&square(-1.0, -1.0, 2.0)], ""),
        one_pad(
            10,
            pad(
                11,
                "1",
                "smd rect",
                (0.0, 0.0),
                "(size 1 1) (drill (offset 5 0)) (layers \"F.Cu\")",
                "A",
            ),
        ),
    ]);
    assert_eq!(touching(&b, 11), ids(&[9]));
}

#[test]
fn an_unplated_pad_is_found_only_by_its_front_layer() {
    // KiCad indexes every pad that isn't plated through by its first copper layer.
    let b = board(&[
        one_pad(
            10,
            pad(
                11,
                "",
                "np_thru_hole circle",
                (0.0, 0.0),
                "(size 2 2) (drill 1) (layers \"*.Cu\")",
                "",
            ),
        ),
        track(1, (0.0, 0.0), (5.0, 0.0), "F.Cu", "A"),
        track(2, (0.0, 0.0), (5.0, 0.0), "B.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 11), ids(&[1]));
}

#[test]
fn via_touching_a_pad_on_the_front_only_has_no_inner_rings() {
    let body = format!(
        "(size 5 5) (drill 2.5) (layers \"*.Cu\") {NO_INNER}
         (padstack (mode front_inner_back)
           (layer \"Inner\" (shape circle) (size 3 3))
           (layer \"B.Cu\" (shape circle) (size 5 5)))"
    );
    let b = board(&[
        // Inside the 5 mm front copper, and 0.4 mm clear of the 3 mm inner copper.
        via(1, (2.2, 0.0), "GND", NO_INNER),
        one_pad(
            10,
            pad(11, "1", "thru_hole circle", (0.0, 0.0), &body, "GND"),
        ),
    ]);
    let c = Connectivity::build(&b);
    assert!(c.is_connected_on_layer(&b, &id(1), F_CU));
    assert!(!c.is_connected_on_layer(&b, &id(1), IN1_CU));
    for item in [id(1), id(11)] {
        let layers = c.flashing().copper_layers(&b, &item);
        assert_eq!(layers.seq(), [F_CU, B_CU], "{item}");
    }
}

#[test]
fn via_keeps_the_ring_on_the_layer_its_track_is_on() {
    let b = board(&[
        via(1, (0.0, 0.0), "GND", NO_INNER),
        track(2, (0.0, 0.0), (5.0, 0.0), "In1.Cu", "GND"),
    ]);
    let c = Connectivity::build(&b);
    assert!(c.is_connected_on_layer(&b, &id(1), IN1_CU));
    assert!(!c.is_connected_on_layer(&b, &id(1), IN2_CU));
    let layers = c.flashing().copper_layers(&b, &id(1));
    assert_eq!(layers.seq(), [F_CU, B_CU, IN1_CU]);
}

#[test]
fn a_zone_or_a_shape_or_another_net_does_not_keep_a_ring() {
    let b = board(&[
        zone(9, "In1.Cu", "GND", &[&square(-5.0, -5.0, 10.0)], ""),
        via(1, (0.0, 0.0), "GND", NO_INNER),
        line(2, (0.0, 0.0), (5.0, 0.0), "In2.Cu", "GND"),
        via(3, (20.0, 0.0), "GND", NO_INNER),
        track(4, (20.0, 0.0), (25.0, 0.0), "In1.Cu", "VCC"),
    ]);
    let c = Connectivity::build(&b);
    assert_eq!(c.touching(&id(1)), ids(&[9, 2]));
    assert_eq!(c.touching(&id(3)), ids(&[4]));
    for item in [id(1), id(3)] {
        let layers = c.flashing().copper_layers(&b, &item);
        assert_eq!(layers.seq(), [F_CU, B_CU], "{item}");
    }
}

#[test]
fn what_keeps_a_pads_ring_beside_another_pad() {
    let body = |more: &str| format!("(size 2 2) (drill 1) (layers \"*.Cu\") {more}");
    let first = || {
        pad(
            11,
            "1",
            "thru_hole circle",
            (0.0, 0.0),
            &body(NO_INNER),
            "A",
        )
    };
    let second = |more: &str| pad(12, "2", "thru_hole circle", (0.8, 0.0), &body(more), "A");
    let apart = |more: &str| vec![one_pad(10, first()), one_pad(20, second(more))];
    for (items, joined) in [
        // Pads of one footprint never keep each other's rings.
        (
            vec![footprint(10, (0.0, 0.0), &[first(), second("")])],
            false,
        ),
        // Nor do two pads that would each wait for the other.
        (apart(NO_INNER), false),
        // A pad that keeps its copper everywhere does.
        (apart(""), true),
    ] {
        let b = board(&items);
        let c = Connectivity::build(&b);
        assert_eq!(c.touching(&id(11)), ids(&[12]));
        assert_eq!(c.is_connected_on_layer(&b, &id(11), IN1_CU), joined);
        let mut layers = vec![F_CU, B_CU];
        if joined {
            layers.extend([IN1_CU, IN2_CU]);
        }
        assert_eq!(c.flashing().copper_layers(&b, &id(11)).seq(), layers);
    }
}

#[test]
fn a_conditional_ring_touches_only_by_its_hole() {
    // On In1.Cu the via is its 0.3 mm hole until something joins it there.
    let b = board(&[
        via(1, (0.0, 0.0), "A", NO_INNER),
        track(2, (0.35, -3.0), (0.35, 3.0), "In1.Cu", "A"),
        track(3, (0.35, -3.0), (0.35, 3.0), "F.Cu", "A"),
        track(4, (-0.2, -3.0), (-0.2, 3.0), "In2.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 1), ids(&[3, 4]));
}

/// A round 1 mm pad on F.Cu and F.Mask, in a footprint of its own.
fn round_pad(n: u32, at: (f64, f64), more: &str) -> String {
    let body = format!("(size 1 1) (layers \"F.Cu\" \"F.Mask\") {more}");
    one_pad(n - 1, pad(n, "1", "smd circle", at, &body, "A"))
}

/// Two round pads whose boxes overlap and whose copper is 0.06 mm apart.
fn near_pads(more: &str) -> [String; 2] {
    [
        round_pad(11, (0.0, 0.0), more),
        round_pad(21, (0.75, 0.75), more),
    ]
}

#[test]
fn pads_whose_mask_openings_meet_are_joined() {
    assert_eq!(touching(&mask_board(0.05, &near_pads("")), 11), ids(&[21]));
    assert_eq!(touching(&mask_board(0.02, &near_pads("")), 11), ids(&[]));
    assert_eq!(touching(&mask_board(0.0, &near_pads("")), 11), ids(&[]));
}

#[test]
fn a_pads_own_mask_margin_comes_first() {
    let wide = near_pads("(solder_mask_margin 0.05)");
    assert_eq!(touching(&mask_board(0.0, &wide), 11), ids(&[21]));
    let none = near_pads("(solder_mask_margin 0)");
    assert_eq!(touching(&mask_board(0.05, &none), 11), ids(&[]));
    // Then its footprint's.
    let body = "(size 1 1) (layers \"F.Cu\" \"F.Mask\")";
    let in_footprint = |n: u32, at| {
        let pad = pad(n, "1", "smd circle", at, body, "A");
        footprint(
            n - 1,
            (0.0, 0.0),
            &["(solder_mask_margin 0.05)".to_string(), pad],
        )
    };
    let items = [in_footprint(11, (0.0, 0.0)), in_footprint(21, (0.75, 0.75))];
    assert_eq!(touching(&mask_board(0.0, &items), 11), ids(&[21]));
}

#[test]
fn mask_openings_join_only_items_whose_boxes_meet() {
    // The boxes are those of the copper, so KiCad never looks at these two.
    let items = [
        round_pad(11, (0.0, 0.0), ""),
        round_pad(21, (1.05, 0.0), ""),
    ];
    assert_eq!(touching(&mask_board(0.1, &items), 11), ids(&[]));
}

#[test]
fn a_layer_the_board_does_not_have_joins_nothing() {
    let setup = "(setup (pad_to_mask_clearance 0.05))";
    let without = board_with("(3 \"B.Mask\" user)", setup, &near_pads(""));
    assert_eq!(touching(&without, 11), ids(&[]));
    let with = board_with("(1 \"F.Mask\" user)", setup, &near_pads(""));
    assert_eq!(touching(&with, 11), ids(&[21]));
}

#[test]
fn a_conditional_via_or_pad_is_only_its_hole_on_the_mask() {
    // `flashingFor` asks `ConditionallyFlashed` about F.Mask, which is never the drill's start
    // or end, so the opening is the hole, with no expansion.
    let near = round_pad(11, (0.6, 0.6), "");
    let joined = |item: String| touching(&mask_board(0.05, &[near.clone(), item]), 11);
    assert_eq!(joined(via(1, (0.0, 0.0), "A", "")), ids(&[1]));
    assert_eq!(joined(via(1, (0.0, 0.0), "A", NO_INNER)), ids(&[]));
    assert_eq!(
        joined(via(1, (0.0, 0.0), "A", "(tenting (front yes))")),
        ids(&[])
    );
    let plated = |more: &str| {
        let body = format!("(size 0.6 0.6) (drill 0.3) (layers \"*.Cu\" \"*.Mask\") {more}");
        one_pad(30, pad(1, "1", "thru_hole circle", (0.0, 0.0), &body, "A"))
    };
    assert_eq!(joined(plated("")), ids(&[1]));
    assert_eq!(joined(plated(NO_INNER)), ids(&[]));
}

#[test]
fn a_tracks_mask_opening_widens_and_a_shapes_does_not() {
    // 0.107 mm of clear copper between the pad and a slanted line.
    let near = round_pad(11, (2.0, 1.0), "");
    let touches = |item: &str| {
        let item = format!(
            "{item} (solder_mask_margin 0.15) (net \"A\")
            (uuid \"00000000-0000-4000-8000-000000000001\"))"
        );
        touching(&mask_board(0.0, &[near.clone(), item]), 11)
    };
    let layers = "(layers \"F.Cu\" \"F.Mask\")";
    let track = "(segment (start 0 0) (end 3 3) (width 0.2)";
    assert_eq!(touches(&format!("{track} {layers}")), ids(&[1]));
    assert_eq!(touches(&format!("{track} (layer \"F.Cu\")")), ids(&[]));
    // `MakeEffectiveShapesWithLineEndings` takes the wider width for a shape's line endings
    // only, so its body keeps its copper's width.
    let shape = "(gr_line (start 0 0) (end 3 3) (stroke (width 0.2) (type solid))";
    assert_eq!(touches(&format!("{shape} {layers}")), ids(&[]));
}

#[test]
fn items_at_the_ends_of_the_coordinate_range_touch() {
    let far = 2147.4;
    let b = board(&[
        track(1, (far, far), (far - 1.0, far), "F.Cu", "A"),
        track(2, (far, far), (far, far - 1.0), "F.Cu", "A"),
        track(3, (-far, -far), (far, far), "F.Cu", "A"),
        track(4, (-far, -far), (1.0 - far, -far), "F.Cu", "A"),
        zone(
            9,
            "F.Cu",
            "A",
            &[&[(-far, -far), (far, -far), (far, far), (-far, far)]],
            "",
        ),
        track(5, (0.0, 100.0), (1.0, 100.0), "F.Cu", "A"),
    ]);
    assert_eq!(touching(&b, 3), ids(&[9, 1, 2, 4]));
    assert_eq!(touching(&b, 9), ids(&[1, 2, 3, 4, 5]));
}

#[test]
fn an_item_that_is_not_there_touches_nothing() {
    let b = board(&[]);
    let c = Connectivity::build(&b);
    assert_eq!(c.touching(&id(1)), ids(&[]));
    assert!(!c.is_connected_on_layer(&b, &id(1), F_CU));
}

/// Every item's contacts and the layers it has copper on.
fn answers(board: &Board, c: &Connectivity) -> Vec<(ItemId, Vec<ItemId>, u128)> {
    board
        .items()
        .map(|(id, _)| {
            let layers = c.flashing().copper_layers(board, id).0;
            (*id, c.touching(id), layers)
        })
        .collect()
}

#[test]
fn threads_do_not_change_the_contacts() {
    let b = vendor("demos/pic_programmer/pic_programmer.kicad_pcb");
    let one = answers(&b, &Connectivity::build_on(&b, 1));
    let eight = answers(&b, &Connectivity::build_on(&b, 8));
    let contacts: usize = one.iter().map(|(_, t, _)| t.len()).sum();
    assert!(contacts > 500, "only {contacts} contacts");
    assert!(one == eight, "the contacts differ");
    assert!(one == answers(&b, &Connectivity::build(&b)));
}

#[test]
fn contacts_go_both_ways() {
    let b = vendor("demos/pic_programmer/pic_programmer.kicad_pcb");
    let c = Connectivity::build(&b);
    for (item, _) in b.items() {
        for other in c.touching(item) {
            assert_ne!(other, *item);
            assert!(c.touching(&other).contains(item), "{item} and {other}");
        }
    }
}
