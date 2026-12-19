// Ported from KiCad: qa/tests/pcbnew/test_board_loader.cpp (CollinearTrackArcLoadsAsTrack), qa/tests/pcbnew/test_custom_property_roundtrip.cpp (the track, arc and via items) @ 2608f6001b
// Deliberate differences: the KiCad tests check a loaded BOARD; these check the typed items of the board model and what the writer gives back.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{
    Board, BoardChild, BoardItem, Kiid, PadstackMode, PcbLayerId, PostMachiningMode,
    UnconnectedLayerMode, Via, ViaType, ZoneLayerOverride,
};
use lf_geom::Vector2I;
use lf_pcb_io::{item_from_sexpr, item_to_sexpr, read_board, write_board};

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

fn demo_boards() -> Vec<PathBuf> {
    let mut boards = Vec::new();
    boards_under(&vendor("demos"), &mut boards);
    boards.sort();
    boards
}

/// A four-layer board with the given items at the end, at the version `version`.
fn board_with_version(version: u32, items: &str) -> String {
    format!(
        "(kicad_pcb\n\t(version {version})\n\t(generator \"pcbnew\")\n\t(generator_version \"10.0\")\n\t(general\n\t\t(thickness 1.6)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(4 \"In1.Cu\" signal)\n\t\t(6 \"In2.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(25 \"Edge.Cuts\" user)\n\t)\n{items})\n"
    )
}

fn board_with(items: &str) -> String {
    board_with_version(20260206, items)
}

fn items_of(board: &Board) -> Vec<&BoardItem> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => board.item(id),
            BoardChild::Raw(_) => None,
        })
        .collect()
}

fn vias_of(board: &Board) -> Vec<&Via> {
    items_of(board)
        .into_iter()
        .filter_map(|i| match i {
            BoardItem::Via(v) => Some(&**v),
            _ => None,
        })
        .collect()
}

/// Tracks, arcs and vias hold no raw nodes: no `segment`, `arc` or `via` child is raw, and
/// every typed one reports none inside it.
#[test]
fn tracks_typed() {
    let boards = demo_boards();
    assert!(!boards.is_empty(), "no demo boards found");
    let (mut tracks, mut arcs, mut vias) = (0, 0, 0);
    for path in &boards {
        let text = std::fs::read_to_string(path).unwrap();
        let board = read_board(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                let head = node.head().unwrap_or("");
                assert!(
                    !matches!(head, "segment" | "arc" | "via"),
                    "{}: `{head}` is still a raw node",
                    path.display()
                );
            }
        }
        for item in items_of(&board) {
            match item {
                BoardItem::Track(t) => {
                    tracks += 1;
                    assert_eq!(t.raw_node_count(), 0);
                }
                BoardItem::Arc(a) => {
                    arcs += 1;
                    assert_eq!(a.raw_node_count(), 0);
                }
                BoardItem::Via(v) => {
                    vias += 1;
                    assert_eq!(v.raw_node_count(), 0);
                }
                _ => {}
            }
        }
    }
    // The demos do have tracks and vias, or this proves nothing.
    assert!(
        tracks > 0 && vias > 0,
        "{tracks} tracks, {arcs} arcs, {vias} vias"
    );
}

