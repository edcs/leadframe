// Ported from KiCad: none (tests for Leadframe's port of the selection tool's narrowing)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Choosing what a click selects: KiCad's `GuessSelectionCandidates` and the group promotion
//! before it, which decide when the selection tool asks with a menu.

use std::collections::BTreeSet;

use lf_board::net_settings::NetSettings;
use lf_board::{Board, BoardChild, BoardItem, ItemId, Kiid, PcbLayerId};
use lf_geom::{Vector2I, mm_to_iu};
use lf_inspect::{Candidates, HitOptions, Inspector, SelectOptions};

fn pt(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm_to_iu(x), mm_to_iu(y))
}

fn uuid(n: u8) -> ItemId {
    Kiid::parse(&format!("00000000-0000-0000-0000-0000000000{n:02x}")).unwrap()
}

/// The options a viewer at `mm_per_px` gives, with `active` the active layer.
fn opts(mm_per_px: f64, active: PcbLayerId) -> SelectOptions {
    let px = mm_per_px * 1e6;
    SelectOptions {
        hit: HitOptions {
            visible: (0..PcbLayerId::COUNT)
                .map(PcbLayerId)
                .collect::<BTreeSet<_>>(),
            active_layer: active,
            tolerance_iu: (5.0 * px).round() as i32,
        },
        one_pixel_iu: px,
        viewport: None,
        high_contrast: false,
    }
}

fn board(items: &str) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (13 "F.Paste" user)
    (5 "F.SilkS" user) (7 "B.SilkS" user))
  {items})
"#
    );
    lf_pcb_io::read_board(&text).expect("the test board reads")
}

fn candidates(board: &Board, at: Vector2I, o: &SelectOptions) -> Candidates {
    Inspector::new(board, NetSettings::default()).selection_candidates(board, at, o)
}

fn first_footprint(board: &Board) -> (ItemId, ItemId) {
    board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(fid) => match board.item(fid) {
                Some(BoardItem::Footprint(fp)) => Some((*fid, fp.pads[0])),
                _ => None,
            },
            _ => None,
        })
        .expect("the board has a footprint")
}

fn segment(n: u8, from: (f64, f64), to: (f64, f64), layer: &str) -> String {
    format!(
        r#"(segment (start {} {}) (end {} {}) (width 0.25) (layer "{layer}") (net 0) (uuid "00000000-0000-0000-0000-0000000000{n:02x}"))"#,
        from.0, from.1, to.0, to.1
    )
}

