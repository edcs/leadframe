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
        notice: None,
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
fn list_libraries_says_when_the_fetched_library_is_older_than_the_pin() {
    let (mut ws, _) = opened("pinned-notice");
    let list = run(&mut ws, json!({"command": "list_libraries"})).unwrap();
    assert!(list.get("notice").is_none());

    // A machine without KiCad whose fetch is of an older commit than this Leadframe pins.
    let (mut ws, dir) = opened("older-fetch");
    let data = dir.join("data");
    let old = "0123456789abcdef0123456789abcdef01234567";
    std::fs::create_dir_all(data.join("footprints").join(old).join("A.pretty")).unwrap();
    write(
        &data.join("fp-lib-table"),
        &table(&[lib("A", "KiCad", "${KICAD11_FOOTPRINT_DIR}/A.pretty", "")]),
    );
    let env = [
        ("LEADFRAME_DATA_DIR", data.to_str().unwrap()),
        ("PATH", ""),
        (
            "KICAD_CONFIG_HOME",
            dir.join("kicad-home").to_str().unwrap(),
        ),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    ws.set_libraries(Arc::new(Libraries::new(
        LibraryConfig::from_variables_with(env, &[]),
    )));
    let list = run(&mut ws, json!({"command": "list_libraries"})).unwrap();
    let a = list["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "A")
        .unwrap();
    assert_eq!(a["loads"], true);
    let notice = list["notice"].as_str().expect("a notice");
    assert!(notice.contains(old), "{notice}");
    assert!(
        notice.contains(lf_library::FOOTPRINTS_PIN.commit),
        "{notice}"
    );
    assert!(notice.contains("leadframe libraries fetch"), "{notice}");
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
fn list_libraries_gives_one_tables_own_rows_and_its_path_variables() {
    let (mut ws, dir) = opened("one-table");
    let list = run(
        &mut ws,
        json!({"command": "list_libraries", "table": "global"}),
    )
    .unwrap();
    let rows = list["libraries"].as_array().unwrap();
    // A nested table is one row, and a disabled row is there to be enabled.
    let seen: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r["name"].as_str().unwrap(),
                r["type"].as_str().unwrap(),
                r["enabled"].as_bool().unwrap(),
                r["loads"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("Device", "KiCad", true, true),
            ("Group", "Table", true, true),
            ("Connector", "KiCad", true, true),
            ("Old", "Eagle", false, false),
        ]
    );
    let variables = list["variables"].as_array().unwrap();
    let names: Vec<_> = variables
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "KICAD10_FOOTPRINT_DIR",
            "KICAD11_3DMODEL_DIR",
            "KICAD11_FOOTPRINT_DIR",
            "KIPRJMOD"
        ]
    );
    // A variable nothing defines has no value, though a path that names it still expands.
    assert_eq!(variables[0]["value"], "");
    let footprints = dir.join("kicad/footprints");
    assert_eq!(variables[2]["value"], footprints.to_str().unwrap());
    let project = variables[3]["value"].as_str().unwrap();
    assert_eq!(
        std::fs::canonicalize(project).unwrap(),
        std::fs::canonicalize(&dir).unwrap()
    );

    let list = run(
        &mut ws,
        json!({"command": "list_libraries", "table": "project"}),
    )
    .unwrap();
    let rows = list["libraries"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["name"], "Mine");
    assert_eq!(rows[1]["hidden"], true);

    // The merged list has no variables.
    let list = run(&mut ws, json!({"command": "list_libraries"})).unwrap();
    assert!(list.get("variables").is_none());
}

#[test]
fn list_libraries_needs_no_arguments_and_names_a_schema() {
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

/// A footprint as a board archives it: stored flipped and turned, with a net on its pad.
const ARCHIVED: &str = r#"(footprint "Archived"
	(version 20241229)
	(generator "pcbnew")
	(layer "B.Cu")
	(at 0 0 30)
	(property "Reference" "U9"
		(at 0 -2 30)
		(layer "B.SilkS")
		(effects (font (size 1 1) (thickness 0.15)) (justify mirror))
	)
	(property "Value" "Archived"
		(at 0 2 30)
		(layer "B.Fab")
		(effects (font (size 1 1) (thickness 0.15)) (justify mirror))
	)
	(fp_line (start -1 -1) (end 1 -1) (stroke (width 0.12) (type solid)) (layer "B.SilkS"))
	(pad "1" smd rect (at -1 0 30) (size 1 1) (layers "B.Cu" "B.Paste" "B.Mask") (net 1 "GND"))
	(pad "2" smd rect (at 1 0 30) (size 1 1) (layers "B.Cu" "B.Paste" "B.Mask") (net 2 "VCC"))
)
"#;

