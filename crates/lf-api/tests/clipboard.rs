// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `copy_items` and `paste`.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lf_api::{ApiError, ChangeSet, Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem, DynOutlineFont, EmbeddedFiles, FontResolver, ItemId, Kiid};
use lf_commit::Origin;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer.kicad_pcb";
const SOURCE: &str = "source.kicad_pcb";

/// A fresh directory under `target/tmp` for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-clipboard")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const R1: &str = "d0000000-0000-4000-8000-000000000001";
const POUR: &str = "d0000000-0000-4000-8000-000000000004";

/// Another board: R1 with a pad on GND and one on LONELY, a net the demo lacks, and a zone
/// named "Pour" on GND.
const OTHER_BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew")
	(footprint "Resistor_SMD:R_0805" (layer "F.Cu") (uuid "d0000000-0000-4000-8000-000000000001")
		(at 20 20) (path "/00000000-0000-0000-0000-000000000abc")
		(property "Reference" "R1" (at 0 -1.5 0) (layer "F.SilkS") (uuid "d0000000-0000-4000-8000-000000000005")
			(effects (font (size 1 1) (thickness 0.15))))
		(property "Value" "10k" (at 0 1.5 0) (layer "F.Fab") (uuid "d0000000-0000-4000-8000-000000000006")
			(effects (font (size 1 1) (thickness 0.15))))
		(pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (net "GND")
			(uuid "d0000000-0000-4000-8000-000000000002"))
		(pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (net "LONELY")
			(uuid "d0000000-0000-4000-8000-000000000003")))
	(zone (net "GND") (layer "F.Cu") (uuid "d0000000-0000-4000-8000-000000000004")
		(name "Pour") (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25)
		(fill (thermal_gap 0.5) (thermal_bridge_width 0.5))
		(polygon (pts (xy 15 15) (xy 25 15) (xy 25 25) (xy 15 25))))
	(zone (net "GND") (layer "B.Cu") (uuid "d0000000-0000-4000-8000-00000000000d")
		(name "Pour") (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25)
		(fill (thermal_gap 0.5) (thermal_bridge_width 0.5))
		(polygon (pts (xy 15 15) (xy 25 15) (xy 25 25) (xy 15 25))))
	(segment (start 30 30) (end 35 30) (width 0.25) (layer "F.Cu") (net "GND")
		(uuid "d0000000-0000-4000-8000-000000000008"))
	(segment (start 30 32) (end 35 32) (width 0.25) (layer "F.Cu") (net "GND")
		(uuid "d0000000-0000-4000-8000-000000000009"))
	(segment (start 30 34) (end 35 34) (width 0.25) (layer "F.Cu") (net "GND")
		(uuid "d0000000-0000-4000-8000-00000000000c"))
	(drill_map (uuid "d0000000-0000-4000-8000-000000000007") (layer "Dwgs.User") (offset 0 0)
		(size 1.5) (span all) (outline_slots yes) (guide_cross no))
	(drill_map (uuid "d0000000-0000-4000-8000-00000000000e") (layer "Dwgs.User") (offset 50 0)
		(size 1.5) (span all) (outline_slots yes) (guide_cross no))
	(group "Mixed" (uuid "d0000000-0000-4000-8000-00000000000a")
		(members "d0000000-0000-4000-8000-000000000008" "d0000000-0000-4000-8000-00000000000e"))
	(group "Pair" (uuid "d0000000-0000-4000-8000-00000000000b")
		(members "d0000000-0000-4000-8000-000000000009" "d0000000-0000-4000-8000-00000000000c"))
)
"#;

const POUR2: &str = "d0000000-0000-4000-8000-00000000000d";
const MAP: &str = "d0000000-0000-4000-8000-000000000007";
const MIXED: &str = "d0000000-0000-4000-8000-00000000000a";
const PAIR: &str = "d0000000-0000-4000-8000-00000000000b";

