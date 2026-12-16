// Ported from KiCad: none (tests of the board reader and writer framework)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::Path;

use lf_board::BoardChild;
use lf_pcb_io::{
    GENERATOR_VERSION, ReadError, SEXPR_BOARD_FILE_VERSION, WriteError, item_from_sexpr,
    read_board, write_board,
};

fn roundtrip(text: &str) -> String {
    write_board(&read_board(text).unwrap()).unwrap()
}

/// The header lines the writer always puts first.
fn stamped_header() -> String {
    format!(
        "(kicad_pcb\n\t(version {SEXPR_BOARD_FILE_VERSION})\n\t(generator \"pcbnew\")\n\t(generator_version \"{GENERATOR_VERSION}\")\n"
    )
}

#[test]
fn lossy_old_format_refused() {
    let board = read_board(
        "(kicad_pcb (version 20221018) (generator pcbnew)\n  (general (thickness 1.6))\n)\n",
    )
    .unwrap();
    assert_eq!(board.header.version, 20221018);
    assert_eq!(board.raw_node_count(), 1);
    assert_eq!(write_board(&board), Err(WriteError::Lossy { raw_nodes: 1 }));
}

#[test]
fn old_format_without_raw_children_writes() {
    let board = read_board("(kicad_pcb (version 20221018) (generator pcbnew))").unwrap();
    assert_eq!(
        write_board(&board).unwrap(),
        format!("{})\n", stamped_header())
    );
}