/// `opened_with_fixtures`, with a library `Archive` in the board's folder holding `Archived`.
fn opened_for_placing(name: &str) -> (Workspace, PathBuf) {
    let (ws, dir) = opened_with_fixtures(name);
    write(&dir.join("archive.pretty/Archived.kicad_mod"), ARCHIVED);
    let mut rows = std::fs::read_to_string(dir.join("fp-lib-table")).unwrap();
    rows.truncate(rows.trim_end().len() - 1);
    rows.push_str(&lib("Archive", "KiCad", "${KIPRJMOD}/archive.pretty", ""));
    rows.push_str(")\n");
    write(&dir.join("fp-lib-table"), &rows);
    (ws, dir)
}

fn place(ws: &mut Workspace, args: Value) -> Result<Value, lf_api::ApiError> {
    let mut command = json!({"command": "place_footprint"});
    command
        .as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    run(ws, command)
}

fn footprint(ws: &mut Workspace, id: &Value) -> Value {
    run(ws, json!({"command": "get_item", "id": id})).unwrap()["footprint"].clone()
}

fn footprint_count(ws: &Workspace) -> usize {
    ws.documents()[0].board.footprints().count()
}

#[test]
fn a_placed_footprint_follows_place_footprint() {
    let (mut ws, _dir) = opened_for_placing("place");
    let before = ws.documents()[0].revision();
    let r = place(
        &mut ws,
        json!({"library": "Resistor_SMD", "name": "R_0603_1608Metric", "x": 10.0, "y": 20.0}),
    )
    .unwrap();
    assert_eq!(r["revision"], before + 1);
    let fp = footprint(&mut ws, &r["added"][0]);
    assert_eq!(fp["reference"], "REF**");
    assert_eq!(fp["lib_id"], "Resistor_SMD:R_0603_1608Metric");
    assert_eq!(fp["rotation_deg"], 0.0);
    assert_eq!(fp["side"], "front");
    assert_eq!(fp["locked"], false);
    assert_eq!(fp["position_mm"], json!({"x": 10.0, "y": 20.0}));
    let pads = fp["pads"].as_array().unwrap();
    assert_eq!(pads.len(), 2);
    assert!(pads.iter().all(|p| p.get("net").is_none()), "{pads:?}");
    // The new footprint is listed as changed.
    assert!(
        r["changed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == r["added"][0])
    );
}

#[test]
fn a_footprint_stored_flipped_is_placed_on_the_front_without_nets() {
    let (mut ws, _dir) = opened_for_placing("place-archived");
    let nets = ws.documents()[0].board.nets.len();
    let r = place(
        &mut ws,
        json!({"library": "Archive", "name": "Archived", "x": 5.0, "y": 5.0}),
    )
    .unwrap();
    let fp = footprint(&mut ws, &r["added"][0]);
    assert_eq!(fp["side"], "front");
    assert_eq!(fp["rotation_deg"], 0.0);
    assert_eq!(fp["lib_id"], "Archive:Archived");
    assert_eq!(fp["reference"], "U9");
    let pads = fp["pads"].as_array().unwrap();
    assert!(pads.iter().all(|p| p.get("net").is_none()), "{pads:?}");
    // Its nets aren't added to the board.
    assert_eq!(ws.documents()[0].board.nets.len(), nets);
}

#[test]
fn angle_and_back_side_turn_then_flip_about_the_position() {
    let (mut ws, _dir) = opened_for_placing("place-turned");
    let at = json!({"library": "Resistor_SMD", "name": "R_0603_1608Metric", "x": 10.0, "y": 20.0});
    let mut turned = at.clone();
    turned["angle"] = json!(90.0);
    turned["side"] = json!("back");
    let r = place(&mut ws, turned).unwrap();
    let placed = footprint(&mut ws, &r["added"][0]);

    // The same as placing it as it is, then turning and flipping it about its anchor.
    let plain = place(&mut ws, at).unwrap()["added"][0].clone();
    run(
        &mut ws,
        json!({"command": "rotate_items", "ids": [plain], "angle": 90.0, "about": "anchor"}),
    )
    .unwrap();
    run(
        &mut ws,
        json!({"command": "flip_items", "ids": [plain], "about": "anchor"}),
    )
    .unwrap();
    let expected = footprint(&mut ws, &plain);

    assert_eq!(placed["side"], "back");
    assert_eq!(placed["position_mm"], json!({"x": 10.0, "y": 20.0}));
    for key in ["side", "rotation_deg", "position_mm", "bbox_mm"] {
        assert_eq!(placed[key], expected[key], "{key}");
    }
    let pads = |fp: &Value| -> Vec<(Value, Value)> {
        fp["pads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["position_mm"].clone(), p["rotation_deg"].clone()))
            .collect()
    };
    assert_eq!(pads(&placed), pads(&expected));

    let e = place(
        &mut ws,
        json!({"library": "Resistor_SMD", "name": "R_0603_1608Metric", "x": 0.0, "y": 0.0,
               "side": "top"}),
    )
    .unwrap_err();
    assert_eq!(e.code.as_str(), "invalid_argument");
}

#[test]
fn a_given_reference_is_used() {
    let (mut ws, _dir) = opened_for_placing("place-reference");
    let r = place(
        &mut ws,
        json!({"library": "Resistor_SMD", "name": "R_0603_1608Metric", "x": 0.0, "y": 0.0,
               "reference": "R7"}),
    )
    .unwrap();
    assert_eq!(footprint(&mut ws, &r["added"][0])["reference"], "R7");
}

#[test]
fn placing_from_a_row_that_does_not_load_is_not_found() {
    let (mut ws, dir) = opened_for_placing("place-not-found");
    let before = ws.documents()[0].revision();
    let at =
        |library: &str, name: &str| json!({"library": library, "name": name, "x": 0.0, "y": 0.0});

    let e = place(&mut ws, at("Mine", "Anything")).unwrap_err();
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
    let e = place(&mut ws, at("Old", "Anything")).unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("'Old'"), "{}", e.message);
    let e = place(&mut ws, at("Nowhere", "R_0603_1608Metric")).unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("Nowhere"), "{}", e.message);
    let e = place(&mut ws, at("Resistor_SMD", "R_9999")).unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("R_9999"), "{}", e.message);

    assert_eq!(ws.documents()[0].revision(), before);
}