/// The demo board, and the other board beside it, both open.
fn workspace(name: &str) -> Workspace {
    let dir = scratch(name);
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer")
        .join(DEMO);
    std::fs::copy(src, dir.join(DEMO)).unwrap();
    std::fs::write(dir.join(SOURCE), OTHER_BOARD).unwrap();
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        None,
        json!({"command": "open_board", "path": DEMO}),
    )
    .unwrap();
    run(
        &mut ws,
        None,
        json!({"command": "open_board", "path": SOURCE}),
    )
    .unwrap();
    ws
}

fn execute(
    ws: &mut Workspace,
    on: Option<&str>,
    command: Value,
) -> Result<(Value, Option<ChangeSet>), ApiError> {
    let command: Command = serde_json::from_value(command).unwrap();
    let mut envelope = Envelope::new(command);
    if let Some(board) = on {
        envelope = envelope.on_board(board);
    }
    ws.execute(
        envelope,
        Origin::Agent {
            client: "test".into(),
        },
    )
}

fn run(ws: &mut Workspace, on: Option<&str>, command: Value) -> Result<Value, ApiError> {
    execute(ws, on, command).map(|(v, _)| v)
}

fn demo(ws: &Workspace) -> &Board {
    &ws.documents()[0].board
}

fn key(text: &str) -> ItemId {
    Kiid::parse(text).unwrap()
}

fn added(result: &Value) -> Vec<ItemId> {
    result["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| key(v.as_str().unwrap()))
        .collect()
}

/// The text `copy_items` gives for `ids` on the board `on`.
fn copy(ws: &mut Workspace, on: &str, ids: &[&str]) -> String {
    let result = run(ws, Some(on), json!({"command": "copy_items", "ids": ids})).unwrap();
    result["text"].as_str().unwrap().to_string()
}

fn reference(board: &Board, id: &ItemId) -> String {
    let Some(BoardItem::Footprint(fp)) = board.item(id) else {
        panic!("{id} isn't a footprint");
    };
    fp.fields
        .iter()
        .find_map(|f| match board.item(f) {
            Some(BoardItem::Field(field)) if field.name() == "Reference" => {
                Some(field.text.text.text.clone())
            }
            _ => None,
        })
        .unwrap()
}

/// The pasted footprint and zone among `added`.
fn pasted(board: &Board, added: &[ItemId]) -> (ItemId, ItemId) {
    let find = |want: fn(&BoardItem) -> bool| {
        *added
            .iter()
            .find(|id| board.item(id).is_some_and(want))
            .unwrap()
    };
    (
        find(|i| matches!(i, BoardItem::Footprint(_))),
        find(|i| matches!(i, BoardItem::Zone(_))),
    )
}

fn pad_nets(board: &Board, fp: &ItemId) -> Vec<Option<String>> {
    let Some(BoardItem::Footprint(fp)) = board.item(fp) else {
        panic!("not a footprint");
    };
    fp.pads
        .iter()
        .map(|p| match board.item(p) {
            Some(BoardItem::Pad(pad)) => pad.net.clone(),
            _ => panic!("not a pad"),
        })
        .collect()
}

fn zone_name(board: &Board, id: &ItemId) -> String {
    match board.item(id) {
        Some(BoardItem::Zone(z)) => z.name.clone(),
        _ => panic!("not a zone"),
    }
}

#[test]
fn copy_then_paste_is_one_undo_step() {
    let mut ws = workspace("undo");
    let before = lf_pcb_io::save_board(demo(&ws)).unwrap();
    let revision = ws.documents()[0].revision();
    let text = copy(&mut ws, DEMO, &["R20", "R21"]);
    assert!(text.starts_with("(kicad_pcb"));
    // Copying changes nothing.
    assert_eq!(ws.documents()[0].revision(), revision);

    let result = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 100, "y": 50}),
    )
    .unwrap();
    assert_eq!(result["revision"], json!(revision + 1));
    assert_eq!(added(&result).len(), 2);

    run(&mut ws, Some(DEMO), json!({"command": "undo"})).unwrap();
    assert_eq!(lf_pcb_io::save_board(demo(&ws)).unwrap(), before);
}