/// `BoardLoader.CollinearTrackArcLoadsAsTrack`: an `(arc ...)` whose points are in a line is
/// the straight track it describes.
#[test]
fn a_collinear_track_arc_loads_as_a_track() {
    let path = vendor(
        "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let id = Kiid::parse("945ee847-b394-409c-b580-2568b3573ad8").unwrap();
    let Some(BoardItem::Track(track)) = board.item(&id) else {
        panic!("the collinear arc should be a track");
    };
    let mm = |v: f64| lf_geom::mm_to_iu(v);
    assert_eq!(track.start, Vector2I::new(mm(81.471125), mm(-136.690775)));
    assert_eq!(track.end, Vector2I::new(mm(81.476825), mm(-136.685025)));
    assert_eq!(track.width, mm(0.15));
    // In2.Cu.
    assert_eq!(track.layer, PcbLayerId(6));
    assert_eq!(track.net.as_deref(), Some("FMCP_HSPC_DP11_C2M_N"));
}

/// A track or arc on a layer that isn't copper is dropped on load, as `parsePCB_TRACK` and
/// `parseARC` return null for it.
#[test]
fn a_track_on_a_layer_that_is_not_copper_is_dropped() {
    let text = board_with(
        "\t(segment\n\t\t(start 0 0)\n\t\t(end 1 0)\n\t\t(width 0.2)\n\t\t(layer \"Edge.Cuts\")\n\t\t(net \"a\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000001\")\n\t)\n\t(arc\n\t\t(start 0 0)\n\t\t(mid 1 1)\n\t\t(end 2 0)\n\t\t(width 0.2)\n\t\t(layer \"Edge.Cuts\")\n\t\t(net \"a\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000002\")\n\t)\n",
    );
    let board = read_board(&text).unwrap();
    assert!(items_of(&board).is_empty());
    assert_eq!(board.raw_node_count(), 0);
    assert!(!write_board(&board).unwrap().contains("(segment"));
}

/// Two tracks with the same UUID stay two items and each writes the UUID the file gave; a
/// track with none writes none.
#[test]
fn the_uuid_contract_holds_for_tracks_arcs_and_vias() {
    let uuid = "11111111-2222-3333-4444-555555555555";
    let segment = |at: i32| {
        format!(
            "\t(segment\n\t\t(start {at} 0)\n\t\t(end {at} 5)\n\t\t(width 0.2)\n\t\t(layer \"F.Cu\")\n\t\t(net \"a\")\n\t\t(uuid \"{uuid}\")\n\t)\n"
        )
    };
    let via = format!(
        "\t(via\n\t\t(at 9 9)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"a\")\n\t\t(uuid \"{uuid}\")\n\t)\n"
    );
    let board = read_board(&board_with(&format!("{}{}{via}", segment(1), segment(2)))).unwrap();
    let ids: Vec<_> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        3
    );
    let file_uuid = Kiid::parse(uuid).unwrap();
    for id in &ids {
        let read = match board.item(id) {
            Some(BoardItem::Track(t)) => t.uuid,
            Some(BoardItem::Via(v)) => v.uuid,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(read, Some(file_uuid));
    }
    let written = write_board(&board).unwrap();
    assert_eq!(written.matches(&format!("(uuid \"{uuid}\")")).count(), 3);

    // No UUID in the file, none written.
    let bare = board_with(
        "\t(segment\n\t\t(start 0 0)\n\t\t(end 1 0)\n\t\t(width 0.2)\n\t\t(layer \"F.Cu\")\n\t\t(net \"a\")\n\t)\n\t(via\n\t\t(at 9 9)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"a\")\n\t)\n",
    );
    let written = write_board(&read_board(&bare).unwrap()).unwrap();
    assert!(!written.contains("(uuid"), "{written}");
    assert!(written.contains("(segment") && written.contains("(via"));
}

/// The tracks come out as `PCB_TRACK::cmp_tracks` sorts them: net name, layer, type, UUID,
/// whatever order the file had them in.
#[test]
fn tracks_are_written_in_cmp_tracks_order() {
    let seg = |net: &str, layer: &str, uuid: u8| {
        format!(
            "\t(segment\n\t\t(start 0 0)\n\t\t(end 1 0)\n\t\t(width 0.2)\n\t\t(layer \"{layer}\")\n\t\t(net \"{net}\")\n\t\t(uuid \"00000000-0000-0000-0000-0000000000{uuid:02x}\")\n\t)\n"
        )
    };
    let via = |net: &str, uuid: u8| {
        format!(
            "\t(via\n\t\t(at 9 9)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"{net}\")\n\t\t(uuid \"00000000-0000-0000-0000-0000000000{uuid:02x}\")\n\t)\n"
        )
    };
    let arc = |net: &str, uuid: u8| {
        format!(
            "\t(arc\n\t\t(start 0 0)\n\t\t(mid 1 1)\n\t\t(end 2 0)\n\t\t(width 0.2)\n\t\t(layer \"F.Cu\")\n\t\t(net \"{net}\")\n\t\t(uuid \"00000000-0000-0000-0000-0000000000{uuid:02x}\")\n\t)\n"
        )
    };
    // In sort order: net "a" on F.Cu (segments by UUID, then the via, then the arc), net "a" on
    // In1.Cu, then net "b".
    let sorted = [
        seg("a", "F.Cu", 1),
        seg("a", "F.Cu", 4),
        via("a", 2),
        arc("a", 3),
        seg("a", "In1.Cu", 5),
        seg("b", "F.Cu", 6),
    ];
    let shuffled = [5, 2, 0, 4, 3, 1].map(|i| sorted[i].clone()).concat();
    let board = read_board(&board_with(&shuffled)).unwrap();
    assert_eq!(
        write_board(&board).unwrap(),
        write_board(&read_board(&board_with(&sorted.concat())).unwrap()).unwrap()
    );
    let out = write_board(&board).unwrap();
    let heads: Vec<_> = out
        .lines()
        .filter(|l| matches!(*l, "\t(segment" | "\t(via" | "\t(arc"))
        .collect();
    assert_eq!(
        heads,
        [
            "\t(segment",
            "\t(segment",
            "\t(via",
            "\t(arc",
            "\t(segment",
            "\t(segment"
        ]
    );
    let uuids: Vec<_> = out
        .lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix("(uuid \"00000000-0000-0000-0000-0000000000")
        })
        .collect();
    assert_eq!(
        uuids,
        ["01\")", "04\")", "02\")", "03\")", "05\")", "06\")"]
    );
}

