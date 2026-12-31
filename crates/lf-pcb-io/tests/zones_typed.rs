// Ported from KiCad: qa/tests/pcbnew/test_zone.cpp (SingleLayer, MultipleLayers, RescuedLayers), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (formatRuleArea) @ 97647cd
// Deliberate differences: the KiCad tests build a ZONE and ask it; these start from the file text of the demo boards, check the typed zones of the board model, and save and load through the reader and writer.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{BoardChild, BoardItem, Kiid, PcbLayerId};
use lf_pcb_io::{read_board, write_board};

mod common;
use common::without_dimension_text_at;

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

fn demo_boards() -> Vec<PathBuf> {
    let mut boards = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos"),
        &mut boards,
    );
    boards.sort();
    boards
}

/// Boards with a footprint dimension whose text position `Update` doesn't work out again (an
/// aligned dimension in manual text mode, or a radial one). KiCad writes a dimension's text
/// in the board frame and reads it back as the library frame, so such a text moves on every
/// save and load, here as in KiCad.
const MOVING_DIMENSION_TEXT: [&str; 2] = [
    "jetson-agx-thor-baseboard.kicad_pcb",
    "RoyalBlue54L-NFC-Antenna.kicad_pcb",
];

/// Zones are typed on every demo board, on the board and in footprints: none is a raw node,
/// nothing is raw inside one, the count matches the file, and a teardrop has no UUID.
#[test]
fn zones_typed() {
    let boards = demo_boards();
    assert!(!boards.is_empty(), "no demo boards found");
    let (mut on_board, mut in_footprints, mut teardrops) = (0, 0, 0);
    let mut refused = Vec::new();
    for path in &boards {
        let text = std::fs::read_to_string(path).unwrap();
        let board = read_board(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let name = path.display();
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                assert_ne!(node.head(), Some("zone"), "{name}: a zone is still raw");
            }
        }
        let (mut board_zones, mut footprint_zones) = (0, 0);
        for (_, item) in board.items() {
            match item {
                BoardItem::Zone(zone) => {
                    assert_eq!(zone.raw_node_count(), 0, "{name}");
                    assert!(zone.num_corners() > 0, "{name}: a zone with no corners");
                    if zone.is_teardrop_area() {
                        teardrops += 1;
                    }
                }
                BoardItem::Footprint(fp) => {
                    assert!(
                        fp.raw.iter().all(|(_, n)| n.head() != Some("zone")),
                        "{name}: a footprint keeps a zone raw"
                    );
                    footprint_zones += fp.zones.len();
                    for id in &fp.zones {
                        assert!(
                            matches!(board.item(id), Some(BoardItem::Zone(_))),
                            "{name}: a footprint zone is not in the arena"
                        );
                    }
                }
                _ => {}
            }
        }
        for child in &board.children {
            if let BoardChild::Item(id) = child
                && matches!(board.item(id), Some(BoardItem::Zone(_)))
            {
                board_zones += 1;
            }
        }
        // The file's zone count, at any indent: a few demo boards have zones at column 0.
        // Zones with no outline are dropped on reading, so none may be missing here.
        let in_file = text.lines().filter(|l| l.trim() == "(zone").count();
        assert_eq!(board_zones + footprint_zones, in_file, "{name}: zones");
        on_board += board_zones;
        in_footprints += footprint_zones;

        // A save and a load give the same zones back. An old board with other raw families
        // is refused by the writer, as the format would lose them.
        let saved = match write_board(&board) {
            Ok(saved) => saved,
            Err(e) => {
                refused.push(format!("{name}: {e}"));
                continue;
            }
        };
        let again = read_board(&saved).unwrap_or_else(|e| panic!("{name}: {e}"));
        let second = write_board(&again).unwrap();
        // Except where KiCad moves a dimension's text on every load.
        if MOVING_DIMENSION_TEXT
            .iter()
            .any(|n| name.to_string().ends_with(n))
        {
            assert_eq!(
                without_dimension_text_at(&second),
                without_dimension_text_at(&saved),
                "{name}: second save"
            );
        } else {
            assert_eq!(second, saved, "{name}: second save");
        }
        // A teardrop zone is saved with no UUID, whatever the file it came from had.
        let mut in_teardrop_zone = false;
        for line in saved.lines() {
            if line == "\t(zone" {
                in_teardrop_zone = false;
            } else if line.starts_with("\t\t(attr") && line.contains("teardrop") {
                in_teardrop_zone = true;
            } else if in_teardrop_zone {
                assert!(
                    !line.starts_with("\t\t(uuid"),
                    "{name}: a teardrop has a UUID"
                );
            }
        }
    }
    assert!(on_board > 0, "no board zone in the demos");
    println!("{on_board} board zones, {in_footprints} footprint zones, {teardrops} teardrops");
    // A refused board gets no save and load check, so none may be refused.
    assert!(
        refused.is_empty(),
        "{} of {} board(s) refused by the writer, so not saved and loaded:\n{}",
        refused.len(),
        boards.len(),
        refused.join("\n")
    );
}