/// Review focus: the same text, copied from another board, pasted twice.
#[test]
fn paste_twice_from_another_board() {
    let mut ws = workspace("twice");
    let text = copy(&mut ws, SOURCE, &[R1, POUR]);

    let paste = json!({"command": "paste", "text": text, "x": 150, "y": 60});
    let first = run(&mut ws, Some(DEMO), paste.clone()).unwrap();
    let second = run(&mut ws, Some(DEMO), paste).unwrap();

    let board = demo(&ws);
    let (fp1, zone1) = pasted(board, &added(&first));
    let (fp2, zone2) = pasted(board, &added(&second));
    let original = board
        .index()
        .footprints_with_reference(board, "R1")
        .first()
        .copied()
        .unwrap();
    // Three different references: the board's R1 keeps its own.
    let refs = [
        reference(board, &original),
        reference(board, &fp1),
        reference(board, &fp2),
    ];
    assert_eq!(refs, ["R1", "R22", "R23"]);
    // GND exists by name and is kept; LONELY, which the board lacks, is added as KiCad's
    // `MapNets` adds it, once.
    for fp in [fp1, fp2] {
        assert_eq!(
            pad_nets(board, &fp),
            [Some("GND".to_string()), Some("LONELY".to_string())]
        );
    }
    assert_eq!(first["nets_added"], json!(["LONELY"]));
    assert!(second.get("nets_added").is_none_or(|v| v == &json!([])));
    assert!(board.find_net("LONELY").is_some());
    // Unique zone names.
    assert_eq!(zone_name(board, &zone1), "Pour");
    assert_eq!(zone_name(board, &zone2), "Pour_1");
    // New UUIDs, and no footprint path.
    assert_ne!(fp1, key(R1));
    let Some(BoardItem::Footprint(fp)) = board.item(&fp1) else {
        panic!()
    };
    assert!(fp.path.is_empty(), "{:?}", fp.path);
    // The copy's origin, R1 and the zone's centre, lands on (150, 60).
    assert_eq!(
        fp.position(),
        lf_geom::Vector2I::new(150_000_000, 60_000_000)
    );
    // The board saves and reads back with the pasted items.
    let saved = lf_pcb_io::save_board(board).unwrap();
    let read = lf_pcb_io::read_board(&saved).unwrap();
    assert_eq!(
        read.index().footprints_with_reference(&read, "R23").len(),
        1
    );
    assert!(saved.contains("(name \"Pour_1\")"), "no Pour_1");
}

#[test]
fn paste_keep_and_remove_references() {
    let mut ws = workspace("references");
    let text = copy(&mut ws, SOURCE, &[R1, POUR]);
    let keep = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 150, "y": 60, "references": "keep"}),
    )
    .unwrap();
    let remove = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 150, "y": 90, "references": "remove"}),
    )
    .unwrap();
    let board = demo(&ws);
    assert_eq!(reference(board, &pasted(board, &added(&keep)).0), "R1");
    assert_eq!(reference(board, &pasted(board, &added(&remove)).0), "REF**");

    let err = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 0, "y": 0, "references": "renumber"}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[test]
fn clear_nets_pastes_without_nets() {
    let mut ws = workspace("clear-nets");
    let text = copy(&mut ws, SOURCE, &[R1, POUR]);
    let result = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 150, "y": 60, "clear_nets": true}),
    )
    .unwrap();
    let board = demo(&ws);
    let (fp, zone) = pasted(board, &added(&result));
    assert_eq!(pad_nets(board, &fp), [None, None]);
    assert!(matches!(board.item(&zone), Some(BoardItem::Zone(z)) if z.net.is_none()));
    assert!(board.find_net("LONELY").is_none());
}