#[test]
fn placing_is_one_undo_step() {
    let (mut ws, _dir) = opened_for_placing("place-undo");
    let count = footprint_count(&ws);
    let r = place(
        &mut ws,
        json!({"library": "Resistor_SMD", "name": "R_0603_1608Metric", "x": 1.0, "y": 2.0,
               "angle": 45.0, "side": "back"}),
    )
    .unwrap();
    assert_eq!(footprint_count(&ws), count + 1);
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(footprint_count(&ws), count);
    let e = run(&mut ws, json!({"command": "get_item", "id": r["added"][0]})).unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
}

#[test]
fn place_footprint_goes_in_a_batch() {
    let (mut ws, _dir) = opened_for_placing("place-batch");
    let count = footprint_count(&ws);
    let step = json!({"command": "place_footprint", "library": "Resistor_SMD",
                      "name": "R_0603_1608Metric", "x": 1.0, "y": 2.0});
    run(
        &mut ws,
        json!({"command": "batch", "commands": [step, step]}),
    )
    .unwrap();
    assert_eq!(footprint_count(&ws), count + 2);
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(footprint_count(&ws), count);
}

#[test]
fn place_footprint_is_an_edit_that_names_a_schema() {
    let info = lf_api::schema::commands()
        .into_iter()
        .find(|c| c.name == "place_footprint")
        .unwrap();
    assert_eq!(info.result, Some("place_footprint_result"));
    let command: Command = serde_json::from_value(
        json!({"command": "place_footprint", "library": "A", "name": "B", "x": 0.0, "y": 0.0}),
    )
    .unwrap();
    assert!(command.edits());
    assert!(command.uses_frame());
}

