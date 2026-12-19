// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{Command, Envelope, ErrorCode, Workspace};
use lf_commit::Origin;
use serde_json::Value;

const DEMO: &str = "pic_programmer";

/// A fresh directory under `target/tmp` holding a copy of the demo board and its project.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-properties")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let demo =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos/pic_programmer");
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            demo.join(format!("{DEMO}.{ext}")),
            dir.join(format!("{DEMO}.{ext}")),
        )
        .unwrap();
    }
    dir
}

fn opened(name: &str) -> Workspace {
    let mut ws = Workspace::new(scratch(name));
    run(
        &mut ws,
        Command::OpenBoard {
            path: format!("{DEMO}.kicad_pcb"),
        },
    )
    .unwrap();
    ws
}

fn run(ws: &mut Workspace, command: Command) -> Result<Value, lf_api::ApiError> {
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
    .map(|(v, _)| v)
}

fn describe(
    ws: &mut Workspace,
    kind: Option<&str>,
    id: Option<&str>,
) -> Result<Value, lf_api::ApiError> {
    run(
        ws,
        Command::DescribeProperties {
            kind: kind.map(str::to_string),
            id: id.map(str::to_string),
        },
    )
}

fn first_of(ws: &mut Workspace, kind: &str) -> String {
    let found = run(
        ws,
        Command::FindItems {
            kinds: Some(vec![kind.into()]),
            layers: None,
            nets: None,
            footprint: None,
            text: None,
            area: None,
            limit: Some(1),
        },
    )
    .unwrap();
    found["items"][0]["id"].as_str().unwrap().to_string()
}

fn property<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no property {name}: {list}"))
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

#[test]
fn describes_a_via_kind() {
    let mut ws = opened("describes_a_via_kind");
    let list = describe(&mut ws, Some("via"), None).unwrap();
    assert_eq!(list["kind"], "via");
    let names: Vec<&str> = list["properties"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    let expected: Vec<&str> = lf_props::properties_of("via")
        .iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, expected, "KiCad's panel order");

    let diameter = property(&list, "Diameter");
    assert_eq!(diameter["type"], "length");
    assert_eq!(diameter["unit"], "mm");
    assert_eq!(diameter["read_only"], false);
    assert!(diameter.get("shown").is_none(), "{diameter}");

    let position = property(&list, "Position X");
    assert_eq!(position["type"], "coord");
    assert_eq!(position["unit"], "mm");

    let mode = property(&list, "Backdrill Mode");
    assert_eq!(mode["type"], "choice");
    assert!(mode.get("unit").is_none());
    assert!(!strings(&mode["choices"]).is_empty());

    // A layer's choices are the board's enabled layers; a net's are left to `list_nets`.
    let layer = property(&list, "Layer Top");
    assert_eq!(layer["type"], "layer");
    assert!(strings(&layer["choices"]).contains(&"F.Cu"));
    let net = property(&list, "Net");
    assert_eq!(net["type"], "net");
    assert_eq!(net["choices"].as_array().unwrap().len(), 0);

    // The backdrill layers narrow to copper, as their descriptor does.
    let must_cut = property(&list, "Top Backdrill Must-Cut");
    let choices = strings(&must_cut["choices"]);
    assert!(choices.contains(&"B.Cu"), "{choices:?}");
    assert!(
        choices.iter().all(|c| c.ends_with(".Cu")),
        "copper only: {choices:?}"
    );

    // A property that doesn't always show says when.
    assert!(
        list["properties"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["shown_when"].is_string())
    );
}

#[test]
fn describes_a_layer_that_isnt_narrowed_with_every_enabled_layer() {
    let mut ws = opened("describes_a_layer_that_isnt_narrowed");
    let list = describe(&mut ws, Some("shape"), None).unwrap();
    let choices = strings(&property(&list, "Layer")["choices"]);
    assert!(choices.contains(&"F.SilkS"), "{choices:?}");
    let footprint = describe(&mut ws, Some("footprint"), None).unwrap();
    assert_eq!(
        strings(&property(&footprint, "Layer")["choices"]),
        ["F.Cu", "B.Cu"]
    );
}

