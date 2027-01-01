// Ported from KiCad: qa/tests/pcbnew/test_exchange_pad_changes.cpp (EXCHANGE_PAD_CHANGES_FIXTURE, PadMoveIsCounted, SharedPadNumbersPairByPosition) @ 97647cd
// Deliberate differences: the `exchange_footprints` tests after the two ported ones are Leadframe's own, run through the public interface on a board and library written here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `exchange_footprints`: Update Footprints from Library and Change Footprints, and
//! `compare_pads`, the pad changes an update reports.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lf_api::{Command, Envelope, ErrorCode, Workspace};
use lf_board::footprint_parity::{PadChangeSummary, compare_pads};
use lf_board::{Board, BoardItem, ItemId};
use lf_commit::Origin;
use lf_geom::{EdaAngle, FlipDirection, Vector2I};
use lf_library::{Libraries, LibraryConfig};
use serde_json::{Value, json};

fn qa_data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data/pcbnew")
}

/// `EXCHANGE_PAD_CHANGES_FIXTURE::load`.
fn load(name: &str) -> (Board, ItemId) {
    let path = qa_data().join(format!("exchange_pad_changes.pretty/{name}.kicad_mod"));
    let board = lf_pcb_io::read_footprint(&std::fs::read_to_string(path).unwrap()).unwrap();
    let id = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Footprint(_)).then_some(*id))
        .unwrap();
    (board, id)
}

/// `placeOnBack`: placement on the board must never read as a pad change.
fn place_on_back(name: &str) -> (Board, ItemId) {
    let (mut board, id) = load(name);
    let at = Vector2I::new(25_400_000, 12_700_000);
    board.set_footprint_position(&id, at).unwrap();
    board
        .set_footprint_orientation(&id, EdaAngle::ANGLE_90)
        .unwrap();
    board
        .flip_footprint(&id, at, FlipDirection::LeftRight)
        .unwrap();
    (board, id)
}

// Rev 1 is the 10.16 mm pitch footprint; Rev 2 is the 7.62 mm one, with pad 2 moved.
#[test]
fn pad_move_is_counted() {
    let (rev1, rev1_id) = load("R_Axial_DIN0207_L6.3mm_D2.5mm_P10.16mm_Horizontal");
    let (rev2, rev2_id) = load("R_Axial_DIN0207_L6.3mm_D2.5mm_P7.62mm_Horizontal");
    let (placed, id) = place_on_back("R_Axial_DIN0207_L6.3mm_D2.5mm_P10.16mm_Horizontal");

    assert!(!compare_pads(&placed, &id, &rev1, &rev1_id).any());
    assert_eq!(
        compare_pads(&placed, &id, &rev2, &rev2_id),
        PadChangeSummary {
            moved: 1,
            added: 0,
            removed: 0
        }
    );
}

// Thermal vias reuse the exposed pad's number and the paste pads have none.
#[test]
fn shared_pad_numbers_pair_by_position() {
    let (plain, plain_id) = load("HSOP-8-1EP_3.9x4.9mm_P1.27mm_EP2.3x2.3mm");
    let (vias, vias_id) = load("HSOP-8-1EP_3.9x4.9mm_P1.27mm_EP2.3x2.3mm_ThermalVias");
    let (placed, id) = place_on_back("HSOP-8-1EP_3.9x4.9mm_P1.27mm_EP2.3x2.3mm");

    assert!(!compare_pads(&placed, &id, &plain, &plain_id).any());
    assert_eq!(
        compare_pads(&placed, &id, &vias, &vias_id),
        PadChangeSummary {
            moved: 0,
            added: 5,
            removed: 0
        }
    );
}

/// A library footprint with two 1 mm square pads, `1` at `one` and `2` at `two`, a third pad
/// `3` at `three` if given, a silkscreen line and the two mandatory text fields.
fn footprint_text(
    name: &str,
    reference: &str,
    one: (f64, f64),
    two: (f64, f64),
    three: Option<(f64, f64)>,
    nets: bool,
    extra: &str,
) -> String {
    let pad = |n: &str, (x, y): (f64, f64), net: &str| {
        let net = if nets && !net.is_empty() {
            format!(" (net \"{net}\")")
        } else {
            String::new()
        };
        format!(
            "\t(pad \"{n}\" smd rect (at {x} {y}) (size 1 1) (layers \"F.Cu\" \"F.Paste\" \"F.Mask\"){net})\n"
        )
    };
    let mut pads = pad("1", one, "SIG") + &pad("2", two, "GND");
    if let Some(at) = three {
        pads += &pad("3", at, "");
    }
    format!(
        r#"(footprint "{name}"
	(layer "F.Cu")
	(property "Reference" "{reference}" (at 0 -2 0) (layer "F.SilkS")
		(effects (font (size 1 1) (thickness 0.15))))
	(property "Value" "{name}" (at 0 2 0) (layer "F.Fab")
		(effects (font (size 1 1) (thickness 0.15))))
	(attr smd)
	(fp_line (start -1 -1) (end 1 -1) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
{extra}{pads})
"#
    )
}

