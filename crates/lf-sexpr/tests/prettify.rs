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
    assert_eq!(
        prettify(&src, FormatMode::Normal),
        concat!(
            "(pts\n",
            "\t(xy 0 0) (xy 1 1) (xy 2 2) (xy 3 3) (xy 4 4) (xy 5 5) (xy 6 6) (xy 7 7) (xy 8 8) (xy 9 9) (xy 10 10)\n",
            "\t(xy 11 11) (xy 12 12) (xy 13 13) (xy 14 14) (xy 15 15) (xy 16 16) (xy 17 17) (xy 18 18) (xy 19 19)\n",
            "\t(xy 20 20) (xy 21 21) (xy 22 22) (xy 23 23) (xy 24 24) (xy 25 25) (xy 26 26) (xy 27 27) (xy 28 28)\n",
            "\t(xy 29 29)\n",
            ")\n"
        )
    );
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
    assert_eq!(
        out,
        concat!(
            "(group w00 w01 w02 w03 w04 w05 w06 w07 w08 w09 w10 w11 w12 w13 w14 w15 w16\n",
            "\tw17 w18 w19 w20 w21 w22 w23 w24 w25 w26 w27 w28 w29\n",
            ")\n"
        )
    );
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
    assert_eq!(
        normal,
        "(text\n\t(at 1 2)\n\t(effects\n\t\t(font\n\t\t\t(size 1 1)\n\t\t)\n\t\t(justify left)\n\t)\n)\n"
    );
    assert_eq!(
        compact,
        "(text\n\t(at 1 2)\n\t(effects\n\t\t(font (size 1 1))\n\t\t(justify left)\n\t)\n)\n"
    );
}