/// A via with every field the file can carry reads and writes back unchanged. It goes through
/// a board, because a custom padstack lists the board's copper layers.
#[test]
fn a_full_via_round_trips() {
    let via = "\t(via blind\n\t\t(at 11 20)\n\t\t(size 0.5)\n\t\t(drill 0.25)\n\t\t(backdrill\n\t\t\t(size 0.8)\n\t\t\t(layers \"B.Cu\" \"In1.Cu\")\n\t\t)\n\t\t(tertiary_drill\n\t\t\t(size 0.7)\n\t\t\t(layers \"F.Cu\" \"In1.Cu\")\n\t\t)\n\t\t(front_post_machining counterbore\n\t\t\t(size 1)\n\t\t\t(depth 0.5)\n\t\t\t(angle 90)\n\t\t)\n\t\t(back_post_machining countersink\n\t\t\t(size 1)\n\t\t)\n\t\t(layers \"F.Cu\" \"In1.Cu\")\n\t\t(remove_unused_layers yes)\n\t\t(keep_end_layers yes)\n\t\t(locked yes)\n\t\t(free yes)\n\t\t(zone_layer_connections \"F.Cu\")\n\t\t(tenting\n\t\t\t(front yes)\n\t\t\t(back none)\n\t\t)\n\t\t(capping yes)\n\t\t(covering\n\t\t\t(front no)\n\t\t\t(back no)\n\t\t)\n\t\t(plugging\n\t\t\t(front yes)\n\t\t\t(back none)\n\t\t)\n\t\t(filling no)\n\t\t(padstack\n\t\t\t(mode custom)\n\t\t\t(layer \"In1.Cu\"\n\t\t\t\t(size 0.9)\n\t\t\t)\n\t\t\t(layer \"In2.Cu\"\n\t\t\t\t(size 0.9)\n\t\t\t)\n\t\t\t(layer \"B.Cu\"\n\t\t\t\t(size 0.7)\n\t\t\t)\n\t\t)\n\t\t(teardrops\n\t\t\t(best_length_ratio 0.6)\n\t\t\t(max_length 1.2)\n\t\t\t(best_width_ratio 1)\n\t\t\t(max_width 2)\n\t\t\t(curved_edges yes)\n\t\t\t(filter_ratio 0.9)\n\t\t\t(enabled yes)\n\t\t\t(allow_two_segments yes)\n\t\t\t(prefer_zone_connections no)\n\t\t)\n\t\t(net \"\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000002\")\n\t\t(custom_property \"k\" \"v\")\n\t)\n";
    let board = read_board(&board_with(via)).unwrap();
    let vias = vias_of(&board);
    assert_eq!(vias.len(), 1);
    let v = vias[0];
    assert_eq!(v.via_type, ViaType::Blind);
    assert_eq!(v.position, Vector2I::new(11_000_000, 20_000_000));
    assert_eq!(v.layer_pair(), (PcbLayerId::F_CU, PcbLayerId::IN1_CU));
    assert_eq!(v.padstack.mode(), PadstackMode::Custom);
    assert_eq!(v.width(PcbLayerId::B_CU), 700_000);
    assert_eq!(
        v.padstack.unconnected_layer_mode,
        UnconnectedLayerMode::RemoveExceptStartAndEnd
    );
    assert_eq!(
        v.padstack.front_post_machining.mode,
        Some(PostMachiningMode::Counterbore)
    );
    // Ninety degrees is stored in tenths.
    assert_eq!(v.padstack.front_post_machining.angle, 900);
    assert_eq!(
        v.zone_layer_override(PcbLayerId::F_CU),
        ZoneLayerOverride::ForceFlashed
    );
    assert!(v.locked && v.is_free);
    assert!(
        write_board(&board).unwrap().contains(via),
        "the via came back different"
    );
}