/// `angle` and `flip` do what `rotate_items` and then `flip_items` about the point would.
#[test]
fn paste_turns_and_flips_about_the_point() {
    let (mut one, mut two) = (workspace("turned"), workspace("turned-after"));
    let text = copy(&mut one, SOURCE, &[R1, POUR]);
    let turned = run(
        &mut one,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 150, "y": 60, "angle": 90, "flip": true}),
    )
    .unwrap();
    let plain = run(
        &mut two,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 150, "y": 60}),
    )
    .unwrap();
    let ids = &plain["added"];
    run(
        &mut two,
        Some(DEMO),
        json!({"command": "rotate_items", "ids": ids, "angle": 90, "about": {"x": 150, "y": 60}}),
    )
    .unwrap();
    run(
        &mut two,
        Some(DEMO),
        json!({"command": "flip_items", "ids": ids, "about": {"x": 150, "y": 60}}),
    )
    .unwrap();
    // New UUIDs differ between the two pastes, so they are matched in order.
    let (a, b) = (added(&turned), added(&plain));
    let (board_a, board_b) = (demo(&one), demo(&two));
    let written = |board: &Board, id: &ItemId| {
        let text = lf_pcb_io::item_to_sexpr_in(board, id).unwrap();
        text.lines()
            .filter(|l| !l.contains("(uuid "))
            .collect::<Vec<_>>()
            .join("\n")
    };
    for (a, b) in a.iter().zip(&b) {
        assert_eq!(written(board_a, a), written(board_b, b));
    }
}

/// KiCad reannotates before the move that R and F are made in, so they don't change which
/// footprint takes which number.
#[test]
fn flip_doesnt_change_the_numbers_unique_gives() {
    let numbers = |name: &str, flip: bool| {
        let mut ws = workspace(name);
        // A second R1 beside the first, level with it, so their x decides the order.
        let one = run(
            &mut ws,
            Some(SOURCE),
            json!({"command": "copy_items", "ids": [R1], "x": 20, "y": 20}),
        )
        .unwrap();
        let second = run(
            &mut ws,
            Some(SOURCE),
            json!({"command": "paste", "text": one["text"], "x": 30, "y": 20,
                   "references": "keep"}),
        )
        .unwrap();
        let second = added(&second)[0].to_string();
        let text = copy(&mut ws, SOURCE, &[R1, &second]);
        let result = run(
            &mut ws,
            Some(DEMO),
            json!({"command": "paste", "text": text, "x": 100, "y": 100,
                   "references": "unique", "flip": flip}),
        )
        .unwrap();
        let board = demo(&ws);
        let new = added(&result);
        new.iter()
            .map(|id| reference(board, id))
            .collect::<Vec<_>>()
    };
    let plain = numbers("numbered", false);
    assert_eq!(plain.len(), 2);
    assert_ne!(plain[0], plain[1]);
    assert_eq!(numbers("numbered-flipped", true), plain);
}

#[test]
fn paste_goes_in_a_batch() {
    let mut ws = workspace("batch");
    let text = copy(&mut ws, SOURCE, &[R1, POUR]);
    let revision = ws.documents()[0].revision();
    let result = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "batch", "commands": [
            {"command": "paste", "text": text, "x": 150, "y": 60},
            {"command": "paste", "text": text, "x": 150, "y": 90},
        ]}),
    )
    .unwrap();
    assert_eq!(result["revision"], json!(revision + 1));
    let board = demo(&ws);
    assert!(board.find_net("LONELY").is_some());
    let refs: Vec<_> = ["R22", "R23"]
        .iter()
        .map(|r| board.index().footprints_with_reference(board, r).len())
        .collect();
    assert_eq!(refs, [1, 1]);
    run(&mut ws, Some(DEMO), json!({"command": "undo"})).unwrap();
    let board = demo(&ws);
    assert!(board.find_net("LONELY").is_none());
    assert!(
        board
            .index()
            .footprints_with_reference(board, "R22")
            .is_empty()
    );
}