#[test]
fn guess_prefers_a_pad_inside_its_footprint() {
    // A pad and a silkscreen line make a hull much larger than the pad.
    let b = board(
        r#"(footprint "Test:R" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001") (at 20 30)
    (fp_line (start -1 0.8) (end 2 0.8) (stroke (width 0.1) (type solid)) (layer "F.SilkS")
      (uuid "00000000-0000-0000-0000-000000000003"))
    (pad "1" smd rect (at 1 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-000000000002")))"#,
    );
    let (fp, pad) = first_footprint(&b);
    let c = candidates(&b, pt(21.0, 30.0), &opts(0.01, PcbLayerId::F_CU));
    assert_eq!(c.items, vec![pad]);
    assert_eq!(c.more, vec![fp]);
}

#[test]
fn guess_keeps_a_footprint_its_pads_cover() {
    // A footprint that is all pad has no area of its own to click, so KiCad asks.
    let b = board(
        r#"(footprint "Test:TP" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001") (at 20 30)
    (property "Reference" "TP1" (at 0 0 0) (layer "F.SilkS") (hide yes) (uuid "00000000-0000-0000-0000-000000000003")
      (effects (font (size 1 1) (thickness 0.15))))
    (property "Value" "TP" (at 0 0 0) (layer "F.Fab") (hide yes) (uuid "00000000-0000-0000-0000-000000000004")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-000000000002")))"#,
    );
    let (fp, pad) = first_footprint(&b);
    let c = candidates(&b, pt(20.0, 30.0), &opts(0.01, PcbLayerId::F_CU));
    assert_eq!(c.items, vec![pad, fp]);
}

#[test]
fn guess_prefers_a_via_to_the_track_under_it() {
    let b = board(&format!(
        r#"{}
  (via (at 5 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 0) (uuid "00000000-0000-0000-0000-000000000002"))"#,
        segment(1, (0.0, 0.0), (10.0, 0.0), "F.Cu")
    ));
    let c = candidates(&b, pt(5.0, 0.0), &opts(0.01, PcbLayerId::F_CU));
    assert_eq!(c.items, vec![uuid(2)]);
    assert_eq!(c.more, vec![uuid(1)]);
}

#[test]
fn guess_prefers_the_exact_hit() {
    // At 0.02 mm a pixel, the second track is 0.075 mm (under four pixels) away: hit, but
    // sloppier than the first by more than a pixel.
    let b = board(&format!(
        "{}\n  {}",
        segment(1, (0.0, 0.0), (10.0, 0.0), "F.Cu"),
        segment(2, (0.0, 0.3), (10.0, 0.3), "F.Cu")
    ));
    let o = opts(0.02, PcbLayerId::F_CU);
    let inspector = Inspector::new(&b, NetSettings::default());
    assert_eq!(inspector.hit_test(&b, pt(5.0, 0.1), &o.hit).len(), 2);
    let c = candidates(&b, pt(5.0, 0.1), &o);
    assert_eq!(c.items, vec![uuid(1)]);
    assert_eq!(c.more, vec![uuid(2)]);
}

#[test]
fn guess_asks_between_crossing_tracks() {
    let b = board(&format!(
        "{}\n  {}",
        segment(1, (0.0, 0.0), (10.0, 0.0), "F.Cu"),
        segment(2, (5.0, -5.0), (5.0, 5.0), "F.Cu")
    ));
    let c = candidates(&b, pt(5.0, 0.0), &opts(0.01, PcbLayerId::F_CU));
    assert_eq!(c.items, vec![uuid(1), uuid(2)]);
    assert!(c.more.is_empty());
}

#[test]
fn guess_prefers_the_active_layer() {
    let b = board(&format!(
        "{}\n  {}",
        segment(1, (0.0, 0.0), (10.0, 0.0), "F.Cu"),
        segment(2, (5.0, -5.0), (5.0, 5.0), "B.Cu")
    ));
    let c = candidates(&b, pt(5.0, 0.0), &opts(0.01, PcbLayerId::B_CU));
    assert_eq!(c.items, vec![uuid(2)]);
    assert_eq!(c.more, vec![uuid(1)]);
}

#[test]
fn guess_prefers_silkscreen_when_a_silk_layer_is_active() {
    let b = board(&format!(
        r#"{}
  (gr_line (start 5 -1) (end 5 1) (stroke (width 0.1) (type solid)) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000002"))"#,
        segment(1, (0.0, 0.0), (10.0, 0.0), "F.Cu")
    ));
    let c = candidates(&b, pt(5.0, 0.0), &opts(0.01, PcbLayerId::F_SILKS));
    assert_eq!(c.items, vec![uuid(2)]);
}

#[test]
fn hierarchy_selects_the_group_a_track_is_in() {
    let b = board(&format!(
        r#"{}
  (group "" (uuid "00000000-0000-0000-0000-000000000009") (members "00000000-0000-0000-0000-000000000001"))"#,
        segment(1, (0.0, 0.0), (10.0, 0.0), "F.Cu")
    ));
    let c = candidates(&b, pt(5.0, 0.0), &opts(0.01, PcbLayerId::F_CU));
    assert_eq!(c.items, vec![uuid(9)]);
    // The click landed on the track, which the group stands for.
    assert_eq!(c.promoted.get(&uuid(9)), Some(&uuid(1)));
}

#[test]
fn hierarchy_remembers_the_footprint_a_group_stands_for() {
    let b = board(
        r#"(footprint "Test:TP" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001") (at 20 30)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-000000000002")))
  (group "" (uuid "00000000-0000-0000-0000-000000000009") (members "00000000-0000-0000-0000-000000000001"))"#,
    );
    let c = candidates(&b, pt(20.0, 30.0), &opts(0.01, PcbLayerId::F_CU));
    // The pad and the footprint both give way to the footprint's group, which stands for the
    // footprint: its pad covers it, so the narrowing keeps the footprint.
    assert_eq!(c.items, vec![uuid(9)]);
    assert_eq!(c.promoted.get(&uuid(9)), Some(&uuid(1)));
}

#[test]
fn nothing_under_the_point_selects_nothing() {
    let b = board(&segment(1, (0.0, 0.0), (10.0, 0.0), "F.Cu"));
    let c = candidates(&b, pt(5.0, 3.0), &opts(0.01, PcbLayerId::F_CU));
    assert!(c.items.is_empty() && c.more.is_empty());
}

/// A group stands for the hit the narrowing would pick among those it was promoted from, not
/// the first one found: here a small footprint on a large one, both in one group. Each is
/// covered by its pad, so both stay, and the smaller wins.
#[test]
fn hierarchy_remembers_the_hit_the_narrowing_picks() {
    let b = board(
        r#"(footprint "Test:Big" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001") (at 20 30)
    (pad "1" smd rect (at 0 0) (size 10 10) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-000000000002")))
  (footprint "Test:Small" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000003") (at 20 30)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-000000000004")))
  (group "" (uuid "00000000-0000-0000-0000-000000000009") (members "00000000-0000-0000-0000-000000000001" "00000000-0000-0000-0000-000000000003"))"#,
    );
    let c = candidates(&b, pt(20.0, 30.0), &opts(0.01, PcbLayerId::F_CU));
    assert_eq!(c.items, vec![uuid(9)]);
    assert_eq!(c.promoted.get(&uuid(9)), Some(&uuid(3)));
}

/// `hitTestDistance` measures a drill map on its effective shape, its marks as well as its
/// outline, so a click on one map's mark beats a near miss on the other map's outline.
#[test]
fn guess_prefers_the_drill_map_whose_mark_is_clicked() {
    let map = |n: u8, x: f64| {
        format!(
            r#"(drill_map (uuid "00000000-0000-0000-0000-0000000000{n:02x}") (layer "Dwgs.User") (offset {x} 0) (size 1) (span all))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20261217) (generator "pcbnew") (generator_version "11.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (17 "Dwgs.User" user "User.Drawings") (25 "Edge.Cuts" user))
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-0000-0000-000000000010"))
  (via (at 5 5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 0) (uuid "00000000-0000-0000-0000-000000000011"))
  {}
  {})
"#,
        // The first map's mark sits on the via; the second's outline passes 0.2 mm away.
        map(1, 0.0),
        map(2, 5.2),
    );
    let b = lf_pcb_io::read_board(&text).expect("the test board reads");
    let o = opts(0.05, PcbLayerId::DWGS_USER);
    let at = pt(5.0, 5.0);
    let inspector = Inspector::new(&b, NetSettings::default());
    let hits = inspector.hit_test(&b, at, &o.hit);
    assert!(
        hits.contains(&uuid(1)) && hits.contains(&uuid(2)),
        "{hits:?}"
    );
    let c = candidates(&b, at, &o);
    assert_eq!(c.items, vec![uuid(1)]);
    assert!(c.more.contains(&uuid(2)), "{c:?}");
}

/// A board with one filled teardrop zone on F.Cu, with `general` as given.
fn teardrop_board(general: &str) -> (Board, ItemId) {
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (general {general})
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (net 0 "")
  (zone (net 0) (net_name "") (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000007")
    (hatch edge 0.5) (attr (teardrop (type padvia))) (connect_pads (clearance 0))
    (min_thickness 0.25) (filled_areas_thickness no)
    (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)))
    (filled_polygon (layer "F.Cu") (pts (xy 1 1) (xy 9 1) (xy 9 9) (xy 1 9)))))
"#
    );
    let board = lf_pcb_io::read_board(&text).expect("the test board reads");
    let zone = uuid(7);
    assert!(matches!(board.item(&zone), Some(BoardItem::Zone(z)) if z.is_teardrop_area()));
    (board, zone)
}

#[test]
fn a_click_never_takes_a_teardrop() {
    // KiCad's `Selectable` refuses a teardrop, which belongs to its pad or via, unless the
    // board uses legacy teardrops.
    let o = opts(0.01, PcbLayerId::F_CU);
    let (b, zone) = teardrop_board("(thickness 1.6)");
    let inspector = Inspector::new(&b, NetSettings::default());
    assert_eq!(inspector.hit_test(&b, pt(5.0, 5.0), &o.hit), vec![zone]);
    assert!(candidates(&b, pt(5.0, 5.0), &o).items.is_empty());
    assert!(
        inspector
            .move_candidates(&b, pt(5.0, 5.0), &o)
            .items
            .is_empty()
    );
    let (b, zone) = teardrop_board("(thickness 1.6) (legacy_teardrops yes)");
    assert_eq!(candidates(&b, pt(5.0, 5.0), &o).items, vec![zone]);
}
