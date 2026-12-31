// Ported from KiCad: none (Leadframe's own tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `get_board_setup` and `set_board_setup`, the embedded files page.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{ApiError, ChangeSet, Command, Envelope, ErrorCode, Workspace};
use lf_commit::Origin;
use lf_conformance::oracle::{REQUIRE_ORACLE_VAR, find_cli_from_env, require_oracle_from_env};
use serde_json::{Value, json};

fn opened(name: &str) -> (Workspace, PathBuf) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/edits");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-embedded-files")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(src.join("empty.kicad_pcb"), dir.join("b.kicad_pcb")).unwrap();
    let ws = reopened(&dir);
    (ws, dir)
}

fn reopened(dir: &Path) -> Workspace {
    let mut ws = Workspace::new(dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "b.kicad_pcb"}),
    );
    ws
}

fn execute(ws: &mut Workspace, command: Value) -> Result<(Value, Option<ChangeSet>), ApiError> {
    let command: Command = serde_json::from_value(command).unwrap();
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
}

fn ok(ws: &mut Workspace, command: Value) -> Value {
    execute(ws, command)
        .map(|(v, _)| v)
        .unwrap_or_else(|e| panic!("{e:?}"))
}

fn page(ws: &mut Workspace) -> Value {
    ok(
        ws,
        json!({"command": "get_board_setup", "page": "embedded_files"}),
    )["fields"]
        .clone()
}

fn set(ws: &mut Workspace, fields: Value) -> Result<(Value, Option<ChangeSet>), ApiError> {
    execute(
        ws,
        json!({"command": "set_board_setup", "page": "embedded_files", "fields": fields}),
    )
}

fn saved(ws: &mut Workspace, dir: &Path) -> String {
    ok(ws, json!({"command": "save"}));
    std::fs::read_to_string(dir.join("b.kicad_pcb")).unwrap()
}

fn file(name: &str, data: &[u8]) -> Value {
    json!({"name": name, "data_base64": lf_pcb_io::encode_base64(data)})
}

/// The board's `embedded_files` block: the one at the board's own depth.
fn block(text: &str) -> &str {
    let start = text.find("\n\t(embedded_files").expect("a block") + 1;
    let end = text[start..].find("\n\t)").unwrap() + start + 3;
    &text[start..end]
}

/// Data of several zstd blocks: text that compresses, then bytes that don't.
fn large() -> Vec<u8> {
    let mut data: Vec<u8> = b"%PDF-1.7 datasheet line\n"
        .iter()
        .copied()
        .cycle()
        .take(300_000)
        .collect();
    let mut x = 0x2545_F491_4F6C_DD1D_u64;
    data.extend((0..200_000).map(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u8
    }));
    data
}

