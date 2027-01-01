// Ported from KiCad: none (Leadframe's check that a replica gets the server's keys)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeSet;
use std::path::Path;

use lf_board::{Board, BoardChild, BoardItem, ItemId};
use lf_pcb_io::{
    FootprintTexts, item_from_sexpr_in, item_to_sexpr_transport, read_board, write_board,
    write_board_header_transport, write_board_transport,
};

/// A demo board with every `(uuid ...)` taken out, as an older file has it.
fn legacy_board() -> Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let text = std::fs::read_to_string(path).unwrap();
    let stripped: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("(uuid \""))
        .map(|l| format!("{l}\n"))
        .collect();
    read_board(&stripped).unwrap()
}

fn keys(board: &Board) -> BTreeSet<ItemId> {
    board.items().map(|(id, _)| *id).collect()
}

fn footprints(board: &Board) -> Vec<ItemId> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_saved_legacy_board_gets_no_invented_uuids() {
    let board = legacy_board();
    assert!(board.items().count() > 100);
    let saved = write_board(&board).unwrap();
    assert!(!saved.contains("(uuid"), "the writer made up a UUID");
}

#[test]
fn the_snapshot_gives_the_replica_the_servers_keys() {
    let server = legacy_board();
    let replica = read_board(&write_board_transport(&server).unwrap()).unwrap();
    assert_eq!(keys(&server), keys(&replica));
}

#[test]
fn a_replaced_footprint_keeps_its_keys_on_both_sides() {
    let server = legacy_board();
    let mut replica = read_board(&write_board_transport(&server).unwrap()).unwrap();
    let id = footprints(&server)
        .into_iter()
        .find(|id| match server.item(id) {
            Some(BoardItem::Footprint(fp)) => fp.pads.len() >= 2,
            _ => false,
        })
        .unwrap();
    let count = replica.items().count();
    for _ in 0..2 {
        let text = item_to_sexpr_transport(&server, &id).unwrap();
        let tree = item_from_sexpr_in(&replica, &text).unwrap();
        assert_eq!(tree.id(), id);
        assert_eq!(
            tree.ids().into_iter().collect::<BTreeSet<_>>(),
            std::iter::once(id)
                .chain(match server.item(&id) {
                    Some(item) => Board::referenced_ids(item),
                    None => vec![],
                })
                .collect::<BTreeSet<_>>()
        );
        tree.insert_into(&mut replica, Some(&id)).unwrap();
        assert_eq!(replica.items().count(), count);
        assert_eq!(keys(&server), keys(&replica));
    }
}

#[test]
fn transport_text_for_a_board_with_uuids_keeps_them() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb");
    let server = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let replica = read_board(&write_board_transport(&server).unwrap()).unwrap();
    assert_eq!(keys(&server), keys(&replica));
}

/// What decides the order of a board's items: the top-level children, each footprint's
/// children by kind, and each group's members.
fn order(board: &Board) -> Vec<String> {
    let mut out = Vec::new();
    for child in &board.children {
        match child {
            BoardChild::Raw(node) => out.push(format!("raw {}", lf_sexpr::to_kicad_text(node))),
            BoardChild::Item(id) => {
                out.push(format!("item {id}"));
                out.extend(children_order(board, id));
            }
        }
    }
    out
}

fn children_order(board: &Board, id: &ItemId) -> Vec<String> {
    let list = |kind: &str, ids: &[ItemId]| format!("{id} {kind} {ids:?}");
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => vec![
            list("fields", &fp.fields),
            list("drawings", &fp.drawings),
            list("pads", &fp.pads),
            list("zones", &fp.zones),
            list("points", &fp.points),
            list("groups", &fp.groups),
            list("constraints", &fp.constraints),
        ],
        Some(BoardItem::Group(group)) => vec![list("members", &group.members)],
        _ => Vec::new(),
    }
}

#[track_caller]
fn assert_same_order(a: &[String], b: &[String], what: &str) {
    if let Some(at) = (0..a.len().max(b.len())).find(|i| a.get(*i) != b.get(*i)) {
        panic!(
            "{what}: the order differs at {at}: {:?} against {:?}",
            a.get(at),
            b.get(at)
        );
    }
}

