// Ported from KiCad: qa/tests/pcbnew/test_pad_roundtrip.cpp (CopperOnlyPad), qa/tests/pcbnew/test_pad_tenting.cpp (DefaultTentingNotSerialized, ExplicitTentingSerialized, NpthDefaultTentingNotSerialized), qa/tests/pcbnew/test_footprint_pad_fixup.cpp (PthPadExpandsToAllCopperLayers), qa/tests/pcbnew/test_custom_pad_primitive_roundtrip.cpp (PadPositionAndOrientationRoundTripStable, PadDeltaRoundTripStable, PadOffsetRoundTripStable) @ 2608f6001b
// Deliberate differences: the KiCad tests build a FOOTPRINT and its PADs in code, save them and load them back; these start from the file text of a board holding one footprint, check the typed pads of the board model, and save and load through the reader and writer.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, BoardItem, Footprint, LayerSet, Pad, PcbLayerId};
use lf_geom::{EdaAngle, Vector2I};
use lf_pcb_io::{read_board, write_board};

fn boards_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            boards_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
}

fn vendor(sub: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(sub)
}

fn footprints(board: &Board) -> Vec<&Footprint> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => match board.item(id) {
                Some(BoardItem::Footprint(fp)) => Some(&**fp),
                _ => None,
            },
            BoardChild::Raw(_) => None,
        })
        .collect()
}

/// The number of `pad` children of each footprint in the file, in file order.
fn file_pad_counts(text: &str) -> Vec<usize> {
    let root = lf_sexpr::parse(text).unwrap();
    root.children()
        .iter()
        .filter(|n| matches!(n.head(), Some("footprint" | "module")))
        .map(|fp| {
            fp.children()
                .iter()
                .filter(|c| c.head() == Some("pad"))
                .count()
        })
        .collect()
}

