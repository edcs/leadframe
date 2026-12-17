// Ported from KiCad: none (boards for Leadframe's connectivity tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Small boards from short S-expressions. Every item is given a number, which makes its ID.
//! Lengths are in millimetres.

#![allow(dead_code)]

use lf_board::{Board, ItemId, Kiid};

fn uuid(n: u32) -> String {
    format!("(uuid \"00000000-0000-4000-8000-{n:012}\")")
}

/// The ID of the item numbered `n`.
pub fn id(n: u32) -> ItemId {
    Kiid::parse(&format!("00000000-0000-4000-8000-{n:012}")).expect("a UUID")
}

/// A board with four copper layers that holds `items` in order.
pub fn board(items: &[String]) -> Board {
    board_with(
        "(5 \"F.SilkS\" user) (1 \"F.Mask\" user) (3 \"B.Mask\" user)",
        "",
        items,
    )
}

/// [`board`] with the solder mask `expansion` and no vias tented.
pub fn mask_board(expansion: f64, items: &[String]) -> Board {
    let setup =
        format!("(setup (pad_to_mask_clearance {expansion}) (tenting (front no) (back no)))");
    board_with("(1 \"F.Mask\" user) (3 \"B.Mask\" user)", &setup, items)
}

/// A board with four copper layers, Edge.Cuts and the layers `more`.
pub fn board_with(more: &str, setup: &str, items: &[String]) -> Board {
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")
         (general (thickness 1.6)) (paper \"A4\")
         (layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal)
                 (2 \"B.Cu\" signal) {more} (25 \"Edge.Cuts\" user))
         {setup} {})",
        items.join("\n")
    );
    lf_pcb_io::read_board(&text).expect("the board reads")
}

/// A board from `vendor/kicad`.
pub fn vendor(path: &str) -> Board {
    let path = format!("{}/../../vendor/kicad/{path}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).expect("the board is in vendor/kicad");
    lf_pcb_io::read_board(&text).expect("the board reads")
}

fn net(name: &str) -> String {
    if name.is_empty() {
        String::new()
    } else {
        format!("(net \"{name}\")")
    }
}

/// A track 0.2 mm wide.
pub fn track(n: u32, from: (f64, f64), to: (f64, f64), layer: &str, on: &str) -> String {
    format!(
        "(segment (start {} {}) (end {} {}) (width 0.2) (layer \"{layer}\") {} {})",
        from.0,
        from.1,
        to.0,
        to.1,
        net(on),
        uuid(n)
    )
}

/// A through via, 0.6 mm over a 0.3 mm hole. `more` goes inside it.
pub fn via(n: u32, at: (f64, f64), on: &str, more: &str) -> String {
    format!(
        "(via (at {} {}) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") {more} {} {})",
        at.0,
        at.1,
        net(on),
        uuid(n)
    )
}

/// A footprint at `at` that holds `pads`, or anything else a footprint holds.
pub fn footprint(n: u32, at: (f64, f64), pads: &[String]) -> String {
    format!(
        "(footprint \"lib:part\" (layer \"F.Cu\") {} (at {} {}) {})",
        uuid(n),
        at.0,
        at.1,
        pads.join("\n")
    )
}

/// A 1 mm square SMD pad on the front.
pub fn smd(n: u32, number: &str, at: (f64, f64), on: &str) -> String {
    pad(
        n,
        number,
        "smd rect",
        at,
        "(size 1 1) (layers \"F.Cu\")",
        on,
    )
}

pub fn pad(n: u32, number: &str, kind: &str, at: (f64, f64), body: &str, on: &str) -> String {
    format!(
        "(pad \"{number}\" {kind} (at {} {}) {body} {} {})",
        at.0,
        at.1,
        net(on),
        uuid(n)
    )
}

/// A zone whose fill on `layer` is `islands`. `more` goes inside it.
pub fn zone(n: u32, layer: &str, on: &str, islands: &[&[(f64, f64)]], more: &str) -> String {
    let points = |pts: &[(f64, f64)]| {
        pts.iter()
            .map(|p| format!("(xy {} {})", p.0, p.1))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let fills: String = islands
        .iter()
        .map(|i| format!("(filled_polygon (layer \"{layer}\") (pts {}))", points(i)))
        .collect();
    format!(
        "(zone {} (layer \"{layer}\") {} (hatch edge 0.5) {more} (connect_pads (clearance 0.5))
          (min_thickness 0.25) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
          (polygon (pts {})) {fills})",
        net(on),
        uuid(n),
        points(&square(-100.0, -100.0, 200.0)),
    )
}

/// A square's corners.
pub fn square(x: f64, y: f64, side: f64) -> [(f64, f64); 4] {
    [(x, y), (x + side, y), (x + side, y + side), (x, y + side)]
}

/// A line on `layer`, drawn 0.2 mm wide.
pub fn line(n: u32, from: (f64, f64), to: (f64, f64), layer: &str, on: &str) -> String {
    format!(
        "(gr_line (start {} {}) (end {} {}) (stroke (width 0.2) (type solid)) (layer \"{layer}\") {} {})",
        from.0,
        from.1,
        to.0,
        to.1,
        net(on),
        uuid(n)
    )
}
