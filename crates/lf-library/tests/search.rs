// Ported from KiCad: qa/tests/common/test_lib_tree_model_adapter.cpp (SingleLetterSearchMatchesDeviceNameOverKeywordCollision), common/eda_pattern_match.cpp (EDA_COMBINED_MATCHER::ScoreTerms), common/lib_tree_model.cpp (LIB_TREE_NODE::Compare, LIB_TREE_NODE::AssignIntrinsicRanks) @ 717864d
// Deliberate differences: KiCad's test builds a symbol tree with `TEST_LIB_TREE_ITEM`, whose terms have the footprint's shape; here the same items are catalog entries searched with `search`, which flattens the sorted tree. The other cases have no KiCad test: they pin the scores and the order the chooser gives, and Leadframe's `total`, `truncated`, skipped libraries and re-read tables
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lf_library::{
    Catalog, CatalogEntry, CombinedMatcher, Libraries, LibraryConfig, SearchTerm, search,
};

fn entry(library: &str, name: &str, keywords: &str, description: &str) -> CatalogEntry {
    CatalogEntry {
        library: library.into(),
        name: name.into(),
        description: description.into(),
        keywords: keywords.into(),
        pad_count: 2,
        unique_pad_count: 2,
    }
}

/// A catalog of `(library, name, keywords, description)`, library by library as given.
fn catalog_of(items: &[(&str, &str, &str, &str)]) -> Catalog {
    Catalog {
        entries: items.iter().map(|(l, n, k, d)| entry(l, n, k, d)).collect(),
        errors: Vec::new(),
    }
}

fn big_catalog() -> Catalog {
    Catalog {
        entries: (0..20)
            .map(|i| entry("Lib", &format!("FP_{i:02}"), "", ""))
            .collect(),
        errors: Vec::new(),
    }
}

fn ids(catalog: &Catalog, query: &str) -> Vec<String> {
    search(catalog, query, None, 1000)
        .items
        .into_iter()
        .map(|h| h.lib_id)
        .collect()
}

#[test]
fn an_exact_name_match_ranks_above_any_partial_match() {
    let hits = search(
        &catalog_of(&[
            ("Resistor_SMD", "R_0603_1608Metric", "resistor", ""),
            ("Capacitor_SMD", "C_0603_1608Metric", "capacitor", ""),
        ]),
        "R_0603_1608Metric",
        None,
        10,
    );
    assert_eq!(hits.items[0].lib_id, "Resistor_SMD:R_0603_1608Metric");
}

#[test]
fn every_query_term_has_to_match() {
    let catalog = catalog_of(&[
        (
            "Resistor_SMD",
            "R_0603_1608Metric",
            "resistor",
            "Resistor SMD 0603",
        ),
        (
            "Capacitor_SMD",
            "C_0603_1608Metric",
            "capacitor",
            "Capacitor SMD 0603",
        ),
    ]);
    assert_eq!(
        ids(&catalog, "0603 capacitor"),
        ["Capacitor_SMD:C_0603_1608Metric"]
    );
}

#[test]
fn total_counts_matches_past_the_limit() {
    let r = search(&big_catalog(), "", None, 5);
    assert_eq!(r.items.len(), 5);
    assert!(r.truncated && r.total > 5);
    assert_eq!(r.total, 20);

    let all = search(&big_catalog(), "", None, 20);
    assert_eq!(all.items.len(), 20);
    assert!(!all.truncated);
}

/// KiCad's `SingleLetterSearchMatchesDeviceNameOverKeywordCollision`: a bare device letter lands
/// on the item of that name, not on a busier item whose keywords hold the same letter.
#[test]
fn a_single_letter_lands_on_the_item_of_that_name() {
    let catalog = catalog_of(&[
        ("Device", "R", "R res resistor", "Resistor"),
        (
            "Device",
            "L",
            "inductor choke coil reactor magnetic",
            "Inductor",
        ),
        ("Device", "C", "cap capacitor", "Unpolarized capacitor"),
        ("Device", "D", "diode", "Diode"),
        (
            "Potentiometer_Digital",
            "AD5293",
            "R POT",
            "Digital potentiometer 1024 pos (SPI), TSSOP-14",
        ),
        (
            "Interface_USB",
            "AP33771",
            "USB Type C PD Sink Converter Controller CMOS Clock capacitor charger coupled",
            "USB Type-C PD Sink Controller, QFN-24",
        ),
        (
            "74xGxx",
            "74AUC1G74",
            "Single D Flip-Flop D CMOS",
            "Single D Flip-Flop, Low-Voltage CMOS",
        ),
    ]);
    for letter in ["r", "l", "c", "d"] {
        let top = &search(&catalog, letter, None, 10).items[0];
        assert_eq!(
            top.lib_id,
            format!("Device:{}", letter.to_uppercase()),
            "search letter '{letter}'"
        );
    }
}