#[test]
fn describes_an_item_with_shown() {
    let mut ws = opened("describes_an_item_with_shown");
    let via = first_of(&mut ws, "via");
    let list = describe(&mut ws, None, Some(&via)).unwrap();
    assert_eq!(list["kind"], "via");
    let item = run(
        &mut ws,
        Command::GetItem {
            id: via,
            include_fill: None,
        },
    )
    .unwrap();
    let listed: Vec<&str> = item["properties"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    for p in list["properties"].as_array().unwrap() {
        let name = p["name"].as_str().unwrap();
        assert!(p["shown"].is_boolean(), "{p}");
        // `get_item` shows a property when it is shown and has a value.
        if listed.contains(&name) {
            assert_eq!(p["shown"], true, "{name}");
        }
    }
    assert!(
        list["properties"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["shown"] == false),
        "a plain via hides its backdrill and post-machining properties: {list}"
    );
}

/// A property whose class has a setter, but whose rule refuses the item now: a hatch's
/// orientation on a zone with a solid fill.
#[test]
fn an_item_can_refuse_a_property_its_class_sets() {
    let mut ws = opened("an_item_can_refuse_a_property_its_class_sets");
    let kind = describe(&mut ws, Some("zone"), None).unwrap();
    assert_eq!(property(&kind, "Hatch Orientation")["read_only"], false);
    let zone = first_of(&mut ws, "zone");
    let list = describe(&mut ws, None, Some(&zone)).unwrap();
    let orientation = property(&list, "Hatch Orientation");
    assert_eq!(orientation["read_only"], true, "{orientation}");
    assert_eq!(orientation["shown"], true, "{orientation}");
}

#[test]
fn layers_come_in_kicads_ui_order() {
    let mut ws = opened("layers_come_in_kicads_ui_order");
    let list = describe(&mut ws, Some("shape"), None).unwrap();
    let choices = strings(&property(&list, "Layer")["choices"]);
    let at = |name: &str| choices.iter().position(|c| *c == name).unwrap();
    assert_eq!(&choices[..2], ["F.Cu", "B.Cu"], "{choices:?}");
    assert!(at("F.Paste") < at("F.SilkS"), "{choices:?}");
}

#[test]
fn a_generator_or_dimension_kind_names_its_subtype() {
    let mut ws = opened("a_generator_or_dimension_kind_names_its_subtype");
    let generator = describe(&mut ws, Some("generator"), None).unwrap();
    assert_eq!(generator["subtype"], "via_stack");
    let dimension = describe(&mut ws, Some("dimension"), None).unwrap();
    assert_eq!(dimension["subtype"], "aligned");
    let via = describe(&mut ws, Some("via"), None).unwrap();
    assert!(via.get("subtype").is_none());
}

#[test]
fn kind_and_id_together_is_invalid() {
    let mut ws = opened("kind_and_id_together_is_invalid");
    let via = first_of(&mut ws, "via");
    let both = describe(&mut ws, Some("via"), Some(&via)).unwrap_err();
    let neither = describe(&mut ws, None, None).unwrap_err();
    for err in [&both, &neither] {
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{err:?}");
    }
    assert!(both.message.contains("not both"), "{}", both.message);
    assert!(neither.message.contains("neither"), "{}", neither.message);
}

#[test]
fn unknown_kind_is_invalid() {
    let mut ws = opened("unknown_kind_is_invalid");
    let err = describe(&mut ws, Some("widget"), None).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert!(err.message.contains("widget"), "{}", err.message);
    for kind in lf_inspect::KINDS {
        assert!(err.message.contains(kind), "{kind}: {}", err.message);
    }
}

#[test]
fn an_unknown_id_is_not_found() {
    let mut ws = opened("an_unknown_id_is_not_found");
    let err = describe(&mut ws, None, Some("no such item")).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[test]
fn every_kind_describes() {
    let mut ws = opened("every_kind_describes");
    for kind in lf_inspect::KINDS {
        let list = describe(&mut ws, Some(kind), None).unwrap();
        assert_eq!(list["kind"], *kind);
        assert!(!list["properties"].as_array().unwrap().is_empty(), "{kind}");
    }
}

#[test]
fn the_tool_is_listed() {
    let tool = lf_api::schema::commands()
        .into_iter()
        .find(|c| c.name == "describe_properties")
        .expect("describe_properties is a command");
    assert!(tool.description.len() < 600, "{}", tool.description);
    assert!(tool.description.contains("get_item"));
    assert!(tool.description.contains("set_properties"));
    assert_eq!(tool.result, Some("property_list"));
    for field in ["kind", "id", "board"] {
        assert!(
            tool.input_schema["properties"][field].is_object(),
            "{field}"
        );
    }
    assert!(tool.input_schema["properties"].get("frame").is_none());
}