fn set_table(ws: &mut Workspace, args: Value) -> Result<Value, lf_api::ApiError> {
    let mut command = json!({"command": "set_library_table"});
    command
        .as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    run(ws, command)
}

fn names(list: &Value) -> Vec<&str> {
    list["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect()
}

#[test]
fn adding_a_project_row_writes_fp_lib_table_beside_the_board() {
    let (mut ws, dir) = opened("table-add");
    // The project table is made when the board has none.
    std::fs::remove_file(dir.join("fp-lib-table")).unwrap();
    let before = ws.documents()[0].revision();
    let list = set_table(
        &mut ws,
        json!({"action": "add", "name": "Mine", "row": {"uri": "${KIPRJMOD}/mine.pretty"}}),
    )
    .unwrap();
    let text = std::fs::read_to_string(dir.join("fp-lib-table")).unwrap();
    // KiCad's format, version 7, with the type defaulting to KiCad.
    assert_eq!(
        text,
        "(fp_lib_table\n\t(version 7)\n\t(lib (name \"Mine\") (type \"KiCad\") \
         (uri \"${KIPRJMOD}/mine.pretty\") (options \"\") (descr \"\"))\n)\n"
    );
    // The result is the list after the change.
    assert_eq!(
        names(&list),
        ["Device", "Nested_A", "Nested_B", "Connector", "Old", "Mine"]
    );
    assert_eq!(list["libraries"][5]["scope"], "project");
    assert_eq!(list["libraries"][0]["scope"], "global");
    // A table write isn't a board edit: no revision, nothing to undo.
    assert_eq!(ws.documents()[0].revision(), before);
    assert!(run(&mut ws, json!({"command": "undo"})).is_err());
    assert!(dir.join("fp-lib-table").is_file());
}

#[test]
fn a_change_that_only_moves_a_row_needs_no_row() {
    let (mut ws, dir) = opened("move-only");
    let names = |ws: &mut Workspace| {
        let list = run(ws, json!({"command": "list_libraries", "table": "project"})).unwrap();
        list["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&mut ws), ["Device", "Mine"]);
    let change = json!({"command": "set_library_table", "action": "change", "name": "Mine",
        "position": 0});
    run(&mut ws, change).unwrap();
    assert_eq!(names(&mut ws), ["Mine", "Device"]);
    let table = std::fs::read_to_string(dir.join("fp-lib-table")).unwrap();
    assert!(
        table.contains("(hidden)"),
        "the row keeps its fields: {table}"
    );

    let nothing = json!({"command": "set_library_table", "action": "change", "name": "Mine"});
    let refused = run(&mut ws, nothing).unwrap_err();
    assert!(refused.to_string().contains("`row`"), "{refused}");
}

#[test]
fn rows_are_added_changed_and_removed_in_place() {
    let (mut ws, dir) = opened("table-edit");
    let file = dir.join("fp-lib-table");

    set_table(
        &mut ws,
        json!({"action": "add", "name": "First", "position": 0,
               "row": {"uri": "  ${KIPRJMOD}/first.pretty ", "type": "KiCad",
                       "options": "a=b", "description": "First footprints",
                       "enabled": false, "hidden": true}}),
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        table(&[
            lib(
                "First",
                "KiCad",
                "${KIPRJMOD}/first.pretty",
                " (disabled) (hidden)"
            )
            .replace("(options \"\")", "(options \"a=b\")"),
            lib("Device", "KiCad", "${KIPRJMOD}/local.pretty", ""),
            lib("Mine", "KiCad", "${KIPRJMOD}/mine.pretty", " (hidden)"),
        ])
    );

    // A change sets only the fields given, a rename included; a position moves the row.
    set_table(
        &mut ws,
        json!({"action": "change", "name": "Mine", "position": 1,
               "row": {"name": "Ours", "hidden": false, "description": "Ours"}}),
    )
    .unwrap();
    set_table(
        &mut ws,
        json!({"action": "change", "name": "First", "row": {"enabled": true, "hidden": false}}),
    )
    .unwrap();
    let list = set_table(&mut ws, json!({"action": "remove", "name": "Device"})).unwrap();
    let mut ours = lib("Ours", "KiCad", "${KIPRJMOD}/mine.pretty", "");
    ours = ours.replace("Ours footprints", "Ours");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        table(&[
            lib("First", "KiCad", "${KIPRJMOD}/first.pretty", "")
                .replace("(options \"\")", "(options \"a=b\")"),
            ours,
        ])
    );
    // With the project's Device gone, the global Device shows again.
    let device = list["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Device")
        .unwrap();
    assert_eq!(device["scope"], "global");

    // KiCad keeps a copy of the table it replaced.
    assert!(dir.join("fp-lib-table.bak").is_file());

    // A name the table hasn't got, and arguments that don't fit the action.
    for (args, code) in [
        (
            json!({"action": "change", "name": "Nowhere", "row": {"hidden": true}}),
            "not_found",
        ),
        (json!({"action": "remove", "name": "Nowhere"}), "not_found"),
        (
            json!({"action": "add", "name": "X", "row": {"uri": "/x"}, "position": 9}),
            "invalid_argument",
        ),
        (json!({"action": "add", "name": "X"}), "invalid_argument"),
        (
            json!({"action": "remove", "name": "Ours", "row": {"hidden": true}}),
            "invalid_argument",
        ),
        (
            json!({"action": "rename", "name": "Ours"}),
            "invalid_argument",
        ),
    ] {
        let e = set_table(&mut ws, args.clone()).unwrap_err();
        assert_eq!(e.code.as_str(), code, "{args}: {}", e.message);
    }
}

#[test]
fn the_global_table_needs_global_true() {
    let (mut ws, dir) = opened("table-global");
    let global = dir.join("kicad/settings/fp-lib-table");
    let global_before = std::fs::read_to_string(&global).unwrap();
    let project_before = std::fs::read_to_string(dir.join("fp-lib-table")).unwrap();

    // Connector is only in the global table.
    let e = set_table(
        &mut ws,
        json!({"action": "change", "name": "Connector", "row": {"hidden": true}}),
    )
    .unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert!(e.message.contains("Connector"), "{}", e.message);
    // A row of the stock table a global row chains to isn't the global table's own.
    let e = set_table(
        &mut ws,
        json!({"action": "remove", "name": "Nested_A", "global": true}),
    )
    .unwrap_err();
    assert_eq!(e.code.as_str(), "not_found");
    assert_eq!(std::fs::read_to_string(&global).unwrap(), global_before);

    let list = set_table(
        &mut ws,
        json!({"action": "change", "name": "Connector", "global": true,
               "row": {"enabled": false}}),
    )
    .unwrap();
    let connector = list["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Connector")
        .unwrap();
    assert_eq!(connector["enabled"], false);
    // The chained Table row is written back as it was; the project table isn't touched.
    assert_eq!(
        std::fs::read_to_string(&global).unwrap(),
        global_before.replace(
            "(descr \"Connector footprints\"))",
            "(descr \"Connector footprints\") (disabled))"
        )
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("fp-lib-table")).unwrap(),
        project_before
    );

    // The chained Table row itself can be changed.
    set_table(
        &mut ws,
        json!({"action": "change", "name": "Group", "global": true, "row": {"name": "Grouped"}}),
    )
    .unwrap();
    assert!(
        std::fs::read_to_string(&global)
            .unwrap()
            .contains("(lib (name \"Grouped\") (type \"Table\") (uri \"group-table\")")
    );

    // Without KiCad's settings directory there is no global table to write.
    let mut ws = Workspace::new(&dir);
    ws.set_libraries(Arc::new(Libraries::new(LibraryConfig {
        settings_dir: Some(dir.join("no-such-settings")),
        ..LibraryConfig::default()
    })));
    run(
        &mut ws,
        json!({"command": "open_board", "path": "nets.kicad_pcb"}),
    )
    .unwrap();
    let e = set_table(
        &mut ws,
        json!({"action": "add", "name": "X", "global": true, "row": {"uri": "/x.pretty"}}),
    )
    .unwrap_err();
    assert_eq!(e.code.as_str(), "invalid_argument");
    assert!(!dir.join("no-such-settings").exists());
}

#[test]
fn kicads_row_checks_apply() {
    let (mut ws, dir) = opened("table-checks");
    let file = dir.join("fp-lib-table");
    let before = std::fs::read_to_string(&file).unwrap();
    for (args, message) in [
        (
            json!({"action": "add", "name": "Mine", "row": {"uri": "/x.pretty"}}),
            "Multiple libraries cannot share the same nickname ('Mine').",
        ),
        (
            json!({"action": "add", "name": " a:b ", "row": {"uri": "/x.pretty"}}),
            "Illegal character ':' in nickname 'a:b'.",
        ),
        (
            json!({"action": "add", "name": "Empty", "row": {"uri": "  "}}),
            "Library must have a URI.",
        ),
        (
            json!({"action": "change", "name": "Mine", "row": {"name": "Device"}}),
            "Multiple libraries cannot share the same nickname ('Device').",
        ),
        (
            json!({"action": "change", "name": "Mine", "row": {"name": ""}}),
            "Library must have a nickname.",
        ),
    ] {
        let e = set_table(&mut ws, args.clone()).unwrap_err();
        assert_eq!(e.code.as_str(), "invalid_argument", "{args}");
        assert!(e.message.contains(message), "{args}: {}", e.message);
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);

    // A table KiCad can't read isn't overwritten.
    write(&file, "(fp_lib_table (lib");
    let e = set_table(
        &mut ws,
        json!({"action": "add", "name": "X", "row": {"uri": "/x.pretty"}}),
    )
    .unwrap_err();
    assert_eq!(e.code.as_str(), "io");
    assert!(
        e.message
            .contains("cannot be read, so it was not overwritten"),
        "{}",
        e.message
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "(fp_lib_table (lib"
    );
}

#[test]
fn a_new_row_is_searchable_straight_away() {
    let (mut ws, _dir) = opened_with_fixtures("table-search");
    let r = search(&mut ws, json!({"query": "nocourtyard"})).unwrap();
    assert_eq!(lib_ids(&r), ["Odd:NoCourtyard"]);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    set_table(
        &mut ws,
        json!({"action": "add", "name": "Odd_Too",
               "row": {"uri": data.join("Odd.pretty").to_string_lossy()}}),
    )
    .unwrap();
    let r = search(&mut ws, json!({"query": "nocourtyard"})).unwrap();
    assert_eq!(lib_ids(&r), ["Odd:NoCourtyard", "Odd_Too:NoCourtyard"]);

    // A renamed library is searched by its new name, and a removed one not at all.
    set_table(
        &mut ws,
        json!({"action": "change", "name": "Odd", "row": {"name": "Strange"}}),
    )
    .unwrap();
    set_table(&mut ws, json!({"action": "remove", "name": "Odd_Too"})).unwrap();
    let r = search(&mut ws, json!({"query": "nocourtyard"})).unwrap();
    assert_eq!(lib_ids(&r), ["Strange:NoCourtyard"]);
}

#[test]
fn set_library_table_writes_a_file_and_is_not_an_edit() {
    let info = lf_api::schema::commands()
        .into_iter()
        .find(|c| c.name == "set_library_table")
        .unwrap();
    assert_eq!(info.result, Some("library_list"));
    let command: Command = serde_json::from_value(
        json!({"command": "set_library_table", "action": "remove", "name": "A"}),
    )
    .unwrap();
    assert!(!command.edits());
    assert!(!command.uses_frame());

    // It can't go in a batch, and a batch that holds it writes nothing.
    let (mut ws, dir) = opened("table-batch");
    let before = std::fs::read_to_string(dir.join("fp-lib-table")).unwrap();
    let step = json!({"command": "set_library_table", "action": "remove", "name": "Mine"});
    assert!(run(&mut ws, json!({"command": "batch", "commands": [step]})).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("fp-lib-table")).unwrap(),
        before
    );
}