/// A board footprint: the library text with its lib id, a UUID, a position and pad nets.
fn on_board(text: &str, lib_id: &str, uuid: &str, x: f64) -> String {
    let body = text
        .trim_end()
        .strip_suffix(')')
        .unwrap()
        .split_once('\n')
        .unwrap()
        .1;
    format!("\t(footprint \"{lib_id}\"\n\t(uuid \"{uuid}\")\n\t(at {x} 100)\n{body}\n\t)\n")
}

/// A workspace holding a board of three footprints and a fixture library `Fix`, in
/// `target/tmp`. R1 matches its library footprint `R_A`; R2's library footprint `R_B` has
/// pad 2 moved and a pad 3 added; R3 names a footprint the library hasn't got. `R_C` is `R_A`
/// with its anchor on pad 1, and `R_Swapped` has the pads' numbers the other way round. Two
/// more libraries, `Lib10` and `lib9`, each hold an `R_N`: with two pads in `lib9`, three in
/// `Lib10`.
fn opened(name: &str) -> (Workspace, PathBuf) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-exchange")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let lib = dir.join("fix.pretty");
    std::fs::create_dir_all(&lib).unwrap();
    let r_a = footprint_text("R_A", "REF**", (-1.0, 0.0), (1.0, 0.0), None, false, "");
    let r_b = footprint_text(
        "R_B",
        "REF**",
        (-1.0, 0.0),
        (1.5, 0.0),
        Some((0.0, 1.5)),
        false,
        "",
    );
    let r_c = footprint_text("R_C", "REF**", (0.0, 0.0), (2.0, 0.0), None, false, "");
    let r_swapped = footprint_text(
        "R_Swapped",
        "REF**",
        (1.0, 0.0),
        (-1.0, 0.0),
        None,
        false,
        "",
    );
    for (file, text) in [
        ("R_A", &r_a),
        ("R_B", &r_b),
        ("R_C", &r_c),
        ("R_Swapped", &r_swapped),
    ] {
        std::fs::write(lib.join(format!("{file}.kicad_mod")), text).unwrap();
    }

    for (nickname, three) in [("Lib10", Some((0.0, 1.5))), ("lib9", None)] {
        let folder = dir.join(format!("{nickname}.pretty"));
        std::fs::create_dir_all(&folder).unwrap();
        let text = footprint_text("R_N", "REF**", (-1.0, 0.0), (1.0, 0.0), three, false, "");
        std::fs::write(folder.join("R_N.kicad_mod"), text).unwrap();
    }

    let r1 = footprint_text("R_A", "R1", (-1.0, 0.0), (1.0, 0.0), None, true, "");
    let r2 = footprint_text("R_B", "R2", (-1.0, 0.0), (1.0, 0.0), None, true, "");
    let r3 = footprint_text("Gone", "R3", (-1.0, 0.0), (1.0, 0.0), None, true, "");
    let board = format!(
        r#"(kicad_pcb
	(version 20261031)
	(generator "pcbnew")
	(generator_version "11.0")
	(general (thickness 1.6) (legacy_teardrops no))
	(paper "A4")
	(layers
		(0 "F.Cu" signal)
		(2 "B.Cu" signal)
		(1 "F.Mask" user)
		(3 "B.Mask" user)
		(5 "F.SilkS" user "F.Silkscreen")
		(7 "B.SilkS" user "B.Silkscreen")
		(13 "F.Paste" user)
		(15 "B.Paste" user)
		(25 "Edge.Cuts" user)
		(35 "F.Fab" user)
		(33 "B.Fab" user)
	)
	(setup (pad_to_mask_clearance 0))
	(net 0 "")
	(net 1 "SIG")
	(net 2 "GND")
{}{}{})
"#,
        on_board(
            &r1,
            "Fix:R_A",
            "00000000-0000-4000-8000-000000000001",
            100.0
        ),
        on_board(
            &r2,
            "Fix:R_B",
            "00000000-0000-4000-8000-000000000002",
            110.0
        ),
        on_board(
            &r3,
            "Fix:Gone",
            "00000000-0000-4000-8000-000000000003",
            120.0
        ),
    );
    std::fs::write(dir.join("board.kicad_pcb"), board).unwrap();

    let settings = dir.join("settings");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(
        settings.join("fp-lib-table"),
        format!(
            "(fp_lib_table\n\t(version 7)\n\t(lib (name \"Fix\") (type \"KiCad\") (uri \"{}\") (options \"\") (descr \"\"))\n\t(lib (name \"Lib10\") (type \"KiCad\") (uri \"{}\") (options \"\") (descr \"\"))\n\t(lib (name \"lib9\") (type \"KiCad\") (uri \"{}\") (options \"\") (descr \"\"))\n)\n",
            lib.display(),
            dir.join("Lib10.pretty").display(),
            dir.join("lib9.pretty").display()
        ),
    )
    .unwrap();
    let mut ws = Workspace::new(&dir);
    ws.set_libraries(Arc::new(Libraries::new(LibraryConfig {
        settings_dir: Some(settings),
        install_footprint_dir: None,
        template_dir: None,
        env: Default::default(),
        notice: None,
    })));
    run(
        &mut ws,
        json!({"command": "open_board", "path": "board.kicad_pcb"}),
    )
    .unwrap();
    (ws, dir)
}