/// `ZONE_TEST_FIXTURE` cases `SingleLayer`, `MultipleLayers` and `RescuedLayers`, through the
/// file text of a zone.
#[test]
fn zone_layers_read_as_in_kicad() {
    let zone = |layers: &str| {
        let text = format!(
            "(kicad_pcb (version 20260616) (generator \"pcbnew\") (generator_version \"10.0\")\n\
             (zone (net 0) (net_name \"\") {layers} (hatch edge 0.5)\n\
             (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1)))))"
        );
        let board = read_board(&text).unwrap();
        board
            .items()
            .find_map(|(_, i)| match i {
                BoardItem::Zone(z) => Some((**z).clone()),
                _ => None,
            })
            .expect("a zone")
    };
    let single = zone("(layer \"F.Cu\")");
    assert_eq!(single.layer(), PcbLayerId::from_name("F.Cu").unwrap());
    assert_eq!(single.first_layer(), single.layer());
    assert!(single.is_on_copper_layer());

    let multi = zone("(layers \"F&B.Cu\")");
    assert_eq!(multi.layer(), PcbLayerId::UNDEFINED);
    assert_eq!(multi.first_layer(), PcbLayerId::from_name("F.Cu").unwrap());
    assert!(multi.is_on_copper_layer());
}

/// A keepout zone comes back from a save as it went in, once KiCad's own rules for a rule
/// area (`formatRuleArea`: no net and none of a copper zone's settings) are applied, and the
/// save is stable.
#[test]
fn zones_round_trip_through_the_writer() {
    let text = "(kicad_pcb\n\t(version 20261031)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.99\")\n\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t)\n\t(setup\n\t\t(pad_to_mask_clearance 0)\n\t\t(allow_soldermask_bridges_in_footprints no)\n\t\t(tenting front back)\n\t\t(pcbplotparams\n\t\t\t(layerselection 0x00000000_00000000_55555555_5755f5ff)\n\t\t)\n\t)\n\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"11111111-1111-1111-1111-111111111111\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0.5)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(filled_areas_thickness no)\n\t\t(keepout\n\t\t\t(tracks not_allowed)\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints allowed)\n\t\t)\n\t\t(placement\n\t\t\t(enabled no)\n\t\t\t(sheetname \"\")\n\t\t)\n\t\t(fill\n\t\t\t(thermal_gap 0.5)\n\t\t\t(thermal_bridge_width 0.5)\n\t\t)\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)\n\t\t\t)\n\t\t)\n\t)\n\t(embedded_fonts no)\n)\n";
    let board = read_board(text).unwrap();
    let saved = write_board(&board).unwrap();
    let block = |t: &str| -> String {
        let start = t.find("\t(zone\n").unwrap();
        let end = start + t[start..].find("\n\t)\n").unwrap() + 4;
        t[start..end].to_string()
    };
    // KiCad leaves a rule area's net, pad connection, minimum thickness and fill out, whatever
    // the file had; the keepout and the outline come back as they went in.
    let zone = block(&saved);
    assert!(!zone.contains("(net"));
    assert!(!zone.contains("(connect_pads"));
    assert!(!zone.contains("(min_thickness"));
    assert!(!zone.contains("(fill"));
    assert!(zone.contains("\t\t\t(tracks not_allowed)\n\t\t\t(vias allowed)\n"));
    assert!(zone.contains("(xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)"));
    // The save is stable.
    assert_eq!(write_board(&read_board(&saved).unwrap()).unwrap(), saved);
}

/// `parseZONE`: a teardrop zone the file gives no UUID gets `KIID::FromName` of its first
/// layer and outline vertices, incremented past any taken by an earlier teardrop; one with a
/// UUID keeps it. Reading the same file again gives the same IDs.
#[test]
fn teardrop_zones_without_a_uuid_get_kicads_name_based_one() {
    let teardrop = |uuid: &str| {
        format!(
            "(zone (net 0) (net_name \"\") (layer \"F.Cu\") {uuid} (hatch edge 0.5)\n\
             (attr (teardrop (type padvia)))\n\
             (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))\n"
        )
    };
    let text = format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n{}{}{})",
        teardrop(""),
        teardrop(""),
        teardrop("(uuid \"11111111-1111-1111-1111-111111111111\")"),
    );
    let ids = |text: &str| -> Vec<Kiid> {
        let board = read_board(text).unwrap();
        board
            .children
            .iter()
            .filter_map(|c| match c {
                BoardChild::Item(id) => match board.item(id) {
                    Some(BoardItem::Zone(zone)) => {
                        assert_eq!(zone.uuid, Some(*id));
                        Some(*id)
                    }
                    _ => None,
                },
                BoardChild::Raw(_) => None,
            })
            .collect()
    };
    let first = Kiid::from_name("teardrop:F.Cu;0,0;1000000,0;1000000,1000000");
    let mut second = first;
    second.increment();
    let read = ids(&text);
    assert_eq!(
        read,
        vec![
            first,
            second,
            Kiid::parse("11111111-1111-1111-1111-111111111111").unwrap()
        ]
    );
    assert_eq!(ids(&text), read);
}
