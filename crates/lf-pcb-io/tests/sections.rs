// Ported from KiCad: none (tests of the typed board-level sections)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_board::PcbLayerId;
use lf_pcb_io::{read_board, write_board};

fn board(body: &str) -> String {
    format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")\n{body}\n)\n"
    )
}

fn roundtrip(body: &str) -> String {
    write_board(&read_board(&board(body)).unwrap()).unwrap()
}

#[test]
fn title_block_and_paper_round_trip() {
    let out = roundtrip(
        "(paper \"A3\" portrait)\n(title_block (title \"T\") (date \"2026-01-01\") (rev \"B\") (company \"C\") (comment 1 \"one\") (comment 9 \"nine\"))",
    );
    assert!(out.contains("\t(paper \"A3\" portrait)\n"), "{out}");
    assert!(
        out.contains("\t(title_block\n\t\t(title \"T\")\n\t\t(date \"2026-01-01\")\n\t\t(rev \"B\")\n\t\t(company \"C\")\n\t\t(comment 1 \"one\")\n\t\t(comment 9 \"nine\")\n\t)\n"),
        "{out}"
    );
}

#[test]
fn user_page_size_is_written_in_millimetres() {
    let out = roundtrip("(paper \"User\" 200 150.5)");
    assert!(out.contains("\t(paper \"User\" 200 150.5)\n"), "{out}");
}

#[test]
fn an_odd_copper_count_is_refused() {
    let err = read_board(&board(
        "(layers (0 \"F.Cu\" signal) (4 \"Power\" power) (2 \"B.Cu\" signal) (39 \"User.1\" user))",
    ))
    .unwrap_err();
    assert!(err.to_string().contains("not a valid layer count"), "{err}");
}

#[test]
fn inner_copper_layers_take_the_standard_names_and_keep_their_types() {
    let b = read_board(&board(
        "(layers (0 \"F.Cu\" signal) (4 \"Power\" power) (6 \"Gnd\" mixed) (2 \"B.Cu\" signal) (39 \"User.1\" user))",
    ))
    .unwrap();
    assert_eq!(b.layers.copper_layer_count(), 4);
    assert!(b.layers.is_enabled(PcbLayerId::F_CU));
    assert!(b.layers.is_enabled(PcbLayerId::B_CU));
    let out = write_board(&b).unwrap();
    assert!(
        out.contains("\t\t(4 \"In1.Cu\" power)\n\t\t(6 \"In2.Cu\" mixed)\n"),
        "{out}"
    );
}

#[test]
fn user_layer_names_survive() {
    let out = roundtrip(
        "(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (39 \"User.1\" user \"Notes\") (41 \"User.2\" user))",
    );
    assert!(
        out.contains("\t\t(39 \"User.1\" user \"Notes\")\n"),
        "{out}"
    );
    assert!(out.contains("\t\t(41 \"User.2\" user)\n"), "{out}");
}

#[test]
fn properties_and_variants_round_trip() {
    let out = roundtrip(
        "(property \"Version\" \"1.2\")\n(property \"Author\" \"Me\")\n(variants (variant (name \"Lite\") (description \"No radio\")))",
    );
    assert!(
        out.contains("\t(property \"Author\" \"Me\")\n\t(property \"Version\" \"1.2\")\n"),
        "{out}"
    );
    assert!(out.contains("(variant\n\t\t\t(name \"Lite\")"), "{out}");
}

#[test]
fn legacy_net_and_net_class_sections_are_dropped_on_write() {
    let b = read_board(&board(
        "(net 0 \"\")\n(net 1 \"GND\")\n(net_class \"Default\" \"desc\" (clearance 0.2) (add_net \"GND\"))",
    ))
    .unwrap();
    assert!(b.nets.iter().any(|n| n.name == "GND"));
    let out = write_board(&b).unwrap();
    assert!(!out.contains("(net "), "{out}");
    assert!(!out.contains("net_class"), "{out}");
}

#[test]
fn setup_values_round_trip_and_defaults_fill_in() {
    let out = roundtrip(
        "(setup (pad_to_mask_clearance 0.05) (solder_mask_min_width 0.1) (aux_axis_origin 10 20) (grid_origin 1 2) (tenting (front no) (back yes)))",
    );
    assert!(
        out.contains("\t\t(pad_to_mask_clearance 0.05)\n\t\t(solder_mask_min_width 0.1)\n"),
        "{out}"
    );
    assert!(out.contains("(aux_axis_origin 10 20)"), "{out}");
    assert!(out.contains("(grid_origin 1 2)"), "{out}");
    assert!(
        out.contains("(tenting\n\t\t\t(front no)\n\t\t\t(back yes)\n\t\t)"),
        "{out}"
    );
}

#[test]
fn net_chains_are_written_sorted_by_value_order() {
    let out = roundtrip(
        "(net 0 \"\")\n(net 1 \"A\")\n(net 2 \"B\")\n(net_chains (net_chain (name \"C10\") (members (net \"A\"))) (net_chain (name \"C2\") (members (net \"B\"))))",
    );
    let c2 = out.find("\"C2\"").expect(&out);
    let c10 = out.find("\"C10\"").expect(&out);
    assert!(c2 < c10, "{out}");
}