#[test]
fn an_added_file_saves_as_kicad_writes_it() {
    let (mut ws, dir) = opened("saves");
    assert_eq!(page(&mut ws), json!({"embed_fonts": false, "files": []}));
    let (big, small) = (large(), b"solid".to_vec());
    let (r, change) = set(
        &mut ws,
        json!({"files": [file("sheet.pdf", &big), file("part.STEP", &small),
                         file("frame.kicad_wks", b"(w)"), file("notes", b"n")]}),
    )
    .unwrap();
    assert_eq!(r["revision"], 1);
    assert!(change.unwrap().setup.unwrap().embedded.is_some());
    assert_eq!(
        page(&mut ws)["files"],
        json!([
            {"name": "frame.kicad_wks", "type": "worksheet", "size": 3},
            {"name": "notes", "type": "other", "size": 1},
            {"name": "part.STEP", "type": "model", "size": 5},
            {"name": "sheet.pdf", "type": "datasheet", "size": big.len()},
        ])
    );
    let ours = saved(&mut ws, &dir);
    // What is read back is what was given.
    let board = lf_pcb_io::read_board(&ours).unwrap();
    assert_eq!(
        lf_pcb_io::embedded_file_content(&board.embedded_files["sheet.pdf"]),
        Some(big)
    );

    // One undo step.
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws)["files"], json!([]));
    ok(&mut ws, json!({"command": "redo"}));
    assert_eq!(page(&mut ws)["files"].as_array().unwrap().len(), 4);

    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!("skipped: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)");
        return;
    };
    let out = std::process::Command::new(cli)
        .args(["pcb", "upgrade", "--force"])
        .arg(dir.join("b.kicad_pcb"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "kicad-cli pcb upgrade failed ({}): {}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let theirs = std::fs::read_to_string(dir.join("b.kicad_pcb")).unwrap();
    assert_eq!(block(&theirs), block(&ours));
}

#[test]
fn removing_a_file_drops_it() {
    let (mut ws, dir) = opened("removing");
    set(
        &mut ws,
        json!({"files": [file("a.txt", b"a"), file("b.txt", b"b")]}),
    )
    .unwrap();
    set(&mut ws, json!({"files": [{"name": "b.txt"}]})).unwrap();
    assert_eq!(
        page(&mut ws)["files"],
        json!([{"name": "b.txt", "type": "other", "size": 1}])
    );
    let text = saved(&mut ws, &dir);
    assert!(!text.contains("a.txt"));
    assert!(text.contains("b.txt"));
    // Keeping them all changes nothing.
    let revision = ok(&mut ws, json!({"command": "board_summary"}))["revision"].clone();
    let (r, change) = set(&mut ws, json!({"files": [{"name": "b.txt"}]})).unwrap();
    assert_eq!(r["revision"], revision);
    assert!(change.is_none());
    set(&mut ws, json!({"files": []})).unwrap();
    assert!(!saved(&mut ws, &dir).contains("(embedded_files"));
}

#[test]
fn embed_fonts_sets_the_flag() {
    let (mut ws, dir) = opened("fonts");
    let font = json!({"name": "a.ttf", "data_base64": lf_pcb_io::encode_base64(b"font")});
    set(
        &mut ws,
        json!({"embed_fonts": true, "files": [font, file("b.txt", b"b")]}),
    )
    .unwrap();
    assert_eq!(page(&mut ws)["embed_fonts"], json!(true));
    let text = saved(&mut ws, &dir);
    assert!(text.contains("(embedded_fonts yes)"));
    assert!(text.contains("a.ttf"));
    // Unticking the box takes the font files out, as the panel's click does.
    set(&mut ws, json!({"embed_fonts": false})).unwrap();
    assert_eq!(page(&mut ws)["embed_fonts"], json!(false));
    assert_eq!(
        page(&mut ws)["files"],
        json!([{"name": "b.txt", "type": "other", "size": 1}])
    );
    assert!(saved(&mut ws, &dir).contains("(embedded_fonts no)"));
}

#[test]
fn bad_files_are_refused_with_kicads_messages() {
    let (mut ws, _) = opened("bad");
    set(&mut ws, json!({"files": [file("a.txt", b"a")]})).unwrap();
    let refused = |ws: &mut Workspace, fields: Value| {
        let e = set(ws, fields).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        e.message
    };
    let already = "A file named 'a.txt' is already embedded, but the file on disk has \
                   different content.";
    let m = refused(
        &mut ws,
        json!({"files": [{"name": "a.txt"}, file("a.txt", b"other")]}),
    );
    assert!(m.contains(already), "{m}");
    let m = refused(
        &mut ws,
        json!({"files": [file("a.txt", b"x"), file("a.txt", b"y")]}),
    );
    assert!(m.contains(already), "{m}");
    let m = refused(&mut ws, json!({"files": [file("empty.txt", b"")]}));
    assert!(m.contains("Failed to add file 'empty.txt'."), "{m}");
    let m = refused(&mut ws, json!({"files": [file("a/b.txt", b"b")]}));
    assert!(m.contains("Failed to add file 'a/b.txt'."), "{m}");
    let m = refused(
        &mut ws,
        json!({"files": [{"name": "c", "data_base64": "not base64"}]}),
    );
    assert!(m.contains("Failed to add file 'c'."), "{m}");
    refused(&mut ws, json!({"files": [{"name": "missing"}]}));
    refused(
        &mut ws,
        json!({"files": [{"name": "a.txt", "type": "font"}]}),
    );
    refused(
        &mut ws,
        json!({"files": [{"name": "d", "type": "sound", "data_base64": "ZA=="}]}),
    );
    refused(&mut ws, json!({"embed_fonts": "yes"}));
    // The same content under a name that is kept is the file already there.
    let (r, change) = set(
        &mut ws,
        json!({"files": [{"name": "a.txt"}, file("a.txt", b"a")]}),
    )
    .unwrap();
    assert_eq!(r["revision"], 1);
    assert!(change.is_none());
    // A new file of a name that isn't kept takes the old one's place.
    set(&mut ws, json!({"files": [file("a.txt", b"longer")]})).unwrap();
    assert_eq!(page(&mut ws)["files"][0]["size"], 6);
}

/// The saved board with the first footprint holding `a.txt` too, its board block kept or not.
fn with_footprint_file(dir: &Path, board_keeps_it: bool) -> Workspace {
    let path = dir.join("b.kicad_pcb");
    let text = std::fs::read_to_string(&path).unwrap();
    let files = block(&text).to_string();
    let mut text = if board_keeps_it {
        text
    } else {
        text.replace(&format!("{files}\n"), "")
    };
    let at = text.find("\n\t(footprint ").unwrap() + 1;
    let at = at + text[at..].find('\n').unwrap() + 1;
    text.insert_str(at, &format!("{files}\n"));
    std::fs::write(&path, text).unwrap();
    reopened(dir)
}

fn footprint_board(name: &str, board_keeps_it: bool) -> (Workspace, PathBuf) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos/pic_programmer");
    let (_, dir) = opened(name);
    std::fs::copy(
        src.join("pic_programmer.kicad_pcb"),
        dir.join("b.kicad_pcb"),
    )
    .unwrap();
    let mut ws = reopened(&dir);
    set(&mut ws, json!({"files": [file("a.txt", b"a")]})).unwrap();
    saved(&mut ws, &dir);
    (with_footprint_file(&dir, board_keeps_it), dir)
}