#[test]
fn copy_cant_go_in_a_batch() {
    let mut ws = workspace("copy-batch");
    let err = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "batch", "commands": [{"command": "copy_items", "ids": ["R20"]}]}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::BatchFailed);
    assert_eq!(err.failed_index, Some(0));
}

#[test]
fn bad_paste_text_is_refused() {
    let mut ws = workspace("bad-text");
    let err = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "paste", "text": "hello", "x": 0, "y": 0}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

fn source(ws: &Workspace) -> &Board {
    &ws.documents()[1].board
}

fn drill_maps(board: &Board) -> usize {
    board
        .items()
        .filter(|(_, i)| matches!(i, BoardItem::DrillMap(_)))
        .count()
}

/// `discardClashingDrillMaps`: a pasted drill map on a layer that has one is dropped, and a
/// paste left with nothing is reverted.
#[test]
fn a_paste_of_only_a_clashing_drill_map_changes_nothing() {
    let mut ws = workspace("clashing-map");
    let before = lf_pcb_io::save_board(source(&ws)).unwrap();
    let revision = ws.documents()[1].revision();
    let text = copy(&mut ws, SOURCE, &[MAP]);
    assert!(text.contains("(drill_map"), "{text}");
    let (result, set) = execute(
        &mut ws,
        Some(SOURCE),
        json!({"command": "paste", "text": text, "x": 10, "y": 10}),
    )
    .unwrap();
    assert_eq!(result["revision"], json!(revision));
    assert!(added(&result).is_empty());
    assert!(set.is_none());
    assert_eq!(lf_pcb_io::save_board(source(&ws)).unwrap(), before);
}

#[test]
fn a_mixed_paste_drops_only_the_clashing_drill_map() {
    let mut ws = workspace("mixed-map");
    let revision = ws.documents()[1].revision();
    let text = copy(&mut ws, SOURCE, &[MIXED]);
    let result = run(
        &mut ws,
        Some(SOURCE),
        json!({"command": "paste", "text": text, "x": 10, "y": 10}),
    )
    .unwrap();
    assert_eq!(result["revision"], json!(revision + 1));
    let board = source(&ws);
    assert_eq!(drill_maps(board), 2);
    // The pasted group keeps its track, and no longer lists the map.
    let new = added(&result);
    assert_eq!(new.len(), 1);
    let Some(BoardItem::Group(group)) = board.item(&new[0]) else {
        panic!("not a group");
    };
    assert_eq!(group.members.len(), 1);
    assert!(matches!(
        board.item(&group.members[0]),
        Some(BoardItem::Track(_))
    ));
}

/// A flip moves a drill map to the other side, and it clashes with what is on the layer it
/// lands on, not the one it was copied from.
#[test]
fn a_flipped_drill_map_clashes_on_the_layer_it_lands_on() {
    let mut ws = workspace("flipped-map");
    let text = copy(&mut ws, SOURCE, &[MAP]).replace("(layer \"Dwgs.User\")", "(layer \"F.Fab\")");
    let mut paste = |flip: bool| {
        let command = json!({"command": "paste", "text": text, "x": 10, "y": 10, "flip": flip});
        added(&run(&mut ws, Some(SOURCE), command).unwrap())
    };
    assert_eq!(paste(false).len(), 1);
    // F.Fab has a map now, but the flipped one goes to B.Fab.
    assert_eq!(paste(true).len(), 1);
    // And B.Fab has one.
    assert!(paste(true).is_empty());
    assert_eq!(drill_maps(source(&ws)), 4);
}