#[test]
fn a_missing_global_table_starts_from_kicads_first_run_table() {
    let (_, dir) = opened("table-first-run");
    let settings = dir.join("fresh-settings");
    std::fs::create_dir_all(&settings).unwrap();
    let template = dir.join("kicad/template");
    write(
        &template.join("fp-lib-table"),
        &table(&[lib(
            "Device",
            "KiCad",
            "${KICAD11_FOOTPRINT_DIR}/Device.pretty",
            "",
        )]),
    );
    let mut ws = Workspace::new(&dir);
    ws.set_libraries(Arc::new(Libraries::new(LibraryConfig {
        settings_dir: Some(settings.clone()),
        install_footprint_dir: Some(dir.join("kicad/footprints")),
        template_dir: Some(template.clone()),
        env: Default::default(),
        notice: None,
    })));
    run(
        &mut ws,
        json!({"command": "open_board", "path": "nets.kicad_pcb"}),
    )
    .unwrap();
    set_table(
        &mut ws,
        json!({"action": "add", "name": "Extra", "global": true,
               "row": {"uri": "${KIPRJMOD}/local.pretty", "description": "Extra footprints"}}),
    )
    .unwrap();
    let stock = template.join("fp-lib-table");
    assert_eq!(
        std::fs::read_to_string(settings.join("fp-lib-table")).unwrap(),
        format!(
            "(fp_lib_table\n\t(version 7)\n\t(lib (name \"KiCad\") (type \"Table\") (uri \"{}\") \
             (options \"\") (descr \"KiCad Default Libraries\"))\n{})\n",
            stock.display(),
            lib("Extra", "KiCad", "${KIPRJMOD}/local.pretty", "")
        )
    );
    // There was no file to keep a copy of.
    assert!(!settings.join("fp-lib-table.bak").exists());
}

