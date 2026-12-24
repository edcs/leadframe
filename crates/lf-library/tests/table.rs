// Ported from KiCad: qa/tests/common/test_library_tables.cpp (EmptyString, ParseFromFile, ParseAndConstruct) @ 717864d
// Deliberate differences: KiCad's symbol-table fixtures are read as footprint tables by swapping the header word, since only footprint tables are read; nesting and cycles are not ported yet; the Rust-only cases (duplicate nicknames, row checks, error positions, escaping) have no KiCad counterpart
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_library::{LibraryTable, TableRow, format_table, parse_table, verify_rows};

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn row(name: &str, kind: &str, uri: &str) -> TableRow {
    TableRow {
        name: name.to_string(),
        kind: kind.to_string(),
        uri: uri.to_string(),
        ..TableRow::default()
    }
}

/// KiCad's fixtures for other kinds of table are formatted the same way, so reading them as
/// footprint tables checks the same cases.
fn as_footprints(name: &str) -> String {
    fixture(name).replacen("(sym_lib_table", "(fp_lib_table", 1)
}

#[test]
fn a_table_kicad_wrote_formats_back_byte_for_byte() {
    let text = fixture("fp-lib-table");
    assert_eq!(format_table(&parse_table(&text).unwrap()), text);
}

#[test]
fn duplicate_nicknames_are_refused_with_kicads_message() {
    let rows = vec![
        row("Device", "KiCad", "/a.pretty"),
        row("Device", "KiCad", "/b.pretty"),
    ];
    let err = verify_rows(&rows).unwrap_err();
    assert_eq!(err.row, 1);
    assert!(err.message.contains("Device"));
    assert_eq!(
        err.message,
        "Multiple libraries cannot share the same nickname ('Device')."
    );
}

#[test]
fn an_empty_string_is_not_a_table() {
    assert!(parse_table("").is_err());
}

#[test]
fn the_footprint_table_has_its_rows() {
    let table = parse_table(&fixture("fp-lib-table")).unwrap();
    assert_eq!(table.rows.len(), 146);
    assert_eq!(table.version, Some(7));
    let first = &table.rows[0];
    assert_eq!(first.name, "Audio_Module");
    assert_eq!(first.kind, "Kicad");
    assert_eq!(first.uri, "${KICAD8_FOOTPRINT_DIR}/Audio_Module.pretty");
    assert_eq!(first.options, "");
    assert_eq!(first.description, "Audio Module footprints");
    assert!(!first.hidden && !first.disabled);
}

#[test]
fn other_kinds_of_table_are_refused_with_kicads_message() {
    let err = parse_table(&fixture("sym-lib-table")).unwrap_err();
    assert_eq!(err.message, "The library table is of wrong type");
    let design_blocks = "(design_block_lib_table\n\t(version 7)\n)\n";
    assert_eq!(
        parse_table(design_blocks).unwrap_err().message,
        "The library table is of wrong type"
    );
}

#[test]
fn nested_and_cyclic_tables_parse_as_ordinary_rows() {
    let rows = |name: &str, expected: usize| {
        let table = parse_table(&as_footprints(name)).unwrap();
        assert_eq!(table.rows.len(), expected, "{name}");
        table
    };
    let nested = rows("nested-symbols", 6);
    assert!(nested.rows.iter().any(|r| r.kind == "Table"));
    let hidden = rows("nested-hidden", 4);
    assert_eq!(hidden.rows.iter().filter(|r| r.hidden).count(), 1);
    let disabled = rows("nested-disabled", 4);
    assert_eq!(disabled.rows.iter().filter(|r| r.disabled).count(), 1);
    rows("cycle", 2);
    rows("sym-hand-edited", 2);
}

#[test]
fn tables_with_markers_format_back_byte_for_byte() {
    for name in [
        "sym-lib-table",
        "nested-symbols",
        "nested-disabled",
        "nested-hidden",
        "cycle",
    ] {
        let text = as_footprints(name);
        let table = parse_table(&text).unwrap();
        assert_eq!(format_table(&table), text, "{name}");
    }
}

#[test]
fn a_hand_edited_table_is_read_and_written_in_kicads_shape() {
    let table = parse_table(&as_footprints("sym-hand-edited")).unwrap();
    assert!(table.rows.iter().all(|r| r.hidden && r.disabled));
    let text = format_table(&table);
    assert!(text.starts_with("(fp_lib_table\n\t(version 7)\n\t(lib (name "));
    assert_eq!(parse_table(&text).unwrap(), table);
    assert!(
        text.contains("(descr \"Video symbols\") (disabled) (hidden))\n)\n"),
        "{text}"
    );
}

#[test]
fn syntax_errors_name_kicads_line_and_column() {
    let err = parse_table(&as_footprints("corrupted")).unwrap_err();
    assert_eq!(err.message, "Syntax error at line 6, column 9");
    assert_eq!(err.line, 6);
    let err = parse_table(&as_footprints("truncated")).unwrap_err();
    assert_eq!(err.message, "Syntax error at line 11, column 1");
    assert_eq!(err.line, 11);
}