#[test]
fn a_file_footprints_hold_leaves_them_too() {
    let (mut ws, dir) = footprint_board("held", true);
    assert_eq!(
        page(&mut ws)["files"],
        json!([{"name": "a.txt", "type": "other", "size": 1, "in_footprints": true}])
    );
    set(&mut ws, json!({"files": []})).unwrap();
    assert_eq!(page(&mut ws)["files"], json!([]));
    assert!(!saved(&mut ws, &dir).contains("a.txt"));
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws)["files"][0]["in_footprints"], json!(true));
}

/// The footprint still holds the old content until the board is read again, as in KiCad: the
/// save writes the board's, and it reads back as a board that can be saved.
#[test]
fn a_replaced_file_footprints_hold_saves_and_reads_back() {
    let (mut ws, dir) = footprint_board("replaced", true);
    set(&mut ws, json!({"files": [file("a.txt", b"longer")]})).unwrap();
    saved(&mut ws, &dir);
    let mut ws = reopened(&dir);
    assert_eq!(page(&mut ws)["files"][0]["size"], 6);
    saved(&mut ws, &dir);
}

#[test]
fn footprints_keep_the_file_when_asked_to() {
    let (mut ws, dir) = footprint_board("kept", true);
    set(
        &mut ws,
        json!({"files": [], "delete_from_footprints": false}),
    )
    .unwrap();
    assert_eq!(
        page(&mut ws)["files"],
        json!([{"name": "a.txt", "type": "other", "size": 1, "inherited": true,
                "in_footprints": true}])
    );
    // KiCad writes a footprint's file in the board's block.
    assert!(saved(&mut ws, &dir).contains("\n\t(embedded_files"));
}

#[test]
fn a_footprints_own_file_stays() {
    let (mut ws, _) = footprint_board("inherited", false);
    assert_eq!(page(&mut ws)["files"][0]["inherited"], json!(true));
    // Listed or left out, it isn't the board's to change.
    for files in [json!([{"name": "a.txt"}]), json!([])] {
        let (_, change) = set(&mut ws, json!({"files": files})).unwrap();
        assert!(change.is_none());
    }
    assert_eq!(page(&mut ws)["files"][0]["inherited"], json!(true));
    let e = set(&mut ws, json!({"files": [file("a.txt", b"z")]})).unwrap_err();
    assert!(e.message.contains("is already embedded"), "{}", e.message);
}