/// `SetLayerPair` sanitizes the backdrills against the board's stack: one whose layer to cut is
/// copper but off the board's four layers loses its size, and one inside it keeps it.
#[test]
fn a_backdrill_outside_the_board_stack_is_dropped_on_read() {
    let via = "\t(via blind\n\t\t(at 1 1)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(backdrill\n\t\t\t(size 0.8)\n\t\t\t(layers \"B.Cu\" \"In5.Cu\")\n\t\t)\n\t\t(tertiary_drill\n\t\t\t(size 0.7)\n\t\t\t(layers \"F.Cu\" \"In2.Cu\")\n\t\t)\n\t\t(layers \"F.Cu\" \"In1.Cu\")\n\t\t(net \"\")\n\t)\n";
    let board = read_board(&board_with(via)).unwrap();
    let v = vias_of(&board)[0];
    assert_eq!(v.padstack.secondary_drill.end, PcbLayerId::UNDEFINED);
    assert_eq!(v.padstack.secondary_drill.size.x, 0);
    assert_eq!(v.padstack.tertiary_drill.end, PcbLayerId(6));
    assert_eq!(v.padstack.tertiary_drill.size.x, 700_000);
}

/// `zone_layer_connections` makes every copper layer the via is on refuse the zone, then
/// flashes the layers listed.
#[test]
fn zone_layer_connections_start_from_no_connection() {
    let board = read_board(&board_with(
        "\t(via\n\t\t(at 1 1)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(remove_unused_layers yes)\n\t\t(keep_end_layers no)\n\t\t(zone_layer_connections \"In2.Cu\")\n\t\t(net \"\")\n\t)\n",
    ))
    .unwrap();
    let vias = vias_of(&board);
    assert_eq!(vias.len(), 1);
    let v = vias[0];
    let flashed = ZoneLayerOverride::ForceFlashed;
    let refused = ZoneLayerOverride::ForceNoZoneConnection;
    assert_eq!(v.zone_layer_override(PcbLayerId::F_CU), refused);
    assert_eq!(v.zone_layer_override(PcbLayerId::IN1_CU), refused);
    assert_eq!(v.zone_layer_override(PcbLayerId(6)), flashed);
    assert_eq!(v.zone_layer_override(PcbLayerId::B_CU), refused);
    let out = write_board(&board).unwrap();
    assert!(out.contains("(zone_layer_connections \"In2.Cu\")"), "{out}");
}