#[test]
fn a_pasted_group_holds_the_pasted_members() {
    let mut ws = workspace("group");
    let text = copy(&mut ws, SOURCE, &[PAIR]);
    let result = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 100, "y": 100}),
    )
    .unwrap();
    let board = demo(&ws);
    let new = added(&result);
    assert_eq!(new.len(), 1, "only the group is listed");
    let Some(BoardItem::Group(group)) = board.item(&new[0]) else {
        panic!("not a group");
    };
    assert_eq!(group.name, "Pair");
    assert_eq!(group.members.len(), 2);
    for member in &group.members {
        assert_ne!(*member, key("d0000000-0000-4000-8000-000000000009"));
        assert_ne!(*member, key("d0000000-0000-4000-8000-00000000000c"));
        assert!(matches!(board.item(member), Some(BoardItem::Track(_))));
    }
}

#[test]
fn two_zones_of_one_name_in_one_paste_get_unique_names() {
    let mut ws = workspace("two-zones");
    let text = copy(&mut ws, SOURCE, &[POUR, POUR2]);
    let result = run(
        &mut ws,
        Some(DEMO),
        json!({"command": "paste", "text": text, "x": 100, "y": 100}),
    )
    .unwrap();
    let board = demo(&ws);
    let mut names: Vec<String> = added(&result).iter().map(|z| zone_name(board, z)).collect();
    names.sort();
    assert_eq!(names, ["Pour", "Pour_1"]);
}

const OUTLINE: &str = "outline-fonts.kicad_pcb";

fn fonts_installed() -> bool {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return false;
    }
    true
}

/// A copy of Leadframe's outline-font board, opened, with the system's fonts if `fonts`.
fn outline_workspace(name: &str, fonts: bool) -> Workspace {
    let lookup: Option<Arc<dyn FontResolver>> = match fonts {
        true => Some(Arc::new(lf_font::SystemFonts::new())),
        false => None,
    };
    outline_workspace_with(name, lookup)
}

/// A lookup that finds nothing, as the server's does where fontconfig can't be opened.
struct NoFonts;

impl FontResolver for NoFonts {
    fn resolve(&self, _: &str, _: bool, _: bool, _: &EmbeddedFiles) -> Option<Arc<DynOutlineFont>> {
        None
    }
}

/// [`outline_workspace`] with the font lookup `fonts`, or none.
fn outline_workspace_with(name: &str, fonts: Option<Arc<dyn FontResolver>>) -> Workspace {
    let dir = scratch(name);
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/text")
        .join(OUTLINE);
    std::fs::copy(src, dir.join(OUTLINE)).unwrap();
    let mut ws = Workspace::new(dir);
    if let Some(fonts) = fonts {
        ws.set_fonts(fonts);
    }
    run(
        &mut ws,
        None,
        json!({"command": "open_board", "path": OUTLINE}),
    )
    .unwrap();
    ws
}

/// The Reference field of footprint `fp`, with its cache.
fn reference_field(board: &Board, fp: &ItemId) -> (ItemId, lf_board::Field) {
    let Some(BoardItem::Footprint(footprint)) = board.item(fp) else {
        panic!("{fp} isn't a footprint");
    };
    footprint
        .fields
        .iter()
        .find_map(|f| match board.item(f) {
            Some(BoardItem::Field(field)) if field.name() == "Reference" => {
                Some((*f, (**field).clone()))
            }
            _ => None,
        })
        .unwrap()
}

/// The cache `GetRenderCache` gives item `id` in the font the system's lookup finds.
fn laid_out(board: &Board, id: &ItemId) -> lf_board::RenderCache {
    let owners = lf_board::outline_text::footprint_owners(board);
    let placement =
        lf_board::text_placement(board.item(id).unwrap(), owners.get(id).copied()).unwrap();
    let a = &placement.text.attributes;
    let font = lf_font::SystemFonts::new()
        .resolve(&a.font_name, a.bold, a.italic, &board.embedded_files)
        .unwrap();
    let resolved = placement.resolved_text(board, &Default::default());
    placement.layout(&resolved, font.as_ref())
}