/// The board with every list the writer sorts turned round, as edits can leave it. A footprint's
/// fields aren't sorted, and a reader puts the mandatory ones first, as KiCad does.
fn turned_round(board: &Board) -> Board {
    let mut board = board.clone();
    board.children.reverse();
    let ids: Vec<ItemId> = board.items().map(|(id, _)| *id).collect();
    for id in ids {
        match board.item_mut(&id) {
            Some(BoardItem::Footprint(fp)) => {
                for list in [
                    &mut fp.drawings,
                    &mut fp.pads,
                    &mut fp.zones,
                    &mut fp.points,
                    &mut fp.groups,
                    &mut fp.constraints,
                ] {
                    list.reverse();
                }
            }
            Some(BoardItem::Group(group)) => group.members.reverse(),
            _ => {}
        }
    }
    board
}

#[test]
fn transport_text_keeps_the_boards_order() {
    for path in [
        "demos/pic_programmer/pic_programmer.kicad_pcb",
        "qa/data/pcbnew/issue24312/issue24312.kicad_pcb",
        // A group on the board, and one in a footprint.
        "qa/data/pcbnew/issue26111.kicad_pcb",
        "qa/data/pcbnew/issue24192/issue24192.kicad_pcb",
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad")
            .join(path);
        let file = read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let saved = write_board(&file).unwrap();
        let server = turned_round(&file);
        assert_ne!(
            order(&server),
            order(&file),
            "{path:?}: nothing was turned round"
        );

        let replica = read_board(&write_board_transport(&server).unwrap()).unwrap();
        assert_same_order(
            &order(&replica),
            &order(&server),
            &format!("{path:?}: the snapshot"),
        );

        // A change set's footprint keeps the order of its children too.
        let mut replica = replica;
        for id in footprints(&server) {
            let text = item_to_sexpr_transport(&server, &id).unwrap();
            let tree = item_from_sexpr_in(&replica, &text).unwrap();
            tree.insert_into(&mut replica, Some(&id)).unwrap();
            assert_same_order(
                &children_order(&replica, &id),
                &children_order(&server, &id),
                &format!("{path:?}: footprint {id}"),
            );
        }

        // Saving still sorts, after a transport write as before it.
        assert_eq!(
            write_board(&server).unwrap(),
            saved,
            "{path:?}: the saved text"
        );
    }
}