/// A library footprint whose reference is in Lato, with glyphs cached for its library text, as
/// KiCad saves outline-font text.
const OUTLINED: &str = r#"(footprint "Outlined"
	(version 20241229)
	(generator "pcbnew")
	(layer "F.Cu")
	(property "Reference" "REF**"
		(at 0 -2 0)
		(layer "F.SilkS")
		(effects (font (face "Lato") (size 1 1) (thickness 0.15)))
		(render_cache "REF**" 0 (polygon (pts (xy 0 -2) (xy 1 -2) (xy 1 -3))))
	)
	(property "Value" "Outlined"
		(at 0 2 0)
		(layer "F.Fab")
		(effects (font (size 1 1) (thickness 0.15)))
	)
	(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask"))
)
"#;

/// The Reference field of footprint `fp`.
fn reference_field(ws: &Workspace, fp: &Value) -> (lf_board::ItemId, lf_board::Field) {
    let board = &ws.documents()[0].board;
    let key = lf_board::Kiid::parse(fp.as_str().unwrap()).unwrap();
    let Some(lf_board::BoardItem::Footprint(footprint)) = board.item(&key) else {
        panic!("{fp} isn't a footprint");
    };
    footprint
        .fields
        .iter()
        .find_map(|f| match board.item(f) {
            Some(lf_board::BoardItem::Field(field)) if field.name() == "Reference" => {
                Some((*f, (**field).clone()))
            }
            _ => None,
        })
        .unwrap()
}

