// Ported from KiCad: common/io/kicad/kicad_io_utils.cpp @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_sexpr::{FormatMode, Node, Token, parse, prettify, to_kicad_text};

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).unwrap()
}

fn assert_roundtrip(name: &str) {
    let text = fixture(name);
    let node = parse(&text).unwrap();
    assert_eq!(to_kicad_text(&node), text, "{name} did not round-trip");
}

#[test]
fn prettify_matches_kicad_fixture() {
    assert_roundtrip("teardrop_close_via.kicad_pcb");
}

#[test]
fn prettify_matches_footprint_and_zone_fixture() {
    assert_roundtrip("teardrop_spike.kicad_pcb");
}

#[test]
fn prettify_matches_long_xy_runs() {
    assert_roundtrip("issue25521_zone_names.kicad_pcb");
}

#[test]
fn xy_run_wraps_at_column_99() {
    let mut src = String::from("(pts");
    for i in 0..30 {
        src.push_str(&format!(" (xy {i} {i})"));
    }
    src.push(')');
    let out = prettify(&src, FormatMode::Normal);
    for line in out.lines() {
        // A point may start before column 99 and run past it, but never by more than one point.
        assert!(line.len() < 99 + 12, "line too long: {line:?}");
    }
    assert!(out.lines().count() > 3);
    assert!(out.ends_with(")\n"));
}

#[test]
fn short_lists_stay_on_one_line() {
    assert_eq!(prettify("(a  b\n c)", FormatMode::Normal), "(a b c)\n");
    assert_eq!(
        prettify("(a (b c) (d))", FormatMode::Normal),
        "(a\n\t(b c)\n\t(d)\n)\n"
    );
}

#[test]
fn long_token_lists_wrap_past_the_threshold() {
    let words: Vec<String> = (0..30).map(|i| format!("w{i:02}")).collect();
    let out = prettify(&format!("(group {})", words.join(" ")), FormatMode::Normal);
    assert!(out.contains("\n\t"), "expected a wrapped line: {out:?}");
}

#[test]
fn quoted_text_is_untouched() {
    let src = r#"(a "x  (y) \" z" b)"#;
    assert_eq!(prettify(src, FormatMode::Normal), format!("{src}\n"));
}

#[test]
fn comment_lines_at_top_level_are_kept() {
    assert_eq!(
        prettify("# a  \"b (c\n(d)", FormatMode::Normal),
        "# a  \"b (c\n(d)\n"
    );
}

#[test]
fn compact_text_property_keeps_short_forms_inline() {
    let src = "(text (at 1 2) (effects (font (size 1 1)) (justify left)))";
    let normal = prettify(src, FormatMode::Normal);
    let compact = prettify(src, FormatMode::CompactTextProperty);
    assert_ne!(normal, compact);
    assert!(compact.contains("(font (size 1 1))"), "{compact}");
}

#[test]
fn library_table_rows_stay_on_one_line() {
    let src = "(fp_lib_table (version 7) (lib (name \"a\") (type \"KiCad\") (uri \"/x\")))";
    let out = prettify(src, FormatMode::LibraryTable);
    assert!(
        out.contains("(lib (name \"a\") (type \"KiCad\") (uri \"/x\"))"),
        "{out}"
    );
}

#[test]
fn to_kicad_text_ends_with_newline() {
    let node = Node::List(vec![Node::Symbol("a".into())]);
    assert_eq!(to_kicad_text(&node), "(a)\n");
}

#[test]
fn token_round_trips_through_text() {
    assert_eq!(Token::from_str("kicad_pcb"), Some(Token::KicadPcb));
    assert_eq!(Token::KicadPcb.as_str(), "kicad_pcb");
    assert_eq!(Token::from_str("not_a_keyword"), None);
    assert_eq!(Token::from_str("xy"), Some(Token::Xy));
}

#[test]
fn long_whitespace_runs_are_linear() {
    // Long runs of blanks, after an opening paren and inside a quoted string.
    let blanks = " ".repeat(300_000);
    let compact = format!("(a ({blanks}b) \"{blanks}\" c)");
    let start = std::time::Instant::now();
    let out = prettify(&compact, FormatMode::Normal);
    assert!(out.contains(&format!("\"{blanks}\"")));
    assert!(
        start.elapsed() < std::time::Duration::from_secs(2),
        "prettify took {:?}",
        start.elapsed()
    );
}