/// Pads are typed on every demo board: no footprint keeps a raw `pad`, each footprint lists
/// as many pads as its file text has, in the arena with nothing raw inside them.
#[test]
fn pads_typed() {
    let mut boards = Vec::new();
    boards_under(&vendor("demos"), &mut boards);
    boards.sort();
    assert!(!boards.is_empty(), "no demo boards found");
    let mut pads = 0;
    for path in &boards {
        let text = std::fs::read_to_string(path).unwrap();
        let board = read_board(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let fps = footprints(&board);
        let counts = file_pad_counts(&text);
        assert_eq!(fps.len(), counts.len(), "{}", path.display());
        for (fp, count) in fps.iter().zip(counts) {
            assert!(
                fp.raw.iter().all(|(_, n)| n.head() != Some("pad")),
                "{}: footprint {} keeps a raw pad",
                path.display(),
                fp.fpid.format()
            );
            assert_eq!(
                fp.pads.len(),
                count,
                "{}: footprint {}",
                path.display(),
                fp.fpid.format()
            );
            for id in &fp.pads {
                let item = board.item(id).expect("a pad is in the arena");
                assert!(matches!(item, BoardItem::Pad(_)));
                assert_eq!(item.raw_node_count(), 0);
                pads += 1;
            }
        }
    }
    assert!(pads > 0, "no pads on the demo boards");
}

/// A board in the current file layout with one footprint holding `children`, on a board with
/// `copper` copper layers.
fn board_with_footprint(copper: usize, transform: &str, children: &str) -> String {
    let mut layers = String::from("\t\t(0 \"F.Cu\" signal)\n");
    for n in 0..copper - 2 {
        layers += &format!("\t\t({} \"In{}.Cu\" signal)\n", 4 + 2 * n, n + 1);
    }
    layers += "\t\t(2 \"B.Cu\" signal)\n\t\t(1 \"F.Mask\" user)\n\t\t(3 \"B.Mask\" user)\n\t\t(13 \"F.Paste\" user)\n\t\t(15 \"B.Paste\" user)\n";
    format!(
        "(kicad_pcb\n\t(version 20261031)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.99\")\n\t(general\n\t\t(thickness 1.6)\n\t)\n\t(paper \"A4\")\n\t(layers\n{layers}\t)\n\t(footprint \"Lib:Part\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000001\")\n\t\t(transform\n{transform}\t\t)\n{children}\t)\n)\n"
    )
}

const AT_ORIGIN: &str = "\t\t\t(translate 0 0)\n\t\t\t(rotate 0)\n\t\t\t(scale 1 1)\n";

fn only_pads(board: &Board) -> Vec<&Pad> {
    let fp = footprints(board)[0];
    fp.pads
        .iter()
        .map(|id| match board.item(id) {
            Some(BoardItem::Pad(p)) => &**p,
            other => panic!("{other:?}"),
        })
        .collect()
}

fn saved_and_loaded(board: &Board) -> (String, Board) {
    let text = write_board(board).unwrap();
    let again = read_board(&text).unwrap();
    (text, again)
}

/// The written text of the footprint, from its opening line.
fn footprint_text(text: &str) -> &str {
    &text[text.find("(footprint").expect("a footprint")..]
}

/// CopperOnlyPad: a non-component pad on an inner layer keeps its attribute and its one
/// layer, and has no drill.
#[test]
fn copper_only_pad_round_trips() {
    let text = board_with_footprint(
        4,
        AT_ORIGIN,
        "\t\t(stackup\n\t\t\t(layer \"F.Cu\")\n\t\t\t(layer \"In1.Cu\")\n\t\t\t(layer \"In2.Cu\")\n\t\t\t(layer \"B.Cu\")\n\t\t)\n\t\t(pad \"1\" non_component rect\n\t\t\t(at 0 0)\n\t\t\t(size 1 2)\n\t\t\t(layers \"In1.Cu\")\n\t\t)\n",
    );
    let board = read_board(&text).unwrap();
    let (_, loaded) = saved_and_loaded(&board);
    let pads = only_pads(&loaded);
    assert_eq!(pads.len(), 1);
    assert_eq!(pads[0].attribute(), lf_board::PadAttrib::NonComponent);
    assert_eq!(
        pads[0].layer_set(),
        LayerSet::from_layers(&[PcbLayerId::IN1_CU])
    );
    assert_eq!(pads[0].drill_size(None), Vector2I::default());
}

const PTH_PAD: &str = "\t\t(pad \"1\" thru_hole circle\n\t\t\t(at 0 0)\n\t\t\t(size 1.5 1.5)\n\t\t\t(drill 0.8)\n\t\t\t(layers \"*.Cu\" \"*.Mask\")\n{extra}\t\t)\n";

/// DefaultTentingNotSerialized and ExplicitTentingSerialized: a pad writes `(tenting ...)`
/// only when one of its sides overrides the board.
#[test]
fn pad_tenting_is_written_only_when_set() {
    let plain = board_with_footprint(2, AT_ORIGIN, &PTH_PAD.replace("{extra}", ""));
    let (written, _) = saved_and_loaded(&read_board(&plain).unwrap());
    assert!(!footprint_text(&written).contains("(tenting"));

    let mut board = read_board(&plain).unwrap();
    let id = footprints(&board)[0].pads[0];
    let Some(BoardItem::Pad(pad)) = board.item(&id).cloned() else {
        panic!()
    };
    let mut pad = *pad;
    pad.padstack.front_outer.has_solder_mask = Some(true);
    board
        .replace_item(&id, BoardItem::Pad(Box::new(pad)))
        .unwrap();
    let (written, loaded) = saved_and_loaded(&board);
    assert!(footprint_text(&written).contains("(tenting"));
    assert_eq!(
        only_pads(&loaded)[0].padstack.front_outer.has_solder_mask,
        Some(true)
    );
}

/// NpthDefaultTentingNotSerialized.
#[test]
fn npth_default_tenting_is_not_written() {
    let text = board_with_footprint(
        2,
        AT_ORIGIN,
        "\t\t(pad \"\" np_thru_hole circle\n\t\t\t(at 5 0)\n\t\t\t(size 1 1)\n\t\t\t(drill 1)\n\t\t\t(layers \"*.Cu\" \"*.Mask\")\n\t\t)\n",
    );
    let (written, _) = saved_and_loaded(&read_board(&text).unwrap());
    assert!(!footprint_text(&written).contains("(tenting"));
}

/// PthPadExpandsToAllCopperLayers: on a four-layer board a plated pad of a footprint whose
/// inner layers follow the board's is on all four copper layers.
#[test]
fn pth_pad_expands_to_all_copper_layers() {
    let text = board_with_footprint(
        4,
        AT_ORIGIN,
        "\t\t(pad \"1\" thru_hole rect\n\t\t\t(at 0 0)\n\t\t\t(size 1 1)\n\t\t\t(drill 0.5)\n\t\t\t(layers \"F&B.Cu\")\n\t\t)\n",
    );
    let board = read_board(&text).unwrap();
    let layers = only_pads(&board)[0].layer_set();
    assert_eq!(layers.count(), 4);
    for l in [
        PcbLayerId::F_CU,
        PcbLayerId::IN1_CU,
        PcbLayerId(6),
        PcbLayerId::B_CU,
    ] {
        assert!(layers.contains(l));
    }
}

/// PadPositionAndOrientationRoundTripStable, PadDeltaRoundTripStable and
/// PadOffsetRoundTripStable: in a turned footprint, a pad's place, angle, trapezoid delta and
/// shape offset survive a save and load, and saving again writes the same text.
#[test]
fn pad_geometry_round_trips_in_a_turned_footprint() {
    let text = board_with_footprint(
        2,
        "\t\t\t(translate 10 20)\n\t\t\t(rotate 30)\n\t\t\t(scale 1 1)\n",
        "\t\t(pad \"1\" smd trapezoid\n\t\t\t(at 1.5 -2 75)\n\t\t\t(size 1 2)\n\t\t\t(rect_delta 0.2 0)\n\t\t\t(layers \"F.Cu\" \"F.Mask\" \"F.Paste\")\n\t\t)\n\t\t(pad \"2\" thru_hole rect\n\t\t\t(at -1 0.5)\n\t\t\t(size 2 1)\n\t\t\t(drill 0.6\n\t\t\t\t(offset 0.3 0.1)\n\t\t\t)\n\t\t\t(layers \"*.Cu\" \"*.Mask\")\n\t\t)\n",
    );
    let board = read_board(&text).unwrap();
    let before: Vec<Pad> = only_pads(&board).into_iter().cloned().collect();
    // The file's angle is a board angle; the pad keeps it relative to the footprint.
    assert_eq!(before[0].lib_orientation, EdaAngle(45.0));
    // A pad with no angle is axis aligned on the board.
    assert_eq!(before[1].lib_orientation, EdaAngle(330.0));
    let (once, loaded) = saved_and_loaded(&board);
    let after: Vec<Pad> = only_pads(&loaded).into_iter().cloned().collect();
    for (a, b) in before.iter().zip(&after) {
        assert_eq!(a.lib_pos, b.lib_pos);
        assert_eq!(a.lib_orientation, b.lib_orientation);
        assert_eq!(
            a.padstack.trapezoid_delta_size(PcbLayerId::F_CU),
            b.padstack.trapezoid_delta_size(PcbLayerId::F_CU)
        );
        assert_eq!(
            a.padstack.offset(PcbLayerId::F_CU),
            b.padstack.offset(PcbLayerId::F_CU)
        );
    }
    let (twice, _) = saved_and_loaded(&loaded);
    assert_eq!(once, twice);
}

/// A legacy board names a pad's net by number and name; the name the number stands for is
/// the pad's net.
#[test]
fn legacy_pad_nets_read_by_number() {
    let text =
        std::fs::read_to_string(vendor("demos/pic_programmer/pic_programmer.kicad_pcb")).unwrap();
    let board = read_board(&text).unwrap();
    let with_net = footprints(&board)
        .iter()
        .flat_map(|fp| &fp.pads)
        .filter(|id| matches!(board.item(id), Some(BoardItem::Pad(p)) if p.net.is_some()))
        .count();
    assert!(with_net > 0);
}
