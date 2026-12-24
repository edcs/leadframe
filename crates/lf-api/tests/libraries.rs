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

/// `opened`, with the fixture libraries `Resistor_SMD` and `Odd` added to the project table.
fn opened_with_fixtures(name: &str) -> (Workspace, PathBuf) {
    let (ws, dir) = opened(name);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    write(
        &dir.join("fp-lib-table"),
        &table(&[
            lib("Device", "KiCad", "${KIPRJMOD}/local.pretty", ""),
            lib("Mine", "KiCad", "${KIPRJMOD}/mine.pretty", ""),
            lib(
                "Resistor_SMD",
                "KiCad",
                &data.join("Resistor_SMD.pretty").to_string_lossy(),
                "",
            ),
            lib(
                "Odd",
                "KiCad",
                &data.join("Odd.pretty").to_string_lossy(),
                "",
            ),
        ]),
    );
    (ws, dir)
}

fn get(ws: &mut Workspace, library: &str, name: &str) -> Result<Value, lf_api::ApiError> {
    run(
        ws,
        json!({"command": "get_library_footprint", "library": library, "name": name}),
    )
}

#[test]
fn get_library_footprint_reports_pads_and_text() {
    let (mut ws, _dir) = opened_with_fixtures("get");
    let before = ws.documents()[0].revision();
    let r = get(&mut ws, "Resistor_SMD", "R_0603_1608Metric").unwrap();
    let file = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/Resistor_SMD.pretty/R_0603_1608Metric.kicad_mod"),
    )
    .unwrap();

    assert_eq!(r["lib_id"], "Resistor_SMD:R_0603_1608Metric");
    assert_eq!(r["pad_count"], 2);
    assert_eq!(r["unique_pad_count"], 2);
    assert!(
        r["description"]
            .as_str()
            .unwrap()
            .starts_with("Resistor SMD 0603 (1608 Metric)")
    );
    assert_eq!(r["keywords"], "resistor");
    // The text is the file's, byte for byte.
    assert_eq!(r["sexpr"], file);
    assert!(
        r["sexpr"]
            .as_str()
            .unwrap()
            .starts_with("(footprint \"R_0603_1608Metric\"")
    );

    let pads = r["pads"].as_array().unwrap();
    assert_eq!(pads.len(), 2);
    assert_eq!(pads[0]["number"], "1");
    assert_eq!(pads[0]["shape"], "roundrect");
    assert_eq!(pads[0]["type"], "smd");
    assert!((pads[0]["x"].as_f64().unwrap() + 0.825).abs() < 1e-9);
    assert_eq!(pads[0]["y"], 0.0);
    assert!((pads[1]["x"].as_f64().unwrap() - 0.825).abs() < 1e-9);

    // The courtyard is 2.96 by 1.46 mm.
    assert!((r["size"]["x"].as_f64().unwrap() - 2.96).abs() < 1e-9);
    assert!((r["size"]["y"].as_f64().unwrap() - 1.46).abs() < 1e-9);

    // Reading a footprint changes nothing.
    assert_eq!(ws.documents()[0].revision(), before);
}

#[test]
fn without_a_courtyard_the_size_is_the_pads_and_shapes() {
    let (mut ws, _dir) = opened_with_fixtures("no-courtyard");
    let r = get(&mut ws, "Odd", "NoCourtyard").unwrap();
    // Pads reach -1.8 to 1.5 and the line -2 to 2 across, -0.8 to 3 down; the Reference field
    // 3 mm above doesn't count.
    assert!((r["size"]["x"].as_f64().unwrap() - 4.0).abs() < 1e-9);
    assert!((r["size"]["y"].as_f64().unwrap() - 3.8).abs() < 1e-9);
    // The hole has no number and isn't a pin; the pad with one is.
    assert_eq!(r["pad_count"], 1);
    assert_eq!(r["unique_pad_count"], 1);
    let pads = r["pads"].as_array().unwrap();
    assert_eq!(pads.len(), 2);
    assert_eq!(pads[0]["type"], "thru_hole");
    assert_eq!(pads[0]["shape"], "circle");
    assert_eq!(pads[1]["type"], "np_thru_hole");
    assert_eq!(pads[1]["number"], "");
}

#[test]
fn a_footprint_in_an_older_format_reads() {
    let (mut ws, _dir) = opened_with_fixtures("old");
    let r = get(&mut ws, "Odd", "Old_Custom").unwrap();
    assert_eq!(r["lib_id"], "Odd:Old_Custom");
    assert_eq!(r["description"], "An old footprint with a custom pad");
    assert_eq!(r["pads"][0]["shape"], "custom");
    assert!(r["sexpr"].as_str().unwrap().starts_with("(module "));
    assert!((r["size"]["x"].as_f64().unwrap() - 3.0).abs() < 1e-9);
}

#[test]
fn a_library_or_footprint_that_is_not_there_is_not_found() {
    let (mut ws, dir) = opened_with_fixtures("not-found");

    let e = get(&mut ws, "Nowhere", "R_0603_1608Metric").unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("Nowhere"), "{}", e.message);

    let e = get(&mut ws, "Resistor_SMD", "R_9999").unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("R_9999"), "{}", e.message);

    // A name that tries to leave the library's folder is not a footprint.
    let e = get(&mut ws, "Resistor_SMD", "../Odd.pretty/NoCourtyard").unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");

    // A row whose folder is missing, and a row that isn't a `.pretty` folder, name the row and
    // the reason `list_libraries` gives.
    let e = get(&mut ws, "Mine", "Anything").unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    let missing = std::fs::canonicalize(&dir).unwrap().join("mine.pretty");
    assert!(e.message.contains("'Mine'"), "{}", e.message);
    assert!(
        e.message.contains(&format!(
            "Footprint library '{}' not found.",
            missing.display()
        )),
        "{}",
        e.message
    );
    let e = get(&mut ws, "Old", "Anything").unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("'Old'"), "{}", e.message);
}

