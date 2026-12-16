// Ported from KiCad: none (tests for Leadframe's report of what the reader leaves out)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `read_board_reporting` counts what the reader leaves out of a file, or changes, as KiCad's
//! reader does.

use lf_pcb_io::{
    DROP_GENERATOR_WITHOUT_MEMBERS, DROP_UNKNOWN_LAYER, DROP_ZONE_WITHOUT_OUTLINE, ReadDrop,
    read_board, read_board_reporting,
};

const BOARD: &str = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (gr_line (start 0 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer "Nowhere.Layer")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (zone (net 0) (net_name "") (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000002")
    (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25)
    (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)))
  (generated (uuid "00000000-0000-0000-0000-000000000003") (type tuning_pattern)
    (name "Tuning Pattern") (layer "F.Cu") (members))
)
"#;

#[test]
fn each_kind_of_drop_is_counted() {
    let (board, drops) = read_board_reporting(BOARD).unwrap();
    let count = |kind| {
        drops
            .iter()
            .find(|d: &&ReadDrop| d.kind == kind)
            .map(|d| d.count)
    };
    assert_eq!(count(DROP_UNKNOWN_LAYER), Some(1), "{drops:?}");
    assert_eq!(count(DROP_ZONE_WITHOUT_OUTLINE), Some(1), "{drops:?}");
    assert_eq!(count(DROP_GENERATOR_WITHOUT_MEMBERS), Some(1), "{drops:?}");
    assert_eq!(drops.len(), 3, "{drops:?}");
    // The same board as `read_board` gives.
    assert_eq!(board, read_board(BOARD).unwrap());
    // Reading a board that drops nothing reports nothing, and counts don't leak between reads.
    let clean =
        r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99"))"#;
    assert_eq!(read_board_reporting(clean).unwrap().1, Vec::new());
}

/// An item that fails to read is named by its place among the board's children and its UUID.
#[test]
fn a_bad_item_says_where_it_is() {
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (segment (start 0 0) (end 1 0) (width 0.2) (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001"))
  (segment (start 0 0) (end 1 0) (width 0.2) (layer "F.Cu") (bogus 1) (uuid "00000000-0000-0000-0000-000000000002"))
)
"#;
    let err = read_board(text).unwrap_err().to_string();
    assert!(err.contains("child 5 of the board"), "{err}");
    assert!(
        err.contains("00000000-0000-0000-0000-000000000002"),
        "{err}"
    );
}