fn run(ws: &mut Workspace, command: Value) -> Result<Value, lf_api::ApiError> {
    let command: Command = serde_json::from_value(command).unwrap();
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
    .map(|(v, _)| v)
}

fn exchange(ws: &mut Workspace, args: Value) -> Result<Value, lf_api::ApiError> {
    let mut command = json!({"command": "exchange_footprints"});
    command
        .as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    run(ws, command)
}

fn footprint(ws: &mut Workspace, id: &str) -> Value {
    run(ws, json!({"command": "get_item", "id": id})).unwrap()["footprint"].clone()
}

/// Each pad's number with its net, or `""` for none.
fn pad_nets(fp: &Value) -> Vec<(String, String)> {
    fp["pads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["number"].as_str().unwrap().to_string(),
                p["net"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

fn saved(ws: &Workspace) -> String {
    lf_pcb_io::write_board(&ws.documents()[0].board).unwrap()
}

#[test]
fn update_leaves_a_footprint_that_matches_its_library_alone() {
    let (mut ws, _dir) = opened("unchanged");
    let before = ws.documents()[0].revision();
    let text = saved(&ws);
    let r = exchange(&mut ws, json!({"mode": "update", "match": {"ids": ["R1"]}})).unwrap();
    assert_eq!(
        r["footprints"],
        json!([{
            "id": "00000000-0000-4000-8000-000000000001",
            "reference": "R1",
            "from": "Fix:R_A",
            "to": "Fix:R_A",
            "status": "unchanged",
            "shifted": false,
            "pads": {"moved": 0, "added": 0, "removed": 0}
        }])
    );
    assert_eq!(r["revision"], before);
    assert_eq!(ws.documents()[0].revision(), before);
    assert_eq!(saved(&ws), text);
}

#[test]
fn a_missing_library_footprint_is_reported_and_the_rest_go_ahead() {
    let (mut ws, _dir) = opened("missing");
    let before = ws.documents()[0].revision();
    let r = exchange(
        &mut ws,
        json!({"mode": "update", "match": {"reference": "r*"}}),
    )
    .unwrap();
    let footprints = r["footprints"].as_array().unwrap();
    // KiCad's order: the board's footprints last first.
    let listed: Vec<(&str, &str)> = footprints
        .iter()
        .map(|f| {
            (
                f["reference"].as_str().unwrap(),
                f["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [("R3", "not_found"), ("R2", "updated"), ("R1", "unchanged")]
    );
    assert_eq!(
        footprints[1]["pads"],
        json!({"moved": 1, "added": 1, "removed": 0})
    );
    assert!(footprints[0].get("pads").is_none());
    assert_eq!(r["revision"], before + 1);
    // R3 is left as it was.
    assert_eq!(footprint(&mut ws, "R3")["lib_id"], "Fix:Gone");
}

#[test]
fn a_dry_run_gives_the_same_footprints_and_changes_nothing() {
    let (mut ws, _dir) = opened("dry-run");
    let before = ws.documents()[0].revision();
    let was = footprint(&mut ws, "R2");
    let args = json!({"mode": "update", "match": {"reference": "r*"}});
    let mut dry = args.clone();
    dry["dry_run"] = json!(true);
    let preview = exchange(&mut ws, dry).unwrap();
    assert!(preview.get("revision").is_none(), "{preview}");
    assert_eq!(ws.documents()[0].revision(), before);
    assert_eq!(footprint(&mut ws, "R2"), was);
    let done = exchange(&mut ws, args).unwrap();
    assert_eq!(preview["footprints"], done["footprints"]);
    assert_eq!(
        preview["footprints"][1]["pads"],
        json!({"moved": 1, "added": 1, "removed": 0})
    );
    assert_eq!(done["revision"], before + 1);
}

#[test]
fn a_dry_run_cant_go_in_a_batch() {
    let (mut ws, _dir) = opened("dry-run-batch");
    let step = json!({"command": "exchange_footprints", "mode": "update",
        "match": {"all": true}, "dry_run": true});
    let e = run(&mut ws, json!({"command": "batch", "commands": [step]})).unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{}", e.message);
    assert!(
        e.message.contains("dry_run: true changes nothing"),
        "{}",
        e.message
    );
}

#[test]
fn pad_nets_follow_kicads_matching_when_pads_change() {
    for match_pad_positions in [false, true] {
        let (mut ws, _dir) = opened(&format!("nets-{match_pad_positions}"));
        let r = exchange(
            &mut ws,
            json!({"mode": "update", "match": {"ids": ["R2"]},
                   "match_pad_positions": match_pad_positions}),
        )
        .unwrap();
        assert_eq!(r["footprints"][0]["status"], "updated");
        // Pad 1 and pad 2 keep their nets by number; pad 3 is new and has none.
        let fp = footprint(&mut ws, "R2");
        let mut nets = pad_nets(&fp);
        nets.sort();
        assert_eq!(
            nets,
            [
                ("1".into(), "SIG".into()),
                ("2".into(), "GND".into()),
                ("3".into(), String::new())
            ],
            "match_pad_positions {match_pad_positions}"
        );
    }

    // Pads swapped in the library keep their nets by number.
    let (mut ws, _dir) = opened("nets-swapped");
    exchange(
        &mut ws,
        json!({"mode": "change", "match": {"ids": ["R1"]}, "new_lib_id": "Fix:R_Swapped"}),
    )
    .unwrap();
    let fp = footprint(&mut ws, "R1");
    assert_eq!(fp["lib_id"], "Fix:R_Swapped");
    let mut nets = pad_nets(&fp);
    nets.sort();
    assert_eq!(
        nets,
        [("1".into(), "SIG".into()), ("2".into(), "GND".into())]
    );

    // A moved anchor: matching pad positions shifts the footprint so its pads stay put.
    for (match_pad_positions, x, shifted) in [(true, 99.0, true), (false, 100.0, false)] {
        let (mut ws, _dir) = opened(&format!("shift-{match_pad_positions}"));
        let r = exchange(
            &mut ws,
            json!({"mode": "change", "match": {"lib_id": "Fix:R_A"}, "new_lib_id": "Fix:R_C",
                   "match_pad_positions": match_pad_positions}),
        )
        .unwrap();
        assert_eq!(r["footprints"][0]["shifted"], shifted);
        let fp = footprint(&mut ws, "R1");
        assert_eq!(fp["position_mm"], json!({"x": x, "y": 100.0}));
    }
}

/// A library pad left without a match takes the pin, and so the net, of the old pad with its
/// number, as KiCad's `ExchangeFootprint` does: the closest pad may be another pin, but pads
/// that share a number are always the same pin.
#[test]
fn an_unmatched_pad_takes_the_net_of_the_old_pad_with_its_number() {
    let (mut ws, dir) = opened("nets-shared-number");
    let text = footprint_text(
        "R_Two2",
        "REF**",
        (-1.0, 0.0),
        (1.0, 0.0),
        Some((1.0, 1.5)),
        false,
        "",
    )
    .replace("(pad \"3\"", "(pad \"2\"");
    std::fs::write(dir.join("fix.pretty/R_Two2.kicad_mod"), text).unwrap();
    exchange(
        &mut ws,
        json!({"mode": "change", "match": {"ids": ["R1"]}, "new_lib_id": "Fix:R_Two2"}),
    )
    .unwrap();
    let mut nets = pad_nets(&footprint(&mut ws, "R1"));
    nets.sort();
    assert_eq!(
        nets,
        [
            ("1".into(), "SIG".into()),
            ("2".into(), "GND".into()),
            ("2".into(), "GND".into())
        ]
    );
}

#[test]
fn change_mode_without_new_lib_id_is_invalid_argument() {
    let (mut ws, _dir) = opened("invalid");
    let e = exchange(&mut ws, json!({"mode": "change", "match": {"all": true}})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    let e = exchange(
        &mut ws,
        json!({"mode": "update", "match": {"all": true}, "new_lib_id": "Fix:R_A"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    let e = exchange(
        &mut ws,
        json!({"mode": "update", "match": {"all": true, "reference": "R1"}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    let e = exchange(&mut ws, json!({"mode": "swap", "match": {"all": true}})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
}

#[test]
fn an_exchange_is_one_undo_step() {
    let (mut ws, _dir) = opened("undo");
    let before = ws.documents()[0].revision();
    let text = saved(&ws);
    let r = exchange(
        &mut ws,
        json!({"mode": "change", "match": {"value": "R_*"}, "new_lib_id": "Fix:R_B"}),
    )
    .unwrap();
    assert_eq!(r["revision"], before + 1);
    assert_eq!(r["footprints"].as_array().unwrap().len(), 2);
    assert_ne!(saved(&ws), text);
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(saved(&ws), text);
}

// `LoadFootprintWithOptionalNickname`: an ID with no nickname is looked for in each library in
// `GetLibraryNames` order (`StrNumSort`, case ignored: `lib9` before `Lib10`), and the footprint
// takes the nickname of the library it came from.
#[test]
fn an_id_without_a_nickname_takes_the_library_it_was_found_in() {
    let (mut ws, _dir) = opened("nickname");
    let r = exchange(
        &mut ws,
        json!({"mode": "change", "match": {"ids": ["R1"]}, "new_lib_id": "R_N"}),
    )
    .unwrap();
    assert_eq!(r["footprints"][0]["from"], "Fix:R_A");
    assert_eq!(r["footprints"][0]["to"], "lib9:R_N");
    assert_eq!(r["footprints"][0]["status"], "updated");
    let fp = footprint(&mut ws, "R1");
    assert_eq!(fp["lib_id"], "lib9:R_N");
    assert_eq!(fp["pads"].as_array().unwrap().len(), 2);
    assert!(saved(&ws).contains("(footprint \"lib9:R_N\""));

    // A name no library has is not found, and keeps the ID it was given.
    let r = exchange(
        &mut ws,
        json!({"mode": "change", "match": {"ids": ["R2"]}, "new_lib_id": "Nowhere"}),
    )
    .unwrap();
    assert_eq!(r["footprints"][0]["status"], "not_found");
    assert_eq!(r["footprints"][0]["to"], "Nowhere");
}

// `ComputeFootprintShift`: the realigner's translation is in the library frame, so it turns
// with the existing footprint (`GetRotated( translation, orientation )`) before it moves it.
#[test]
fn the_shift_turns_with_a_rotated_footprint() {
    let (mut ws, _dir) = opened("shift-rotated");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R1"], "properties": {"Orientation": 90}}),
    )
    .unwrap();
    let r = exchange(
        &mut ws,
        json!({"mode": "change", "match": {"ids": ["R1"]}, "new_lib_id": "Fix:R_C"}),
    )
    .unwrap();
    assert_eq!(r["footprints"][0]["shifted"], true);
    let fp = footprint(&mut ws, "R1");
    // The translation (-1, 0) mm turned by 90°: (0, 1) mm, so the pads stay at (100, 101)
    // and (100, 99).
    assert_eq!(fp["position_mm"], json!({"x": 100.0, "y": 101.0}));
    assert_eq!(fp["rotation_deg"], 90.0);
}

/// `R_A` with a silkscreen text in Lato that has no glyphs, as `R_Logo`.
fn logo_footprint() -> String {
    footprint_text(
        "R_Logo",
        "REF**",
        (-1.0, 0.0),
        (1.0, 0.0),
        None,
        false,
        "\t(fp_text user \"LOGO\" (at 0 1 0) (layer \"F.SilkS\")\n\t\t(effects (font (face \"Lato\") (size 1 1) (thickness 0.15))))\n",
    )
}

/// A lookup that finds nothing, as the server's does where fontconfig can't be opened.
struct NoFonts;

impl lf_board::FontResolver for NoFonts {
    fn resolve(
        &self,
        _: &str,
        _: bool,
        _: bool,
        _: &lf_board::EmbeddedFiles,
    ) -> Option<Arc<lf_board::DynOutlineFont>> {
        None
    }
}

/// A library footprint whose outline-font text has no glyphs is refused without a font for
/// it, as `place_footprint` refuses it, and the board is left as it was. It isn't reported
/// `not_found`.
#[test]
fn without_a_font_an_exchange_bringing_outline_text_without_glyphs_is_refused() {
    let lookups: [(&str, Option<Arc<dyn lf_board::FontResolver>>); 2] = [
        ("logo-no-lookup", None),
        ("logo-none-found", Some(Arc::new(NoFonts))),
    ];
    for (name, fonts) in lookups {
        let (mut ws, dir) = opened(name);
        std::fs::write(dir.join("fix.pretty/R_Logo.kicad_mod"), logo_footprint()).unwrap();
        if let Some(fonts) = fonts {
            ws.set_fonts(fonts);
        }
        let before = ws.documents()[0].revision();
        let text = saved(&ws);
        let e = exchange(
            &mut ws,
            json!({"mode": "change", "match": {"ids": ["R1"]}, "new_lib_id": "Fix:R_Logo"}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported, "{name}: {e:?}");
        assert!(e.message.contains("\"Lato\""), "{name}: {e:?}");
        assert_eq!(ws.documents()[0].revision(), before, "{name}");
        assert_eq!(saved(&ws), text, "{name}");
    }
}

/// A library Value in Lato without glyphs needs no font when the exchange keeps the board's
/// text effects: the Value takes the board's stroke font, so the exchange goes through.
#[test]
fn without_fonts_an_exchange_keeping_the_boards_text_effects_goes_through() {
    let (mut ws, dir) = opened("lato-value-kept");
    let lato = footprint_text(
        "R_LatoValue",
        "REF**",
        (-1.0, 0.0),
        (1.0, 0.0),
        None,
        false,
        "",
    )
    .replace(
        "\"R_LatoValue\" (at 0 2 0) (layer \"F.Fab\")\n\t\t(effects (font (size",
        "\"R_LatoValue\" (at 0 2 0) (layer \"F.Fab\")\n\t\t(effects (font (face \"Lato\") (size",
    );
    assert!(lato.contains("Lato"));
    std::fs::write(dir.join("fix.pretty/R_LatoValue.kicad_mod"), lato).unwrap();
    let r = exchange(
        &mut ws,
        json!({
            "mode": "change",
            "match": {"ids": ["R1"]},
            "new_lib_id": "Fix:R_LatoValue",
            "reset_text_effects": false
        }),
    )
    .unwrap();
    assert_eq!(r["footprints"][0]["status"], "updated", "{r}");
    assert!(r.get("fonts_used").is_none(), "{r}");
    assert!(!saved(&ws).contains("(face \"Lato\")"));
}

/// With fonts, the library's outline-font text is laid out in the exchange's commit and the
/// report names the font.
#[test]
fn an_exchange_lays_out_the_library_footprints_outline_text() {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return;
    }
    let (mut ws, dir) = opened("logo-fonts");
    std::fs::write(dir.join("fix.pretty/R_Logo.kicad_mod"), logo_footprint()).unwrap();
    ws.set_fonts(Arc::new(lf_font::SystemFonts::new()));
    let r = exchange(
        &mut ws,
        json!({"mode": "change", "match": {"ids": ["R1"]}, "new_lib_id": "Fix:R_Logo"}),
    )
    .unwrap();
    assert_eq!(r["footprints"][0]["status"], "updated", "{r}");
    assert_eq!(r["fonts_used"]["Lato"], "Lato", "{r}");
    let board = &ws.documents()[0].board;
    let logo = board
        .items()
        .find_map(|(_, item)| match item {
            BoardItem::Text(t) if t.text.text == "LOGO" => Some(t.clone()),
            _ => None,
        })
        .expect("the logo text");
    assert!(logo.text.render_cache.is_some());
}