#[test]
fn score_terms_follows_kicads_weights() {
    let terms = |texts: &[(&str, i32, bool)]| -> Vec<SearchTerm> {
        texts
            .iter()
            .map(|(t, s, n)| SearchTerm::new(t, *s, *n))
            .collect()
    };
    // Equal to the pattern: eight times the weight, and exact only for a name.
    let m = CombinedMatcher::new("led");
    assert_eq!(m.score_terms(&terms(&[("LED", 8, true)])), (64, true));
    assert_eq!(m.score_terms(&terms(&[(" LED ", 4, false)])), (32, false));
    // At the start: twice the weight; anywhere else: the weight.
    assert_eq!(m.score_terms(&terms(&[("LED_SMD", 8, true)])), (16, false));
    assert_eq!(m.score_terms(&terms(&[("Some LED", 1, false)])), (1, false));
    assert_eq!(m.score_terms(&terms(&[("diode", 4, false)])), (0, false));
    // The scores of the terms add up.
    assert_eq!(
        m.score_terms(&terms(&[
            ("LED_SMD", 4, false),
            ("LED_0603", 8, true),
            ("LED_SMD:LED_0603", 16, true),
            ("led", 4, false),
            ("led smd", 1, false),
            ("Light emitting diode", 1, false),
        ])),
        (8 + 16 + 32 + 32 + 2, false)
    );
}

#[test]
fn wildcards_regexes_and_relations_match_as_in_the_chooser() {
    let one = |pattern: &str, text: &str| -> i32 {
        CombinedMatcher::new(pattern)
            .score_terms(&[SearchTerm::new(text, 1, false)])
            .0
    };
    // `*` and `?` are wildcards; the substring matcher still runs alongside.
    assert_eq!(one("r_*metric", "r_0603_1608metric"), 2);
    assert_eq!(one("r_060?", "x r_0603"), 1);
    assert_eq!(one("r_*x", "r_0603"), 0);
    // `/.../` is a regular expression; so is `^...$`.
    assert_eq!(one("/r_0[0-9]+/", "r_0805"), 2);
    assert_eq!(one("/0[0-9]+/", "r_0805"), 1);
    assert_eq!(one("^r_0805$", "r_0805"), 2);
    assert_eq!(one("^r_08$", "r_0805"), 0);
    // `key<op>value` compares a `key=value` or `key:value` in the text, with units.
    assert_eq!(one("pitch<1.5m", "pitch=1.27m pins:8"), 2);
    assert_eq!(one("pins>=8", "pitch=1.27m pins:8"), 1);
    assert_eq!(one("pins>8", "pitch=1.27m pins:8"), 0);
    assert_eq!(one("pins=", "pitch=1.27m pins:8"), 1);
}

#[test]
fn ties_follow_the_trees_intrinsic_order() {
    // Libraries sort by name with numbers compared as numbers, ignoring case; items keep the
    // catalog's order.
    let catalog = catalog_of(&[
        ("lib10", "B", "", ""),
        ("lib10", "A", "", ""),
        ("Lib9", "Z", "", ""),
        ("aLib", "Q", "", ""),
    ]);
    assert_eq!(
        ids(&catalog, ""),
        ["aLib:Q", "Lib9:Z", "lib10:B", "lib10:A"]
    );
}

#[test]
fn libraries_sort_by_their_best_item() {
    let catalog = catalog_of(&[
        ("A_Lib", "SOT-23-5", "sot", ""),
        ("A_Lib", "Other", "", "has sot-23 in it"),
        ("B_Lib", "SOT-23", "", ""),
        ("C_Lib", "X_SOT-23_Y", "", ""),
    ]);
    // B holds the exact name, so it comes first. A's best, "SOT-23-5", starts with the query:
    // 1 + name 2 * 8 + id 16 = 33. C's best, "X_SOT-23_Y", doesn't: 1 + name 8 + id 16 = 25.
    // Within A, "Other" only has it in its description: 1 + 1 = 2.
    assert_eq!(
        ids(&catalog, "sot-23"),
        [
            "B_Lib:SOT-23",
            "A_Lib:SOT-23-5",
            "A_Lib:Other",
            "C_Lib:X_SOT-23_Y"
        ]
    );
}