/// A footprint placed with a reference of its own takes it through `SetText`, so its
/// outline-font reference is laid out in the new text, not kept in the library's glyphs.
#[test]
fn a_placed_outline_font_reference_is_laid_out_in_its_reference() {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return;
    }
    use lf_board::FontResolver;
    let (mut ws, dir) = opened_for_placing("place-outlined");
    write(&dir.join("archive.pretty/Outlined.kicad_mod"), OUTLINED);
    ws.set_fonts(Arc::new(lf_font::SystemFonts::new()));
    let r = place(
        &mut ws,
        json!({"library": "Archive", "name": "Outlined", "x": 5.0, "y": 5.0, "reference": "U5"}),
    )
    .unwrap();
    let (id, field) = reference_field(&ws, &r["added"][0]);
    let cache = field.text.text.render_cache.expect("laid out");
    assert_eq!(cache.text, "U5");
    let board = &ws.documents()[0].board;
    let owners = lf_board::outline_text::footprint_owners(board);
    let placement =
        lf_board::text_placement(board.item(&id).unwrap(), owners.get(&id).copied()).unwrap();
    let font = lf_font::SystemFonts::new()
        .resolve("Lato", false, false, &board.embedded_files)
        .unwrap();
    assert_eq!(cache, placement.layout("U5", font.as_ref()));
    assert_eq!(r["fonts_used"]["Lato"], "Lato", "{r}");
}