/// A via with a layer pair written the wrong way round is put top to bottom, and the end
/// layers of a through via are always front and back.
#[test]
fn a_layer_pair_is_sanitized() {
    let board = read_board(&board_with(
        "\t(via blind\n\t\t(at 1 1)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"In1.Cu\" \"F.Cu\")\n\t\t(net \"\")\n\t)\n\t(via\n\t\t(at 2 2)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"In1.Cu\" \"In2.Cu\")\n\t\t(net \"\")\n\t)\n",
    ))
    .unwrap();
    let out = write_board(&board).unwrap();
    assert!(out.contains("(layers \"F.Cu\" \"In1.Cu\")"), "{out}");
    assert!(out.contains("(layers \"F.Cu\" \"B.Cu\")"), "{out}");
}

/// A via from before 10.0 had no covering, plugging, filling or capping features unless the
/// file said so, so they read as off rather than as the board's choice.
#[test]
fn a_legacy_via_reads_its_protection_features_as_off() {
    let via = "\t(via\n\t\t(at 1 1)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"\")\n\t)\n";
    let old = read_board(&board_with_version(20240108, via)).unwrap();
    let out = write_board(&old).unwrap();
    // The via is the last item; the setup section above it has the board's own settings.
    let out = &out[out.find("\t(via").unwrap()..];
    for wanted in [
        "(capping no)",
        "(filling no)",
        "(covering\n\t\t\t(front no)\n\t\t\t(back no)\n\t\t)",
        "(plugging\n\t\t\t(front no)\n\t\t\t(back no)\n\t\t)",
    ] {
        assert!(out.contains(wanted), "{wanted} missing from\n{out}");
    }
    // The current format leaves them unspecified.
    let new = write_board(&read_board(&board_with(via)).unwrap()).unwrap();
    let new = &new[new.find("\t(via").unwrap()..];
    assert!(
        !new.contains("(capping") && !new.contains("(covering"),
        "{new}"
    );
}

/// A via with no drill in the file (the old way of saying the net class's) writes the
/// default class's drill.
#[test]
fn a_via_without_a_drill_gets_the_net_class_drill() {
    let out = write_board(
        &read_board(&board_with(
            "\t(via\n\t\t(at 1 1)\n\t\t(size 0.6)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"\")\n\t)\n\t(via micro\n\t\t(at 2 2)\n\t\t(size 0.3)\n\t\t(layers \"F.Cu\" \"In1.Cu\")\n\t\t(net \"\")\n\t)\n",
        ))
        .unwrap(),
    )
    .unwrap();
    assert!(out.contains("(drill 0.3)"), "{out}");
    assert!(out.contains("(drill 0.1)"), "{out}");
}

/// A via's padstack in front, inner and back mode reads the inner size from `"Inner"`.
#[test]
fn a_front_inner_back_padstack_round_trips() {
    let text = "(via\n\t(at 1 1)\n\t(size 0.6)\n\t(drill 0.3)\n\t(layers \"F.Cu\" \"B.Cu\")\n\t(padstack\n\t\t(mode front_inner_back)\n\t\t(layer \"Inner\"\n\t\t\t(size 0.5)\n\t\t)\n\t\t(layer \"B.Cu\"\n\t\t\t(size 0.4)\n\t\t)\n\t)\n\t(net \"\")\n)";
    let BoardItem::Via(via) = item_from_sexpr(text).unwrap() else {
        panic!("a via");
    };
    assert_eq!(via.width(PcbLayerId::F_CU), 600_000);
    assert_eq!(via.width(PcbLayerId::IN1_CU), 500_000);
    assert_eq!(via.width(PcbLayerId::B_CU), 400_000);
    assert_eq!(
        item_to_sexpr(&BoardItem::Via(via)).unwrap().trim_end(),
        text
    );
    // "Inner" is only for this mode.
    assert!(item_from_sexpr("(via (at 1 1) (padstack (layer \"Inner\" (size 0.5))))").is_err());
}