#[test]
fn a_library_argument_searches_that_library_only() {
    let catalog = catalog_of(&[
        ("Resistor_SMD", "R_0603_1608Metric", "", ""),
        ("Capacitor_SMD", "C_0603_1608Metric", "", ""),
    ]);
    let hits = search(&catalog, "0603", Some("Capacitor_SMD"), 10);
    assert_eq!(hits.total, 1);
    assert_eq!(hits.items[0].lib_id, "Capacitor_SMD:C_0603_1608Metric");
}

#[test]
fn hits_carry_the_entrys_fields() {
    let catalog = catalog_of(&[("Device", "R", "R res resistor", "Resistor")]);
    let hit = &search(&catalog, "res", None, 10).items[0];
    assert_eq!(hit.lib_id, "Device:R");
    assert_eq!(hit.description, "Resistor");
    assert_eq!(hit.keywords, "R res resistor");
    assert_eq!(hit.pad_count, 2);
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("search-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn footprint(name: &str, descr: &str) -> String {
    format!(
        "(footprint \"{name}\"\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(layer \"F.Cu\")\n\t(descr \"{descr}\")\n\t(pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\"))\n)\n"
    )
}

fn lib_row(name: &str, uri: &str) -> String {
    format!(
        "\t(lib (name \"{name}\") (type \"KiCad\") (uri \"{uri}\") (options \"\") (descr \"\"))\n"
    )
}

fn table(rows: &[String]) -> String {
    format!("(fp_lib_table\n\t(version 7)\n{})\n", rows.concat())
}

/// Libraries whose settings directory is `dir/settings`, with nothing else configured.
fn libraries_in(dir: &Path) -> Libraries {
    Libraries::new(LibraryConfig {
        settings_dir: Some(dir.join("settings")),
        env: BTreeMap::new(),
        ..LibraryConfig::default()
    })
}

#[test]
fn a_library_that_does_not_load_is_skipped() {
    let dir = scratch("skipped");
    write(
        &dir.join("Good.pretty/R_0603.kicad_mod"),
        &footprint("R_0603", "a resistor"),
    );
    write(
        &dir.join("settings/fp-lib-table"),
        &table(&[
            lib_row("Missing", &format!("{}/Missing.pretty", dir.display())),
            lib_row("Undefined", "${NOBODY_DEFINED_THIS}/X.pretty"),
            lib_row("Good", &format!("{}/Good.pretty", dir.display())),
        ]),
    );
    let libraries = libraries_in(&dir);
    let rows = libraries.rows(None, &BTreeMap::new());
    assert_eq!(rows.iter().filter(|r| !r.loads).count(), 2);
    let catalog = libraries.catalog(&rows);
    assert_eq!(ids(&catalog, "0603"), ["Good:R_0603"]);
}

#[test]
fn a_table_changed_on_disk_shows_on_the_next_call() {
    let dir = scratch("changed");
    write(
        &dir.join("First.pretty/R_0603.kicad_mod"),
        &footprint("R_0603", "a resistor"),
    );
    write(
        &dir.join("Second.pretty/C_0603.kicad_mod"),
        &footprint("C_0603", "a capacitor"),
    );
    let first = lib_row("First", &format!("{}/First.pretty", dir.display()));
    write(
        &dir.join("settings/fp-lib-table"),
        &table(std::slice::from_ref(&first)),
    );
    let libraries = libraries_in(&dir);
    let found = |libraries: &Libraries| {
        let rows = libraries.rows(None, &BTreeMap::new());
        ids(&libraries.catalog(&rows), "0603")
    };
    assert_eq!(found(&libraries), ["First:R_0603"]);

    write(
        &dir.join("settings/fp-lib-table"),
        &table(&[
            first,
            lib_row("Second", &format!("{}/Second.pretty", dir.display())),
        ]),
    );
    assert_eq!(found(&libraries), ["First:R_0603", "Second:C_0603"]);
}

#[test]
fn a_search_during_a_preload_waits_for_it_instead_of_reading_again() {
    let dir = scratch("preload");
    for i in 0..200 {
        write(
            &dir.join(format!("Big.pretty/FP_{i:03}.kicad_mod")),
            &footprint(&format!("FP_{i:03}"), "one of many"),
        );
    }
    write(
        &dir.join("settings/fp-lib-table"),
        &table(&[lib_row("Big", &format!("{}/Big.pretty", dir.display()))]),
    );
    let libraries = libraries_in(&dir);
    let background = libraries.clone();
    let preload = std::thread::spawn(move || background.preload(None));
    let rows = libraries.rows(None, &BTreeMap::new());
    let catalog = libraries.catalog(&rows);
    preload.join().unwrap();
    assert_eq!(catalog.entries.len(), 200);
    assert_eq!(libraries.folder_reads(), 1);
}