#[test]
fn every_child_is_raw_in_file_order() {
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n  (general (thickness 1.6) (legacy_teardrops no))\n  (paper \"A4\")\n  (layers (0 \"F.Cu\" signal))\n  (footprint \"R\" (layer \"F.Cu\"))\n  (segment (start 0 0) (end 1 1))\n  (embedded_fonts no)\n)\n";
    let board = read_board(text).unwrap();
    let heads: Vec<&str> = board
        .children
        .iter()
        .map(|c| match c {
            BoardChild::Raw(n) => n.head().unwrap(),
            BoardChild::Item(_) => panic!("nothing is typed yet"),
        })
        .collect();
    assert_eq!(
        heads,
        [
            "general",
            "paper",
            "layers",
            "footprint",
            "segment",
            "embedded_fonts"
        ]
    );
    assert_eq!(board.header.generator, "pcbnew");
    assert_eq!(board.header.generator_version.as_deref(), Some("10.99"));
}

#[test]
fn header_is_always_stamped() {
    let out = roundtrip(
        "(kicad_pcb (version 20260206) (generator \"some_script\") (generator_version \"1.0\")\n  (general (thickness 1.6))\n)\n",
    );
    assert_eq!(
        out,
        format!(
            "{}\t(general\n\t\t(thickness 1.6)\n\t)\n)\n",
            stamped_header()
        )
    );
}

#[test]
fn legacy_host_reads_as_generator_and_is_not_written() {
    let board = read_board("(kicad_pcb (version 20171130) (host pcbnew \"(5.1.5)\"))").unwrap();
    assert_eq!(board.header.generator, "pcbnew");
    assert_eq!(board.header.generator_version, None);
    assert!(board.children.is_empty());
}

#[test]
fn missing_version_reads_as_20201115() {
    let board = read_board("(kicad_pcb (host pcbnew 5))").unwrap();
    assert_eq!(board.header.version, 20201115);
}

#[test]
fn future_format_refused() {
    let err = read_board("(kicad_pcb (version 20991231) (generator \"pcbnew\"))").unwrap_err();
    assert_eq!(err, ReadError::FutureFormat { version: 20991231 });
}

#[test]
fn not_a_board_refused() {
    assert!(matches!(
        read_board("(kicad_sch (version 20250114))"),
        Err(ReadError::NotABoard)
    ));
    assert!(matches!(read_board("(kicad_pcb"), Err(ReadError::Parse(_))));
}

#[test]
fn sections_are_written_in_kicad_order() {
    // format( const BOARD* ): header sections, footprints, drawings, points, tracks, zones,
    // groups, generators, constraints, net chains, then embedded fonts and files. Drawings sort
    // by KICAD_T first, so a text comes after every shape. Children of one kind keep their
    // relative order, and a head the writer doesn't know stays behind the child before it.
    let text = "(kicad_pcb (version 20261031)\n\
        (embedded_fonts no)\n\
        (zone (net_name \"\"))\n\
        (segment (start 0 0))\n\
        (gr_text \"T\")\n\
        (gr_line (start 0 0))\n\
        (net_class \"legacy\")\n\
        (gr_rect (start 1 1))\n\
        (footprint \"R2\")\n\
        (footprint \"R1\")\n\
        (setup (pad_to_mask_clearance 0))\n\
        (general (thickness 1.6))\n\
        )";
    let out = roundtrip(text);
    let order: Vec<&str> = out
        .lines()
        .filter(|l| l.starts_with("\t(") && !l.starts_with("\t\t"))
        .map(|l| {
            l.trim_start_matches("\t(")
                .split([' ', ')'])
                .next()
                .unwrap()
        })
        .collect();
    assert_eq!(
        order,
        [
            "version",
            "generator",
            "generator_version",
            "general",
            "setup",
            "footprint",
            "footprint",
            "gr_line",
            "net_class",
            "gr_rect",
            "gr_text",
            "segment",
            "zone",
            "embedded_fonts",
        ]
    );
    let r2 = out.find("\"R2\"").unwrap();
    assert!(r2 < out.find("\"R1\"").unwrap());
}

#[test]
fn dimensions_sort_by_their_type() {
    let text = "(kicad_pcb (version 20261031)\n\
        (dimension (type orthogonal))\n\
        (dimension (type aligned))\n\
        (target plus)\n\
        (gr_text_box \"x\")\n\
        )";
    let out = roundtrip(text);
    let pos = |s: &str| out.find(s).unwrap();
    assert!(pos("gr_text_box") < pos("aligned"));
    assert!(pos("aligned") < pos("orthogonal"));
    assert!(pos("orthogonal") < pos("target"));
}

#[test]
fn untyped_item_text_is_refused() {
    assert_eq!(
        item_from_sexpr("(segment (start 0 0) (end 1 1))"),
        Err(ReadError::Untyped("segment".into()))
    );
}

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../lf-sexpr/tests/data")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// Replaces a KiCad-saved file's first four lines with the header the writer stamps.
fn with_stamped_header(text: &str) -> String {
    let mut lines = text.splitn(5, '\n');
    let first: Vec<&str> = lines.by_ref().take(4).collect();
    assert_eq!(first[0], "(kicad_pcb");
    assert!(first[1].starts_with("\t(version "));
    assert!(first[2].starts_with("\t(generator "));
    assert!(first[3].starts_with("\t(generator_version "));
    format!("{}{}", stamped_header(), lines.next().unwrap())
}

/// The local stand-in for the oracle: KiCad-saved boards come back byte for byte, apart from
/// the stamped header.
#[test]
fn kicad_saved_fixtures_roundtrip() {
    for name in [
        "teardrop_spike.kicad_pcb",
        "issue25521_zone_names.kicad_pcb",
    ] {
        let text = fixture(name);
        assert_eq!(roundtrip(&text), with_stamped_header(&text), "{name}");
    }
}

/// This fixture was edited by hand after KiCad saved it: its via and segment sit before the
/// board outline. format( const BOARD* ) writes drawings before tracks, so the writer moves
/// the outline up and changes nothing else.
#[test]
fn hand_ordered_fixture_is_put_in_kicad_order() {
    let text = with_stamped_header(&fixture("teardrop_close_via.kicad_pcb"));
    let rect_at = text.find("\t(gr_rect").unwrap();
    let rect_end = rect_at + text[rect_at..].find("\n\t)\n").unwrap() + 4;
    let via_at = text.find("\t(via").unwrap();
    assert!(via_at < rect_at);
    let expected = format!(
        "{}{}{}{}",
        &text[..via_at],
        &text[rect_at..rect_end],
        &text[via_at..rect_at],
        &text[rect_end..]
    );
    assert_eq!(roundtrip(&text), expected);
}