/// The legacy forms of the tenting and teardrop tokens read as the current ones.
#[test]
fn legacy_tokens_read_as_the_current_ones() {
    let BoardItem::Via(via) = item_from_sexpr(
        "(via (at 1 1) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (tenting front) (teardrops (curve_points 5) (enabled)) (net \"\"))",
    )
    .unwrap() else {
        panic!("a via");
    };
    assert_eq!(via.padstack.front_outer.has_solder_mask, Some(true));
    assert_eq!(via.padstack.back_outer.has_solder_mask, None);
    assert!(via.teardrop.curved_edges && via.teardrop.enabled);
    // `parseTEARDROP_PARAMETERS` starts from "off" for the three flags it resets.
    assert!(!via.teardrop.allow_use_two_tracks);
    assert!(via.teardrop.td_on_pads_in_zones);
}

/// A segment, an arc and a via keep their custom properties
/// (`CustomPropertyRoundTrip.EveryBoardItemKeepsItsCustomProperty` for the track items).
#[test]
fn custom_properties_survive_on_every_track_item() {
    let text = board_with(
        "\t(segment\n\t\t(start 0 0)\n\t\t(end 5 0)\n\t\t(width 0.25)\n\t\t(layer \"F.Cu\")\n\t\t(net \"\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000001\")\n\t\t(custom_property \"qa\" \"00000000-0000-0000-0000-000000000001\")\n\t)\n\t(arc\n\t\t(start 5 0)\n\t\t(mid 7 2)\n\t\t(end 9 0)\n\t\t(width 0.25)\n\t\t(layer \"F.Cu\")\n\t\t(net \"\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000002\")\n\t\t(custom_property \"qa\" \"00000000-0000-0000-0000-000000000002\")\n\t)\n\t(via\n\t\t(at 9 0)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000003\")\n\t\t(custom_property \"qa\" \"00000000-0000-0000-0000-000000000003\")\n\t)\n",
    );
    let board = read_board(&text).unwrap();
    let written = write_board(&board).unwrap();
    let again = read_board(&written).unwrap();
    let mut found = 0;
    for item in items_of(&again) {
        let (uuid, props) = match item {
            BoardItem::Track(t) => (t.uuid, &t.custom_properties),
            BoardItem::Arc(a) => (a.track.uuid, &a.track.custom_properties),
            BoardItem::Via(v) => (v.uuid, &v.custom_properties),
            _ => continue,
        };
        assert_eq!(props.get("qa"), Some(&uuid.unwrap().as_string()));
        found += 1;
    }
    assert_eq!(found, 3);
    assert_eq!(write_board(&again).unwrap(), written);
}

/// A track on the mask side too writes `layers`, and its solder mask margin.
#[test]
fn a_track_open_on_the_mask_writes_both_layers() {
    let text = "(segment\n\t(start 0 0)\n\t(end 5 0)\n\t(width 0.25)\n\t(layers \"F.Cu\" \"F.Mask\")\n\t(solder_mask_margin 0.05)\n\t(net \"a\")\n\t(uuid \"00000000-0000-0000-0000-000000000001\")\n)";
    let BoardItem::Track(track) = item_from_sexpr(text).unwrap() else {
        panic!("a track");
    };
    assert!(track.has_solder_mask);
    assert_eq!(track.solder_mask_margin, Some(50_000));
    assert_eq!(
        item_to_sexpr(&BoardItem::Track(track)).unwrap().trim_end(),
        text
    );
    // Two copper layers, or copper and mask on opposite sides, are refused.
    assert!(item_from_sexpr("(segment (start 0 0) (end 1 0) (layers \"F.Cu\" \"B.Cu\"))").is_err());
    assert!(
        item_from_sexpr("(segment (start 0 0) (end 1 0) (layers \"F.Cu\" \"B.Mask\"))").is_err()
    );
    assert!(
        item_from_sexpr("(segment (start 0 0) (end 1 0) (layers \"In1.Cu\" \"F.Mask\"))").is_err()
    );
}
