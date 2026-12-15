// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const BOARD* )) @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `format( const BOARD* )` always prints `(embedded_fonts yes|no)`.

use lf_pcb_io::{read_board, write_board};

fn written(fonts: &str) -> String {
    let text = format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\") {fonts})"
    );
    write_board(&read_board(&text).unwrap()).unwrap()
}

#[test]
fn a_board_without_the_node_gets_no() {
    let out = written("");
    assert_eq!(out.matches("(embedded_fonts").count(), 1);
    assert!(out.contains("\t(embedded_fonts no)\n"));
}

#[test]
fn a_board_with_the_node_keeps_it_once() {
    let out = written("(embedded_fonts yes)");
    assert_eq!(out.matches("(embedded_fonts").count(), 1);
    assert!(out.contains("\t(embedded_fonts yes)\n"));
}
