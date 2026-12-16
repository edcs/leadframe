// Ported from KiCad: none (tests for Leadframe's report of what the reader leaves out)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `read_board_reporting` counts what the reader leaves out of a file, or changes, as KiCad's
//! reader does.

use lf_pcb_io::{
    DROP_FILL_SEGMENTS, DROP_GENERATOR_WITHOUT_MEMBERS, DROP_LEGACY_STROKED_FILL,
    DROP_PAD_ORPHANED_NET, DROP_UNKNOWN_LAYER, DROP_ZONE_WITHOUT_OUTLINE, ReadDrop, read_board,
    read_board_reporting,
};

const BOARD: &str = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (gr_line (start 0 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer "Nowhere.Layer")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (zone (net 0) (net_name "") (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000002")
    (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25)
    (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)))
  (generated (uuid "00000000-0000-0000-0000-000000000003") (type tuning_pattern)
    (name "Tuning Pattern") (layer "F.Cu") (members))
  (net 1 "GND")
  (footprint "R" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000004") (at 0 0)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "VCC")
      (uuid "00000000-0000-0000-0000-000000000005")))
)
"#;

fn counts(drops: &[ReadDrop], kind: &str) -> Option<usize> {
    drops.iter().find(|d| d.kind == kind).map(|d| d.count)
}

/// A zone from a file before 20250210, with the fill named by `fill`.
fn legacy_zone(version: u32, extra: &str, fill: &str) -> String {
    format!(
        r#"(kicad_pcb (version {version}) (generator "pcbnew")
  (zone (net 0) (net_name "") (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000002")
    (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25) {extra}
    (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)))
    {fill})
)
"#
    )
}

const FILLED_POLYGON: &str = "(filled_polygon (layer \"F.Cu\") (pts (xy 1 1) (xy 9 1) (xy 9 9)))";
const FILL_SEGMENTS: &str = "(fill_segments (pts (xy 1 1) (xy 9 1)) (pts (xy 1 2) (xy 9 2)))";

#[test]
fn legacy_zone_fills_are_counted() {
    let drops = |version, extra, fill| {
        read_board_reporting(&legacy_zone(version, extra, fill))
            .unwrap()
            .1
    };
    // A stroked fill: an old file with fill polygons and no `filled_areas_thickness no`.
    let d = drops(20200119, "", FILLED_POLYGON);
    assert_eq!(counts(&d, DROP_LEGACY_STROKED_FILL), Some(1), "{d:?}");
    let d = drops(20200119, "(filled_areas_thickness yes)", FILLED_POLYGON);
    assert_eq!(counts(&d, DROP_LEGACY_STROKED_FILL), Some(1), "{d:?}");
    // `no`, a newer file, or a fill with no polygons isn't stroked.
    assert!(drops(20200119, "(filled_areas_thickness no)", FILLED_POLYGON).is_empty());
    assert!(drops(20250210, "", FILLED_POLYGON).is_empty());
    assert!(drops(20200119, "", "").is_empty());
    // Segments alone are left out; beside polygons KiCad ignores them too.
    let d = drops(20200119, "(filled_areas_thickness no)", FILL_SEGMENTS);
    assert_eq!(
        d,
        vec![ReadDrop {
            kind: DROP_FILL_SEGMENTS,
            count: 1
        }]
    );
    let both = format!("{FILLED_POLYGON} {FILL_SEGMENTS}");
    assert!(drops(20200119, "(filled_areas_thickness no)", &both).is_empty());
}

/// `DSNLEXER::parseDouble` refuses a number out of a double's range, too large or rounding to
/// zero, and the error says which item holds it.
#[test]
fn a_number_out_of_range_fails_to_read() {
    for value in ["1e999", "-1e999", "1e-999"] {
        let text = format!(
            r#"(kicad_pcb (version 20261031) (generator "pcbnew")
  (gr_text "x" (at {value} 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000001")
    (effects (font (size 1 1) (thickness 0.15))))
)
"#
        );
        let err = read_board(&text).unwrap_err().to_string();
        assert!(err.contains(value), "{err}");
        assert!(err.contains("child 3 of the board"), "{err}");
        assert!(
            err.contains("00000000-0000-0000-0000-000000000001"),
            "{err}"
        );
    }
    // A tiny value that a double still holds reads.
    let tiny = r#"(kicad_pcb (version 20261031) (generator "pcbnew")
  (gr_text "x" (at 1e-310 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000001")
    (effects (font (size 1 1) (thickness 0.15))))
)
"#;
    assert!(read_board(tiny).is_ok());
}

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
    assert_eq!(count(DROP_PAD_ORPHANED_NET), Some(1), "{drops:?}");
    assert_eq!(drops.len(), 4, "{drops:?}");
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
