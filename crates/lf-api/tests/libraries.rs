// Ported from KiCad: none (Leadframe's own tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `list_libraries`: the rows KiCad would load, from a fixture configuration, never the real one.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lf_api::{Command, Envelope, Workspace};
use lf_commit::Origin;
use lf_library::{Libraries, LibraryConfig};
use serde_json::{Value, json};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn lib(name: &str, kind: &str, uri: &str, marker: &str) -> String {
    format!(
        "\t(lib (name \"{name}\") (type \"{kind}\") (uri \"{uri}\") (options \"\") (descr \"{name} footprints\"){marker})\n"
    )
}

fn table(rows: &[String]) -> String {
    format!("(fp_lib_table\n\t(version 7)\n{})\n", rows.concat())
}

/// A workspace with the `nets` fixture board, a global table and a project table in
/// `target/tmp`, and the libraries pointed at them.
fn opened(name: &str) -> (Workspace, PathBuf) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-libraries")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("nets.{ext}");
        std::fs::copy(src.join(&file), dir.join(&file)).unwrap();
    }

    let footprints = dir.join("kicad/footprints");
    for present in ["Device.pretty", "Connector.pretty"] {
        std::fs::create_dir_all(footprints.join(present)).unwrap();
    }
    std::fs::create_dir_all(dir.join("local.pretty")).unwrap();

    let settings = dir.join("kicad/settings");
    write(
        &settings.join("fp-lib-table"),
        &table(&[
            lib(
                "Device",
                "KiCad",
                "${KICAD10_FOOTPRINT_DIR}/Device.pretty",
                "",
            ),
            lib("Group", "Table", "group-table", ""),
            lib(
                "Connector",
                "KiCad",
                "${KICAD10_FOOTPRINT_DIR}/Connector.pretty",
                "",
            ),
            lib("Old", "Eagle", "/old.lbr", " (disabled)"),
        ]),
    );
    write(
        &settings.join("group-table"),
        &table(&[
            lib(
                "Nested_A",
                "KiCad",
                "${KICAD10_FOOTPRINT_DIR}/Nested_A.pretty",
                "",
            ),
            lib(
                "Nested_B",
                "KiCad",
                "${KICAD10_FOOTPRINT_DIR}/Device.pretty",
                "",
            ),
        ]),
    );
    write(
        &dir.join("fp-lib-table"),
        &table(&[
            lib("Device", "KiCad", "${KIPRJMOD}/local.pretty", ""),
            lib("Mine", "KiCad", "${KIPRJMOD}/mine.pretty", " (hidden)"),
        ]),
    );

    let mut ws = Workspace::new(&dir);
    ws.set_libraries(Arc::new(Libraries::new(LibraryConfig {
        settings_dir: Some(settings),
        install_footprint_dir: Some(footprints),
        template_dir: None,
        env: Default::default(),
    })));
    run(
        &mut ws,
        json!({"command": "open_board", "path": "nets.kicad_pcb"}),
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

#[test]
fn list_libraries_merges_the_tables_in_kicads_order() {
    let (mut ws, dir) = opened("order");
    let before = ws.documents()[0].revision();
    let list = run(&mut ws, json!({"command": "list_libraries"})).unwrap();
    let rows = list["libraries"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    // Global rows in table order with the nested table expanded in place, then the project
    // rows that weren't listed already.
    assert_eq!(
        names,
        ["Device", "Nested_A", "Nested_B", "Connector", "Old", "Mine"]
    );

    // The project's Device hides the global one, and keeps its place.
    assert_eq!(rows[0]["scope"], "project");
    assert_eq!(rows[0]["uri"], "${KIPRJMOD}/local.pretty");
    assert_eq!(rows[0]["type"], "KiCad");
    assert_eq!(rows[0]["loads"], true);
    assert_eq!(rows[0]["enabled"], true);
    assert_eq!(rows[0]["description"], "Device footprints");
    assert!(rows[0].get("error").is_none());

    // A global row whose folder is there loads through the versioned fallback; one whose folder
    // is missing says so.
    assert_eq!(rows[3]["scope"], "global");
    assert_eq!(rows[3]["loads"], true);
    assert_eq!(rows[1]["loads"], false);
    let missing = dir.join("kicad/footprints/Nested_A.pretty");
    assert_eq!(
        rows[1]["error"],
        format!("Footprint library '{}' not found.", missing.display())
    );

    // A disabled Eagle row isn't enabled and doesn't load, and isn't an error.
    assert_eq!(rows[4]["enabled"], false);
    assert_eq!(rows[4]["loads"], false);
    assert!(rows[4].get("error").is_none());

    // A hidden project row is listed as hidden, and its folder is missing.
    assert_eq!(rows[5]["hidden"], true);
    assert_eq!(rows[5]["loads"], false);

    // Reading the libraries changes nothing.
    assert_eq!(ws.documents()[0].revision(), before);
}

#[test]
fn a_row_added_to_a_table_shows_at_the_next_call() {
    let (mut ws, dir) = opened("fresh");
    let count = |ws: &mut Workspace| {
        run(ws, json!({"command": "list_libraries"})).unwrap()["libraries"]
            .as_array()
            .unwrap()
            .len()
    };
    let before = count(&mut ws);
    write(
        &dir.join("fp-lib-table"),
        &table(&[
            lib("Device", "KiCad", "${KIPRJMOD}/local.pretty", ""),
            lib("Mine", "KiCad", "${KIPRJMOD}/mine.pretty", ""),
            lib("Added", "KiCad", "${KIPRJMOD}/local.pretty", ""),
        ]),
    );
    assert_eq!(count(&mut ws), before + 1);
}

#[test]
fn list_libraries_takes_no_arguments_and_names_a_schema() {
    let info = lf_api::schema::commands()
        .into_iter()
        .find(|c| c.name == "list_libraries")
        .unwrap();
    assert_eq!(info.result, Some("library_list"));
    let command: Command = serde_json::from_value(json!({"command": "list_libraries"})).unwrap();
    assert!(!command.edits());
}