#[test]
fn library_table_rows_stay_on_one_line() {
    let src = "(fp_lib_table (version 7) (lib (name \"a\") (type \"KiCad\") (uri \"/x\")))";
    let out = prettify(src, FormatMode::LibraryTable);
    assert_eq!(
        out,
        "(fp_lib_table\n\t(version 7)\n\t(lib (name \"a\") (type \"KiCad\") (uri \"/x\"))\n)\n"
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

/// Base64 of `len` bytes of 0x42, in 76-column chunks like `FormatStreamData`.
fn base64_of_b(len: usize) -> Vec<String> {
    let mut text = "QkJC".repeat(len / 3);
    match len % 3 {
        1 => text.push_str("Qg=="),
        2 => text.push_str("QkI="),
        _ => {}
    }
    text.as_bytes()
        .chunks(76)
        .map(|c| String::from_utf8(c.to_vec()).unwrap())
        .collect()
}

/// `PrettifyLargeImageData` (qa/tests/common/test_richio.cpp): a 2 MiB image prettifies to one
/// base64 chunk per line, none near `STRING_LINE_READER`'s 16 MB line limit.
#[test]
fn large_image_data_is_one_chunk_per_line() {
    let chunks = base64_of_b(2 * 1024 * 1024);
    let mut src =
        String::from("(kicad_sch (version 20231120) (generator \"eeschema\")(image (at 0 0)(data");
    for c in &chunks {
        src.push_str(&format!("\n\"{c}\""));
    }
    src.push_str("))");
    src.push(')');
    let out = prettify(&src, FormatMode::Normal);

    let mut expected = String::from(
        "(kicad_sch\n\t(version 20231120)\n\t(generator \"eeschema\")\n\t(image\n\t\t(at 0 0)\n\t\t(data",
    );
    for (i, c) in chunks.iter().enumerate() {
        expected.push_str(if i == 0 { " " } else { "\n\t\t\t" });
        expected.push_str(&format!("\"{c}\""));
    }
    expected.push_str("\n\t\t)\n\t)\n)\n");
    assert_eq!(out, expected);
    assert!(out.lines().all(|l| l.len() < 16_000_000));
}

/// `PrettifyLongQuotedString` (qa/tests/common/test_richio.cpp): a 1.1 MB quoted value stays
/// whole on its line.
#[test]
fn long_quoted_string_stays_on_one_line() {
    let value = "A".repeat(1_100_000);
    let src =
        format!("(kicad_sch (version 20231120)(property \"Description\" \"{value}\" (at 0 0 0)))");
    let out = prettify(&src, FormatMode::Normal);
    assert_eq!(
        out,
        format!(
            "(kicad_sch\n\t(version 20231120)\n\t(property \"Description\" \"{value}\"\n\t\t(at 0 0 0)\n\t)\n)\n"
        )
    );
    assert!(out.lines().all(|l| l.len() < 16_000_000));
}

fn prettifier_case(base: &str, ext: &str) {
    let input = fixture(&format!("{base}.{ext}"));
    let golden = fixture(&format!("{base}_formatted.{ext}"));
    // The file parses the same way before and after, and formats to the golden.
    let out = prettify(&input, FormatMode::Normal);
    assert_eq!(parse(&input).unwrap(), parse(&out).unwrap(), "{base}");
    assert_eq!(out, golden, "{base} does not match its golden");
}

/// `BoardAndFootprintPrettifier` (qa/tests/pcbnew/test_prettifier.cpp).
#[test]
fn prettifier_matches_golden_footprint() {
    prettifier_case("Reverb_BTDR-1V", "kicad_mod");
}

#[test]
fn prettifier_matches_golden_dense_footprint() {
    prettifier_case(
        "Samtec_HLE-133-02-xx-DV-PE-LC_2x33_P2.54mm_Horizontal",
        "kicad_mod",
    );
}

#[test]
fn prettifier_matches_golden_board_with_group_and_image() {
    prettifier_case("group_and_image", "kicad_pcb");
}

/// The `ParseAndConstruct` case of qa/tests/common/test_library_tables.cpp: a table KiCad wrote
/// formats back to itself in library-table mode, from its pretty and from its compact form.
#[test]
fn library_tables_format_back_to_themselves() {
    for name in [
        "nested-symbols",
        "nested-disabled",
        "nested-hidden",
        "cycle",
    ] {
        let text = fixture(&format!("libraries/{name}"));
        assert_eq!(
            prettify(&text, FormatMode::LibraryTable),
            text,
            "{name} (pretty)"
        );
        let compact = lf_sexpr::write_compact(&parse(&text).unwrap());
        assert_eq!(
            prettify(&compact, FormatMode::LibraryTable),
            text,
            "{name} (compact)"
        );
    }
}

/// A top-level list's text is its head's text followed by each list element's
/// [`lf_sexpr::element_text`], so a writer can keep the elements' text and put the list
/// together again.
#[test]
fn a_list_is_its_elements_texts_put_together() {
    for name in [
        "teardrop_close_via.kicad_pcb",
        "teardrop_spike.kicad_pcb",
        "issue25521_zone_names.kicad_pcb",
        "group_and_image.kicad_pcb",
        "Reverb_BTDR-1V.kicad_mod",
    ] {
        let node = parse(&fixture(name)).unwrap();
        let mut checked = 0;
        let mut lists = vec![node.clone()];
        // The board, and each of its elements that are lists themselves (footprints among them).
        if let Node::List(items) = &node {
            lists.extend(items.iter().filter(|n| matches!(n, Node::List(_))).cloned());
        }
        for list in lists {
            let Node::List(items) = &list else {
                unreachable!()
            };
            let head = items.iter().take_while(|n| !matches!(n, Node::List(_)));
            let head_len = head.count();
            if head_len == items.len() {
                continue;
            }
            let opening = to_kicad_text(&Node::List(items[..head_len].to_vec()));
            let mut text = opening.strip_suffix(")\n").unwrap().to_string();
            let mut whole = true;
            for item in &items[head_len..] {
                match lf_sexpr::element_text(item) {
                    Some(t) => text.push_str(&t),
                    None => whole = false,
                }
            }
            if !whole {
                continue;
            }
            text.push_str("\n)\n");
            assert_eq!(text, to_kicad_text(&list), "{name}");
            checked += 1;
        }
        assert!(checked > 1, "{name}: only {checked} lists put together");
    }
}