/// What decides a pad's or a via's copper, as the board holds it.
fn copper_of(board: &Board) -> Vec<String> {
    let overrides = |get: &dyn Fn(lf_board::PcbLayerId) -> lf_board::ZoneLayerOverride| {
        (0..lf_board::PcbLayerId::COUNT)
            .map(|l| (l, get(lf_board::PcbLayerId(l))))
            .filter(|(_, o)| *o != lf_board::ZoneLayerOverride::None)
            .collect::<Vec<_>>()
    };
    let mut out: Vec<String> = board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Pad(p) => Some(format!(
                "{id} pad {:?} {:?} {:?} {:?}",
                p.layer_set(),
                p.lib_pos,
                p.lib_orientation,
                overrides(&|l| p.zone_layer_override(l))
            )),
            BoardItem::Via(v) => Some(format!(
                "{id} via {} {:?}",
                v.drill(),
                overrides(&|l| v.zone_layer_override(l))
            )),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// A save writes some things as KiCad's file has them, and reading the file back changes them:
/// pads on the outer copper pair come back on every copper layer, a via or pad that removes
/// unconnected layers comes back with no zone connection on its other layers, and a pad's
/// position in a turned footprint can round a nanometre away. Text for transport gives the
/// reader the board as it is.
#[test]
fn transport_text_gives_the_reader_the_boards_copper() {
    let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad");
    for file in [
        "demos/cm5_minima/CM5_MINIMA_3.kicad_pcb",
        "qa/data/pcbnew/issue11814.kicad_pcb",
        "qa/data/pcbnew/issue12609.kicad_pcb",
        "qa/data/pcbnew/issue12964/issue12964.kicad_pcb",
        "qa/data/pcbnew/issue6039.kicad_pcb",
        "qa/data/pcbnew/issue25955/issue25955.kicad_pcb",
        "qa/data/pcbnew/issue24312/issue24312.kicad_pcb",
    ] {
        let path = vendor.join(file);
        let Ok(text) = std::fs::read_to_string(&path) else {
            panic!("{file} is missing");
        };
        let mut board = read_board(&text).unwrap();
        // Turn every footprint by an angle that isn't a right angle.
        let fps = footprints(&board);
        for (n, fp) in fps.iter().enumerate() {
            let BoardItem::Footprint(f) = board.item(fp).unwrap() else {
                unreachable!()
            };
            let centre = f.position();
            let angle = if n % 2 == 0 { 37.0 } else { 45.0 };
            for _ in 0..3 {
                board
                    .rotate_footprint(fp, centre, lf_geom::EdaAngle(angle))
                    .unwrap();
            }
        }
        let saved = read_board(&write_board(&board).unwrap()).unwrap();
        let sent = read_board(&write_board_transport(&board).unwrap()).unwrap();
        assert_eq!(copper_of(&sent), copper_of(&board), "{file}: the copper");
        assert_eq!(
            sent.design_settings.net_settings, board.design_settings.net_settings,
            "{file}: the net classes"
        );
        // The save still changes what it always has.
        assert!(
            copper_of(&saved) != copper_of(&board)
                || saved.design_settings.net_settings != board.design_settings.net_settings,
            "{file}: a save changes nothing here"
        );
    }
}

/// A board with its own net classes, as only a legacy file has, and a via with no drill of its
/// own: a save writes the default class's drill into the via and leaves the classes to the
/// project, where text for transport keeps both.
#[test]
fn transport_text_keeps_net_classes_and_a_via_without_a_drill() {
    let board = read_board(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")
         (general (thickness 1.6)) (paper \"A4\")
         (layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal)
                 (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
         (net_class \"Default\" \"\" (via_drill 0.2))
         (net_class \"Wide\" \"wide\" (clearance 0.3) (via_drill 1.0) (add_net \"POWER\"))
         (via (at 0 0) (size 1.2) (layers \"F.Cu\" \"B.Cu\") (net \"POWER\")
           (uuid \"00000000-0000-4000-8000-000000000001\")))",
    )
    .unwrap();
    let sent = read_board(&write_board_transport(&board).unwrap()).unwrap();
    assert_eq!(copper_of(&sent), copper_of(&board));
    assert_eq!(
        sent.design_settings.net_settings,
        board.design_settings.net_settings
    );
    let saved = read_board(&write_board(&board).unwrap()).unwrap();
    assert!(copper_of(&saved) != copper_of(&board));
    assert!(saved.design_settings.net_settings != board.design_settings.net_settings);
}

fn boards_under(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            boards_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
}

/// A board's own net classes come only from `net_class` sections, and every board in KiCad's
/// test data that has them gets them back exactly from text for transport. A board with no
/// such section has the default settings, which text for transport doesn't write.
#[test]
fn transport_text_keeps_every_boards_net_classes() {
    let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad");
    let mut files = Vec::new();
    boards_under(&vendor.join("demos"), &mut files);
    boards_under(&vendor.join("qa/data/pcbnew"), &mut files);
    let mut with_classes = 0;
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        let has_sections = text.contains("(net_class ");
        let Ok(board) = read_board(&text) else {
            continue;
        };
        let settings = &board.design_settings.net_settings;
        if !has_sections {
            assert_eq!(
                *settings,
                lf_board::NetSettings::default(),
                "{}: classes with no section",
                file.display()
            );
            continue;
        }
        let Ok(sent) = write_board_transport(&board) else {
            continue;
        };
        with_classes += 1;
        assert_eq!(
            read_board(&sent).unwrap().design_settings.net_settings,
            *settings,
            "{}",
            file.display()
        );
    }
    assert!(with_classes > 0, "no board has net classes");
}

/// A legacy board with a class of its own but no `Default` section keeps the built-in default
/// class, which text for transport leaves out, so a reader gets the built-in one too.
#[test]
fn transport_text_keeps_net_classes_without_a_default_section() {
    let board = read_board(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")
         (general (thickness 1.6)) (paper \"A4\")
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
         (net_class \"Wide\" \"wide\" (via_drill 1.0) (add_net \"POWER\")))",
    )
    .unwrap();
    assert_eq!(
        board.design_settings.net_settings.default_netclass,
        lf_board::NetSettings::default().default_netclass
    );
    let sent = read_board(&write_board_transport(&board).unwrap()).unwrap();
    assert_eq!(
        sent.design_settings.net_settings,
        board.design_settings.net_settings
    );
}

/// Footprints written from their children's kept text, the first time and again, are
/// written as [`item_to_sexpr_transport`] writes them, on boards with and without UUIDs.
#[test]
fn kept_footprint_text_is_a_fresh_write() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let current = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    for board in [current, legacy_board()] {
        let mut texts = FootprintTexts::default();
        let ids = footprints(&board);
        assert!(ids.len() > 10);
        for _ in 0..2 {
            for id in &ids {
                assert_eq!(
                    texts.transport(&board, id).unwrap(),
                    item_to_sexpr_transport(&board, id).unwrap(),
                    "{id}"
                );
            }
        }
    }
}

/// The header text gives a reader the board's setup: layers, design settings and properties.
#[test]
fn the_header_text_carries_the_setup() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad");
    for file in [
        "demos/pic_programmer/pic_programmer.kicad_pcb",
        "demos/video/video.kicad_pcb",
    ] {
        let mut board = read_board(&std::fs::read_to_string(dir.join(file)).unwrap()).unwrap();
        board.properties.insert("REV".into(), "A".into());
        board.design_settings.legacy.max_error = 7_000;
        let text = write_board_header_transport(&board);
        let header = read_board(&text).unwrap();
        assert!(header.children.is_empty(), "{file}");
        // Whether the file held legacy design settings matters only when a board is opened, so
        // the text doesn't carry it, and its `(max_error ...)` token sets it.
        let (mut read, mut given) = (header.setup(), board.setup());
        read.design_settings.legacy.loaded = false;
        given.design_settings.legacy.loaded = false;
        assert_eq!(read, given, "{file}");
    }
}

/// A line's ending of style `none` with sizes of its own, as the Properties panel leaves one
/// when a length is typed before a shape is chosen: a save writes no ending, where text for
/// transport keeps the sizes.
#[test]
fn transport_text_keeps_the_sizes_of_a_line_ending_with_no_style() {
    let mut board = read_board(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")
         (general (thickness 1.6)) (paper \"A4\")
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (37 \"F.SilkS\" user))
         (gr_line (start 0 0) (end 10 0) (stroke (width 0.1) (type solid)) (layer \"F.SilkS\")
           (uuid \"00000000-0000-4000-8000-000000000002\")))",
    )
    .unwrap();
    let id = *board.items().next().unwrap().0;
    let Some(BoardItem::Shape(shape)) = board.item_mut(&id) else {
        panic!("not a shape");
    };
    shape.start_ending.length = 100_000;
    shape.end_ending.width = 200_000;
    let ends = |board: &Board| match board.item(&id) {
        Some(BoardItem::Shape(s)) => (s.start_ending, s.end_ending),
        _ => panic!("not a shape"),
    };
    let sent = read_board(&write_board_transport(&board).unwrap()).unwrap();
    assert_eq!(ends(&sent), ends(&board));
    let saved = write_board(&board).unwrap();
    assert!(
        !saved.contains("start_shape") && !saved.contains("end_shape"),
        "{saved}"
    );
}

/// A surface-mount pad told to remove its unused layers, as its Copper Layers property can:
/// a save writes the mode for a plated hole only, where text for transport keeps it.
#[test]
fn transport_text_keeps_a_surface_mount_pads_unused_layer_mode() {
    let mut board = read_board(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")
         (general (thickness 1.6)) (paper \"A4\")
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (1 \"F.Mask\" user) (13 \"F.Paste\" user))
         (footprint \"R\" (layer \"F.Cu\") (at 10 10)
           (uuid \"00000000-0000-4000-8000-000000000003\")
           (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\" \"F.Mask\" \"F.Paste\")
             (uuid \"00000000-0000-4000-8000-000000000004\"))))",
    )
    .unwrap();
    let mode = |board: &Board| {
        board
            .items()
            .find_map(|(_, item)| match item {
                BoardItem::Pad(p) => Some(p.padstack.unconnected_layer_mode),
                _ => None,
            })
            .unwrap()
    };
    let pad = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Pad(_)).then_some(*id))
        .unwrap();
    let Some(BoardItem::Pad(p)) = board.item_mut(&pad) else {
        panic!("not a pad");
    };
    p.set_keep_top_bottom(true);
    let sent = read_board(&write_board_transport(&board).unwrap()).unwrap();
    assert_eq!(mode(&sent), mode(&board));
    let saved = write_board(&board).unwrap();
    assert!(!saved.contains("remove_unused_layers"), "{saved}");
}