#[test]
fn get_library_footprint_is_a_read_that_names_a_schema() {
    let info = lf_api::schema::commands()
        .into_iter()
        .find(|c| c.name == "get_library_footprint")
        .unwrap();
    assert_eq!(info.result, Some("library_footprint"));
    let command: Command = serde_json::from_value(
        json!({"command": "get_library_footprint", "library": "A", "name": "B"}),
    )
    .unwrap();
    assert!(!command.edits());
}

fn search(ws: &mut Workspace, args: Value) -> Result<Value, lf_api::ApiError> {
    let mut command = json!({"command": "search_footprints"});
    command
        .as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    run(ws, command)
}

fn lib_ids(result: &Value) -> Vec<&str> {
    result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["lib_id"].as_str().unwrap())
        .collect()
}

#[test]
fn search_footprints_ranks_as_the_chooser_does() {
    let (mut ws, _dir) = opened_with_fixtures("search");
    let before = ws.documents()[0].revision();
    let r = search(&mut ws, json!({"query": "R_0603_1608Metric"})).unwrap();
    // The exact name first; the array of 0603 resistors only has "0603" in it.
    assert_eq!(lib_ids(&r), ["Resistor_SMD:R_0603_1608Metric"]);
    assert_eq!(r["total"], 1);
    assert_eq!(r["truncated"], false);
    assert_eq!(r["items"][0]["pad_count"], 2);
    assert_eq!(r["items"][0]["keywords"], "resistor");
    assert!(
        r["items"][0]["description"]
            .as_str()
            .unwrap()
            .starts_with("Resistor SMD 0603")
    );

    let r = search(&mut ws, json!({"query": "0603"})).unwrap();
    assert_eq!(
        lib_ids(&r),
        [
            "Resistor_SMD:R_0603_1608Metric",
            "Resistor_SMD:R_Array_Convex_4x0603"
        ]
    );

    // Searching changes nothing.
    assert_eq!(ws.documents()[0].revision(), before);
}

#[test]
fn search_footprints_limits_and_counts() {
    let (mut ws, _dir) = opened_with_fixtures("search-limit");
    // An empty query lists every footprint of the libraries that load.
    let all = search(&mut ws, json!({"query": ""})).unwrap();
    assert_eq!(all["total"], 5);
    let r = search(&mut ws, json!({"query": "", "limit": 2})).unwrap();
    assert_eq!(r["items"].as_array().unwrap().len(), 2);
    assert_eq!(r["total"], 5);
    assert_eq!(r["truncated"], true);

    let r = search(&mut ws, json!({"query": "", "library": "Odd"})).unwrap();
    assert_eq!(lib_ids(&r), ["Odd:NoCourtyard", "Odd:Old_Custom"]);

    let e = search(&mut ws, json!({"query": "", "limit": 1001})).unwrap_err();
    assert_eq!(e.code.as_str(), "invalid_argument");
    assert!(search(&mut ws, json!({"query": "", "limit": 1000})).is_ok());
}

#[test]
fn search_footprints_in_a_library_that_is_not_there_is_not_found() {
    let (mut ws, _dir) = opened_with_fixtures("search-not-found");
    let e = search(&mut ws, json!({"query": "", "library": "Nowhere"})).unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("Nowhere"), "{}", e.message);
    // A row that doesn't load names itself and its reason.
    let e = search(&mut ws, json!({"query": "", "library": "Old"})).unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("'Old'"), "{}", e.message);
}

#[test]
fn search_footprints_sees_a_library_added_to_the_table() {
    let (mut ws, dir) = opened_with_fixtures("search-added");
    let r = search(&mut ws, json!({"query": "nocourtyard"})).unwrap();
    assert_eq!(r["total"], 1);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    write(
        &dir.join("fp-lib-table"),
        &table(&[
            lib("Device", "KiCad", "${KIPRJMOD}/local.pretty", ""),
            lib(
                "Odd",
                "KiCad",
                &data.join("Odd.pretty").to_string_lossy(),
                "",
            ),
            lib(
                "Odd_Too",
                "KiCad",
                &data.join("Odd.pretty").to_string_lossy(),
                "",
            ),
        ]),
    );
    let libraries = run(&mut ws, json!({"command": "list_libraries"})).unwrap();
    assert!(
        libraries["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "Odd_Too")
    );
    let r = search(&mut ws, json!({"query": "nocourtyard"})).unwrap();
    assert_eq!(lib_ids(&r), ["Odd:NoCourtyard", "Odd_Too:NoCourtyard"]);
}

#[test]
fn search_footprints_is_a_read_that_names_a_schema() {
    let info = lf_api::schema::commands()
        .into_iter()
        .find(|c| c.name == "search_footprints")
        .unwrap();
    assert_eq!(info.result, Some("footprint_search"));
    let command: Command =
        serde_json::from_value(json!({"command": "search_footprints", "query": "x"})).unwrap();
    assert!(!command.edits());
}