#[test]
fn syntax_errors_in_the_other_places_the_grammar_raises() {
    let at = |text: &str| parse_table(text).unwrap_err().message;
    // Not a table type.
    assert_eq!(at("(bogus)"), "Syntax error at line 1, column 2");
    // A row that isn't `lib`.
    assert_eq!(
        at("(fp_lib_table\n (foo))"),
        "Syntax error at line 2, column 3"
    );
    // A later member that doesn't match, where the row's closing parenthesis was expected.
    assert_eq!(
        at("(fp_lib_table\n (lib (name a) (bad b)))"),
        "Syntax error at line 2, column 16"
    );
    // An unterminated quote, at the end of the input.
    assert_eq!(
        at("(fp_lib_table (lib (name \"a"),
        "Syntax error at line 1, column 28"
    );
    // No closing parenthesis for the table.
    assert_eq!(
        at("(fp_lib_table (version 7)"),
        "Syntax error at line 1, column 26"
    );
    // Not the whole input, and not a table at all: no position.
    let junk = parse_table("(fp_lib_table) x").unwrap_err();
    assert_eq!(
        (junk.line, junk.message.as_str()),
        (
            0,
            "An unexpected error occurred while reading library table"
        )
    );
    assert_eq!(parse_table("hello").unwrap_err().line, 0);
}

#[test]
fn values_are_quoted_or_bare_and_unescape_as_kicad_does() {
    let text = "(fp_lib_table (lib (name Plain) (type \"Ki\\\"Cad\") (uri \"a\\\\b\\nc\\q\") (options \"\") (descr x) (hidden) (disabled)))";
    let table = parse_table(text).unwrap();
    let r = &table.rows[0];
    assert_eq!(r.name, "Plain");
    assert_eq!(r.kind, "Ki\"Cad");
    assert_eq!(r.uri, "a\\b\nc\\q");
    assert_eq!(r.description, "x");
    assert!(r.hidden && r.disabled);
}

#[test]
fn a_row_writes_its_markers_after_its_fields_and_slashes_for_backslashes() {
    let mut r = row("Win", "KiCad", "C:\\libs\\Win.pretty");
    r.description = "say \"hi\"\nthere".to_string();
    r.disabled = true;
    r.hidden = true;
    let table = LibraryTable {
        version: Some(3),
        rows: vec![r.clone()],
    };
    let text = format_table(&table);
    assert!(text.contains("(uri \"C:/libs/Win.pretty\")"), "{text}");
    assert!(
        text.contains("(descr \"say \\\"hi\\\"\\nthere\")"),
        "{text}"
    );
    let back = parse_table(&text).unwrap();
    assert_eq!(back.version, Some(7));
    assert_eq!(back.rows[0].uri, "C:/libs/Win.pretty");
    assert!(back.rows[0].disabled && back.rows[0].hidden);
    assert_eq!(back.rows[0].description, r.description);
}

#[test]
fn an_empty_table_formats_as_kicad_writes_it() {
    let text = "(fp_lib_table\n\t(version 7)\n)\n";
    let table = parse_table(text).unwrap();
    assert!(table.rows.is_empty());
    assert_eq!(format_table(&table), text);
}

#[test]
fn nicknames_and_uris_are_checked_as_the_table_editor_checks_them() {
    let one = |name: &str, uri: &str| verify_rows(&[row(name, "KiCad", uri)]).unwrap_err();
    assert_eq!(one("", "/a").message, "Library must have a nickname.");
    assert_eq!(one("  ", "/a").message, "Library must have a nickname.");
    assert_eq!(
        one("A:B", "/a").message,
        "Illegal character ':' in nickname 'A:B'."
    );
    assert_eq!(
        one("A\\B", "/a").message,
        "Illegal character '\\' in nickname 'A\\B'."
    );
    assert_eq!(
        one("A\tB", "/a").message,
        "Illegal character '\t' in nickname 'A\tB'."
    );
    assert_eq!(one("A", " ").message, "Library must have a URI.");
    assert!(verify_rows(&[row(" Device ", "KiCad", "/a"), row("Other", "KiCad", "/b")]).is_ok());
    // Trimmed names clash.
    let err = verify_rows(&[
        row("Device", "KiCad", "/a"),
        row("Other", "KiCad", "/b"),
        row(" Device", "KiCad", "/c"),
    ])
    .unwrap_err();
    assert_eq!(err.row, 2);
    // A bad row is reported ahead of a duplicate, and by its index in the list.
    let err = verify_rows(&[
        row("A", "KiCad", "/a"),
        row("A", "KiCad", "/a"),
        row("", "KiCad", "/c"),
    ])
    .unwrap_err();
    assert_eq!(
        (err.row, err.message.as_str()),
        (2, "Library must have a nickname.")
    );
}