/// A pasted footprint whose reference is taken gets the next one (`ReannotateDuplicates`,
/// through `SetText`), and its outline-font reference is laid out in the new text, not kept
/// in the glyphs the clipboard text cached for the old one, as KiCad's clipboard text does.
#[test]
fn a_pasted_outline_font_reference_is_laid_out_again() {
    if !fonts_installed() {
        return;
    }
    let mut ws = outline_workspace("outline-paste", true);
    let mut text = copy(&mut ws, OUTLINE, &["U7"]);
    let reference = text.find("(property \"Reference\" \"U7\"").unwrap();
    let effects = reference + text[reference..].find("(effects").unwrap();
    text.insert_str(
        effects,
        "(render_cache \"U7\" 0 (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1)))) ",
    );
    let result = run(
        &mut ws,
        Some(OUTLINE),
        json!({"command": "paste", "text": text, "x": 150, "y": 60}),
    )
    .unwrap();
    let board = demo(&ws);
    let fp = added(&result)[0];
    let (id, field) = reference_field(board, &fp);
    assert_eq!(field.text.text.text, "U8");
    let cache = field.text.text.render_cache.expect("laid out");
    assert_eq!(cache.text, "U8");
    assert_eq!(cache, laid_out(board, &id));
    assert_eq!(result["fonts_used"]["Lato"], "Lato", "{result}");
}

/// Without fonts, pasted outline-font text is refused, as it was before Leadframe laid text
/// out: clipboard text carries no glyphs, and the server can't lay them out.
#[test]
fn without_fonts_pasted_outline_font_text_is_refused() {
    let mut ws = outline_workspace("outline-paste-no-fonts", false);
    let text = copy(&mut ws, OUTLINE, &["U7"]);
    let e = run(
        &mut ws,
        Some(OUTLINE),
        json!({"command": "paste", "text": text, "x": 150, "y": 60}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported, "{e:?}");
    assert!(e.message.contains("Lato"), "{e:?}");
}

/// A lookup that finds no font is the same as none: pasted outline-font text is refused,
/// naming the face, rather than added without glyphs.
#[test]
fn when_no_font_is_found_pasted_outline_font_text_is_refused() {
    let mut ws = outline_workspace_with("outline-paste-none-found", Some(Arc::new(NoFonts)));
    let text = copy(&mut ws, OUTLINE, &["U7"]);
    let e = run(
        &mut ws,
        Some(OUTLINE),
        json!({"command": "paste", "text": text, "x": 150, "y": 60}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported, "{e:?}");
    assert!(e.message.contains("\"Lato\""), "{e:?}");
    assert!(e.message.contains("no font was found"), "{e:?}");
}

/// Duplicating outline-font text that has no glyphs (the file's fields cache none) is refused
/// without a font for it, whether there is no lookup or the lookup finds nothing.
#[test]
fn without_a_font_duplicated_outline_text_without_glyphs_is_refused() {
    let lookups: [(&str, Option<Arc<dyn FontResolver>>); 2] = [
        ("outline-duplicate-no-lookup", None),
        ("outline-duplicate-none-found", Some(Arc::new(NoFonts))),
    ];
    for (name, fonts) in lookups {
        let mut ws = outline_workspace_with(name, fonts);
        let fp = lf_api::resolve(demo(&ws), "U7").unwrap();
        let (_, field) = reference_field(demo(&ws), &fp);
        assert!(
            field.text.text.render_cache.is_none(),
            "{name}: the file caches none"
        );
        let e = run(
            &mut ws,
            Some(OUTLINE),
            json!({"command": "duplicate_items", "ids": ["U7"], "dx": 10, "dy": 0}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported, "{name}: {e:?}");
        assert!(e.message.contains("\"Lato\""), "{name}: {e:?}");
    }
}