/// Without fonts the placement goes through, as it did before Leadframe laid text out: the
/// renamed reference loses its glyphs rather than keep the library's.
#[test]
fn without_fonts_a_placed_outline_font_reference_loses_its_glyphs() {
    let (mut ws, dir) = opened_for_placing("place-outlined-no-fonts");
    write(&dir.join("archive.pretty/Outlined.kicad_mod"), OUTLINED);
    let r = place(
        &mut ws,
        json!({"library": "Archive", "name": "Outlined", "x": 5.0, "y": 5.0, "reference": "U5"}),
    )
    .unwrap();
    let (_, field) = reference_field(&ws, &r["added"][0]);
    assert_eq!(field.text.text.text, "U5");
    assert!(field.text.text.render_cache.is_none());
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

/// A lookup that finds no font is the same as none: the renamed reference goes through and
/// loses its glyphs.
#[test]
fn when_no_font_is_found_a_placed_outline_font_reference_loses_its_glyphs() {
    let (mut ws, dir) = opened_for_placing("place-outlined-none-found");
    write(&dir.join("archive.pretty/Outlined.kicad_mod"), OUTLINED);
    ws.set_fonts(Arc::new(NoFonts));
    let r = place(
        &mut ws,
        json!({"library": "Archive", "name": "Outlined", "x": 5.0, "y": 5.0, "reference": "U5"}),
    )
    .unwrap();
    let (_, field) = reference_field(&ws, &r["added"][0]);
    assert_eq!(field.text.text.text, "U5");
    assert!(field.text.text.render_cache.is_none());
    assert!(r.get("fonts_used").is_none(), "{r}");
}

/// A library footprint whose Value is in Lato with no glyphs: the placement doesn't rename it.
const OUTLINED_BARE: &str = r#"(footprint "OutlinedBare"
	(version 20241229)
	(generator "pcbnew")
	(layer "F.Cu")
	(property "Reference" "REF**"
		(at 0 -2 0)
		(layer "F.SilkS")
		(effects (font (size 1 1) (thickness 0.15)))
	)
	(property "Value" "OutlinedBare"
		(at 0 2 0)
		(layer "F.Fab")
		(effects (font (face "Lato") (size 1 1) (thickness 0.15)))
	)
	(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask"))
)
"#;

/// A placed footprint with outline-font text and no glyphs is refused without a font for it,
/// whether there is no lookup or the lookup finds nothing.
#[test]
fn without_a_font_a_placed_footprint_with_outline_text_without_glyphs_is_refused() {
    let lookups: [(&str, Option<Arc<dyn lf_board::FontResolver>>); 2] = [
        ("place-bare-no-lookup", None),
        ("place-bare-none-found", Some(Arc::new(NoFonts))),
    ];
    for (name, fonts) in lookups {
        let (mut ws, dir) = opened_for_placing(name);
        write(
            &dir.join("archive.pretty/OutlinedBare.kicad_mod"),
            OUTLINED_BARE,
        );
        if let Some(fonts) = fonts {
            ws.set_fonts(fonts);
        }
        let e = place(
            &mut ws,
            json!({"library": "Archive", "name": "OutlinedBare", "x": 5.0, "y": 5.0}),
        )
        .unwrap_err();
        assert_eq!(e.code, lf_api::ErrorCode::Unsupported, "{name}: {e:?}");
        assert!(e.message.contains("\"Lato\""), "{name}: {e:?}");
    }
}
