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

// set_properties.

/// A fresh directory under `target/tmp` holding a copy of a board from `vendor/kicad`, with its
/// project when it has one, opened in a workspace.
fn opened_copy(name: &str, dir: &str, stem: &str) -> Workspace {
    let to = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-properties")
        .join(name);
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(dir);
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("{stem}.{ext}");
        if from.join(&file).exists() {
            std::fs::copy(from.join(&file), to.join(&file)).unwrap();
        }
    }
    let mut ws = Workspace::new(to);
    run(
        &mut ws,
        Command::OpenBoard {
            path: format!("{stem}.kicad_pcb"),
        },
    )
    .unwrap();
    ws
}

fn set_command(
    ids: &[&str],
    properties: Value,
    create_nets: bool,
    include_locked: bool,
) -> Command {
    Command::SetProperties {
        ids: ids.iter().map(|s| s.to_string()).collect(),
        properties: serde_json::from_value(properties).unwrap(),
        create_nets: create_nets.then_some(true),
        include_locked: include_locked.then_some(true),
    }
}

fn set(ws: &mut Workspace, ids: &[&str], properties: Value) -> Result<Value, lf_api::ApiError> {
    run(ws, set_command(ids, properties, false, false))
}

/// The value `get_item` reports for a property, or `None` when it lists none.
fn value_of(ws: &mut Workspace, id: &str, name: &str) -> Option<String> {
    let item = run(
        ws,
        Command::GetItem {
            id: id.into(),
            include_fill: None,
        },
    )
    .unwrap();
    item["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .map(|p| p["value"].as_str().unwrap().to_string())
}

fn revision(ws: &mut Workspace) -> u64 {
    run(ws, Command::BoardSummary).unwrap()["revision"]
        .as_u64()
        .unwrap()
}

#[track_caller]
fn assert_invalid(result: Result<Value, lf_api::ApiError>, needles: &[&str]) {
    let e = result.expect_err("the call is refused");
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    for needle in needles {
        assert!(e.message.contains(needle), "{needle:?} in {:?}", e.message);
    }
}

/// `describe_properties` takes a pad as `REF.PAD`, as `set_properties` does, and lists what it
/// lists for the pad's UUID.
#[test]
fn describes_a_pad_by_ref() {
    let mut ws = opened("describes_a_pad_by_ref");
    let (_, pad_ref, pad, _) = track_and_pad(&mut ws);
    let by_ref = describe(&mut ws, None, Some(&pad_ref)).unwrap();
    assert_eq!(by_ref["kind"], "pad");
    assert_eq!(by_ref, describe(&mut ws, None, Some(&pad)).unwrap());
    let (footprint, _) = pad_ref.rsplit_once('.').unwrap();
    let e = describe(&mut ws, None, Some(&format!("{footprint}.NOPE"))).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
}

/// A track on a net, and a pad it touches, as `REF.PAD` and by UUID, and the net.
fn track_and_pad(ws: &mut Workspace) -> (String, String, String, String) {
    let found = run(
        ws,
        Command::FindItems {
            kinds: Some(vec!["track".into()]),
            layers: None,
            nets: None,
            footprint: None,
            text: None,
            area: None,
            limit: Some(10000),
        },
    )
    .unwrap();
    for track in found["items"].as_array().unwrap() {
        let id = track["id"].as_str().unwrap();
        let Some(net) = track["net"].as_str() else {
            continue;
        };
        let touching = run(
            ws,
            Command::ListConnected {
                id: id.into(),
                direct: Some(true),
                exclude_zones: None,
                limit: None,
            },
        )
        .unwrap();
        if let Some(pad) = touching["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["kind"] == "pad" && i["net"] == net)
        {
            return (
                id.to_string(),
                pad["ref"].as_str().unwrap().to_string(),
                pad["id"].as_str().unwrap().to_string(),
                net.to_string(),
            );
        }
    }
    panic!("no track touches a pad of its net");
}

#[test]
fn sets_a_track_width() {
    let mut ws = opened("sets_a_track_width");
    let track = first_of(&mut ws, "track");
    let width = value_of(&mut ws, &track, "Width").unwrap();
    assert_ne!(width, "0.5");
    let before = revision(&mut ws);
    let result = set(&mut ws, &[&track], serde_json::json!({"Width": 0.5})).unwrap();
    assert_eq!(result["revision"], before + 1);
    assert_eq!(result["changed"][0]["id"], track.as_str());
    assert!(result["skipped"].as_array().unwrap().is_empty());
    assert!(result["shorted"].as_array().unwrap().is_empty());
    assert!(result["nets_added"].as_array().unwrap().is_empty());
    assert_eq!(value_of(&mut ws, &track, "Width").unwrap(), "0.5");
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(value_of(&mut ws, &track, "Width").unwrap(), width);
}

/// Review Focus 1: a selection of a track and a via, each given a property only the other has,
/// sets each its own and reports the other as skipped.
#[test]
fn mixed_selection_skips_and_reports() {
    let mut ws = opened("mixed_selection_skips_and_reports");
    let track = first_of(&mut ws, "track");
    let via = first_of(&mut ws, "via");
    let result = set(
        &mut ws,
        &[&track, &via],
        serde_json::json!({"Width": 0.4, "Diameter": "1.1"}),
    )
    .unwrap();
    assert_eq!(value_of(&mut ws, &track, "Width").unwrap(), "0.4");
    assert_eq!(value_of(&mut ws, &via, "Diameter").unwrap(), "1.1");
    let skipped: Vec<(String, String)> = result["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap().to_string(),
                s["property"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        skipped,
        [
            (track.clone(), "Diameter".into()),
            (via.clone(), "Width".into())
        ]
    );
    // One undo step takes back both.
    run(&mut ws, Command::Undo).unwrap();
    assert_ne!(value_of(&mut ws, &track, "Width").unwrap(), "0.4");

    // Nothing to set on any item is refused.
    assert_invalid(
        set(&mut ws, &[&via], serde_json::json!({"Width": 0.4})),
        &["Width"],
    );
    // So is a name no item has.
    assert_invalid(
        set(&mut ws, &[&track], serde_json::json!({"Widht": 0.4})),
        &["Widht"],
    );
}

/// Review Focus 2: every value `get_item` reports, sent back, leaves the board as it was: no
/// error, no change and the same revision.
#[test]
fn get_item_values_go_back_unchanged() {
    let mut ws = opened("get_item_values_go_back_unchanged");
    let found = run(
        &mut ws,
        Command::FindItems {
            kinds: None,
            layers: None,
            nets: None,
            footprint: None,
            text: None,
            area: None,
            limit: Some(10000),
        },
    )
    .unwrap();
    assert_eq!(found["truncated"], false);
    let start = revision(&mut ws);
    let mut sent = 0;
    for item in found["items"].as_array().unwrap() {
        let id = item["id"].as_str().unwrap();
        // `get_item` can't write a field on its own yet; its properties are the ones it would
        // list.
        let listed = match run(
            &mut ws,
            Command::GetItem {
                id: id.into(),
                include_fill: None,
            },
        ) {
            Ok(detail) => detail["properties"].as_array().unwrap().clone(),
            Err(e) if e.code == ErrorCode::Unsupported => {
                let board = &ws.documents()[0].board;
                let key = lf_board::Kiid::parse(id).unwrap();
                let page = lf_inspect::Frame::default().resolve(board);
                serde_json::to_value(lf_inspect::item_properties(board, &key, &page))
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .clone()
            }
            Err(e) => panic!("{id}: {e:?}"),
        };
        let properties: serde_json::Map<String, Value> = listed
            .iter()
            .map(|p| (p["name"].as_str().unwrap().to_string(), p["value"].clone()))
            .collect();
        if properties.is_empty() {
            continue;
        }
        let result = set(&mut ws, &[id], Value::Object(properties))
            .unwrap_or_else(|e| panic!("{} {id}: {e:?}", item["kind"]));
        assert_eq!(result["revision"], start, "{} {id}", item["kind"]);
        assert!(
            result["changed"].as_array().unwrap().is_empty(),
            "{} {id}",
            item["kind"]
        );
        sent += 1;
    }
    assert!(sent > 500, "only {sent} items");
    assert_eq!(revision(&mut ws), start);
}

#[test]
fn hidden_and_read_only_are_invalid_and_named() {
    let mut ws = opened("hidden_and_read_only_are_invalid_and_named");
    // A through via doesn't show its blind layers' settings, whatever the value.
    let via = first_of(&mut ws, "via");
    let list = describe(&mut ws, None, Some(&via)).unwrap();
    let hidden = list["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["shown"] == false && p["type"] == "length")
        .expect("a via hides a length")["name"]
        .as_str()
        .unwrap()
        .to_string();
    assert_invalid(
        set(&mut ws, &[&via], serde_json::json!({ hidden.clone(): 0.1 })),
        &[&via, &hidden],
    );
    // A property that is shown and can't be written, on the first kind that has one.
    let (id, name, kind) = [
        "footprint",
        "pad",
        "track",
        "zone",
        "shape",
        "text",
        "field",
    ]
    .iter()
    .find_map(|kind| {
        let id = first_of(&mut ws, kind);
        let list = describe(&mut ws, None, Some(&id)).unwrap();
        let p = list["properties"].as_array().unwrap().iter().find(|p| {
            p["shown"] == true
                && p["read_only"] == true
                && ["length", "text", "int", "float"].contains(&p["type"].as_str().unwrap())
        })?;
        Some((
            id,
            p["name"].as_str().unwrap().to_string(),
            p["type"].as_str().unwrap().to_string(),
        ))
    })
    .expect("some item has a read-only property");
    let changed = if kind == "text" {
        serde_json::json!("not what it was")
    } else {
        serde_json::json!(123)
    };
    assert_invalid(
        set(
            &mut ws,
            &[&id],
            serde_json::json!({ name.clone(): changed }),
        ),
        &[&id, &name, "read-only"],
    );
    // Its own value is no change, and is accepted.
    let now = value_of(&mut ws, &id, &name).unwrap();
    set(&mut ws, &[&id], serde_json::json!({ name: now })).unwrap();
}

#[test]
fn unknown_net_refused_then_created() {
    let mut ws = opened("unknown_net_refused_then_created");
    let (_, pad, pad_id, _) = track_and_pad(&mut ws);
    assert_invalid(
        set(&mut ws, &[&pad], serde_json::json!({"Net": "BRAND_NEW"})),
        &["BRAND_NEW", "create_nets"],
    );
    let (result, change_set) = ws
        .execute(
            Envelope::new(set_command(
                &[&pad],
                serde_json::json!({"Net": "BRAND_NEW"}),
                true,
                false,
            )),
            Origin::Agent {
                client: "test".into(),
            },
        )
        .unwrap();
    assert_eq!(result["nets_added"], serde_json::json!(["BRAND_NEW"]));
    let change_set = change_set.expect("the board changed");
    assert_eq!(change_set.nets, ["BRAND_NEW"]);
    assert!(change_set.nets_removed.is_empty());
    assert_eq!(value_of(&mut ws, &pad_id, "Net").unwrap(), "BRAND_NEW");
    let listed = |ws: &mut Workspace| {
        run(
            ws,
            Command::ListNets {
                net: Some("BRAND_NEW".into()),
                name_contains: None,
            },
        )
    };
    assert!(listed(&mut ws).is_ok());

    // Undo takes the net off the board, and says so.
    let (_, undone) = ws
        .execute(
            Envelope::new(Command::Undo),
            Origin::Agent {
                client: "test".into(),
            },
        )
        .unwrap();
    assert_eq!(undone.unwrap().nets_removed, ["BRAND_NEW"]);
    assert_eq!(listed(&mut ws).unwrap_err().code, ErrorCode::NotFound);
    // Redo brings it back, as a new net.
    let (_, redone) = ws
        .execute(
            Envelope::new(Command::Redo),
            Origin::Agent {
                client: "test".into(),
            },
        )
        .unwrap();
    assert_eq!(redone.unwrap().nets, ["BRAND_NEW"]);
    assert!(listed(&mut ws).is_ok());
}

#[test]
fn net_change_onto_another_nets_pad_reports_shorted() {
    let mut ws = opened("net_change_onto_another_nets_pad_reports_shorted");
    let (track, pad, pad_id, net) = track_and_pad(&mut ws);
    let nets = run(
        &mut ws,
        Command::ListNets {
            net: None,
            name_contains: None,
        },
    )
    .unwrap();
    let other = nets["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["name"].as_str().unwrap())
        .find(|n| *n != net)
        .unwrap()
        .to_string();
    let result = set(&mut ws, &[&pad], serde_json::json!({"Net": other})).unwrap();
    let shorted = result["shorted"].as_array().unwrap();
    assert!(!shorted.is_empty(), "{result}");
    for short in shorted {
        assert_ne!(short["net"], short["other_net"], "{short}");
    }
    // The pad keeps the net it was given, and the track it sits on stays on its old net, or
    // takes the new one: either way the two are on different nets, and the pair is listed
    // once, from whichever end comes first.
    let pair = |s: &&Value| {
        let ends = [s["id"].as_str().unwrap(), s["touches"].as_str().unwrap()];
        ends.contains(&pad_id.as_str()) && ends.contains(&track.as_str())
    };
    assert_eq!(shorted.iter().filter(pair).count(), 1, "{result}");
}

#[test]
fn locked_needs_include_locked() {
    let mut ws = opened("locked_needs_include_locked");
    let track = first_of(&mut ws, "track");
    set(&mut ws, &[&track], serde_json::json!({"Locked": true})).unwrap();
    assert_invalid(
        set(&mut ws, &[&track], serde_json::json!({"Width": 0.7})),
        &[&track, "locked", "include_locked"],
    );
    // The lock is the board's before the call: unlocking in the same call doesn't count.
    assert_invalid(
        set(
            &mut ws,
            &[&track],
            serde_json::json!({"Locked": false, "Width": 0.7}),
        ),
        &[&track, "unlock it first", "include_locked"],
    );
    run(
        &mut ws,
        set_command(&[&track], serde_json::json!({"Width": 0.7}), false, true),
    )
    .unwrap();
    assert_eq!(value_of(&mut ws, &track, "Width").unwrap(), "0.7");

    // A pad of a locked footprint is locked too.
    let (_, pad, _, _) = track_and_pad(&mut ws);
    let reference = pad.rsplit_once('.').unwrap().0.to_string();
    set(&mut ws, &[&reference], serde_json::json!({"Locked": true})).unwrap();
    assert_invalid(
        set(&mut ws, &[&pad], serde_json::json!({"Size X": 3.3})),
        &[&pad, "locked"],
    );
    // A field or a drawing of it isn't, as `BOARD_ITEM::IsLocked` doesn't ask the footprint.
    let field = reference_field(&ws, &reference);
    let done = set(&mut ws, &[&field], serde_json::json!({"Height": 2.2})).unwrap();
    assert_eq!(done["changed"][0]["reference"], reference, "{done}");
    let drawing = {
        let board = &ws.documents()[0].board;
        let fp = lf_api::resolve(board, &reference).unwrap();
        let Some(lf_board::BoardItem::Footprint(fp)) = board.item(&fp) else {
            panic!("{reference} is not a footprint");
        };
        fp.drawings
            .iter()
            .find(|d| matches!(board.item(d), Some(lf_board::BoardItem::Shape(_))))
            .unwrap()
            .to_string()
    };
    let done = set(&mut ws, &[&drawing], serde_json::json!({"Line Width": 0.3})).unwrap();
    assert_eq!(done["changed"][0]["reference"], reference, "{done}");
}

/// The UUID of a footprint's Reference field.
fn reference_field(ws: &Workspace, reference: &str) -> String {
    let board = &ws.documents()[0].board;
    let fp = lf_api::resolve(board, reference).unwrap();
    let Some(lf_board::BoardItem::Footprint(fp)) = board.item(&fp) else {
        panic!("{reference} is not a footprint");
    };
    fp.fields
        .iter()
        .find(|f| matches!(board.item(f), Some(lf_board::BoardItem::Field(field)) if field.name() == "Reference"))
        .unwrap()
        .to_string()
}

#[test]
fn locked_can_be_unlocked() {
    let mut ws = opened("locked_can_be_unlocked");
    let track = first_of(&mut ws, "track");
    set(&mut ws, &[&track], serde_json::json!({"Locked": true})).unwrap();
    set(&mut ws, &[&track], serde_json::json!({"Locked": false})).unwrap();
    assert_eq!(value_of(&mut ws, &track, "Locked").unwrap(), "false");
}

#[test]
fn set_properties_goes_in_a_batch() {
    let mut ws = opened("set_properties_goes_in_a_batch");
    let track = first_of(&mut ws, "track");
    let width = value_of(&mut ws, &track, "Width").unwrap();
    let before = revision(&mut ws);
    let batch: Command = serde_json::from_value(serde_json::json!({
        "command": "batch",
        "commands": [
            {"command": "set_properties", "ids": [track], "properties": {"Width": 0.9}},
            {"command": "move_footprint", "id": "U1", "x": 120.0, "y": 80.0},
        ],
    }))
    .unwrap();
    let result = run(&mut ws, batch).unwrap();
    assert_eq!(result["revision"], before + 1);
    assert_eq!(value_of(&mut ws, &track, "Width").unwrap(), "0.9");
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(value_of(&mut ws, &track, "Width").unwrap(), width);
}

fn fonts_installed() -> bool {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return false;
    }
    true
}

/// The outline-font text of issue14549: `DEBUG` in bold Calibri, mirrored on the back.
const CALIBRI_TEXT: &str = "8966225b-8a98-45ac-9e7e-e1a7fe2449ee";

/// The render cache of item `id`.
fn cache_of(ws: &Workspace, id: &str) -> Option<lf_board::RenderCache> {
    let board = &ws.documents()[0].board;
    let key = lf_board::Kiid::parse(id).unwrap();
    let eda = match board.item(&key) {
        Some(lf_board::BoardItem::Text(t)) => &t.text,
        Some(lf_board::BoardItem::Field(f)) => &f.text.text,
        Some(lf_board::BoardItem::TextBox(tb)) => &tb.text,
        Some(lf_board::BoardItem::Dimension(d)) => &d.text.text,
        _ => panic!("{id} is not a text"),
    };
    eda.render_cache.clone()
}

/// The cache `EDA_TEXT::GetRenderCache` gives item `id` as the board holds it now, in the font
/// the system's lookup finds.
fn laid_out(ws: &Workspace, id: &str) -> lf_board::RenderCache {
    use lf_board::FontResolver;
    let doc = &ws.documents()[0];
    let board = &doc.board;
    let key = lf_board::Kiid::parse(id).unwrap();
    let owners = lf_board::outline_text::footprint_owners(board);
    let item = board.item(&key).unwrap();
    let placement = lf_board::text_placement(item, owners.get(&key).copied()).unwrap();
    let a = &placement.text.attributes;
    let font = lf_font::SystemFonts::new()
        .resolve(&a.font_name, a.bold, a.italic, &board.embedded_files)
        .expect("fontconfig finds a font");
    let variables = doc
        .project_settings()
        .map(|p| p.text_variables.clone())
        .unwrap_or_default();
    let resolved = placement.resolved_text(board, &variables);
    let shown = placement.shown_text(&resolved, font.as_ref());
    placement.layout(&shown, font.as_ref())
}

/// Every property whose setter clears the render cache in KiCad lays an outline-font text out
/// again in the same commit, and its undo puts the old cache back exactly.
#[test]
fn outline_font_text_is_laid_out_again() {
    if !fonts_installed() {
        return;
    }
    let mut ws = opened_copy(
        "outline_font_text_is_laid_out_again",
        "qa/data/pcbnew",
        "issue14549",
    );
    ws.set_fonts(std::sync::Arc::new(lf_font::SystemFonts::new()));
    let before = cache_of(&ws, CALIBRI_TEXT).expect("read with a cache");
    for properties in [
        serde_json::json!({"Text": "RELEASE"}),
        serde_json::json!({"Font": "Liberation Mono"}),
        serde_json::json!({"Bold": false}),
        serde_json::json!({"Italic": true}),
        serde_json::json!({"Height": 2.5}),
        serde_json::json!({"Orientation": 90}),
        serde_json::json!({"Mirrored": false}),
        serde_json::json!({"Horizontal Justification": "Right"}),
        serde_json::json!({"Vertical Justification": "Top"}),
    ] {
        let revision_before = revision(&mut ws);
        let result = set(&mut ws, &[CALIBRI_TEXT], properties.clone())
            .unwrap_or_else(|e| panic!("{properties}: {e:?}"));
        assert_eq!(
            result["revision"],
            revision_before + 1,
            "{properties}: {result}"
        );
        let cache = cache_of(&ws, CALIBRI_TEXT).expect("laid out");
        assert_ne!(cache, before, "{properties}");
        assert_eq!(cache, laid_out(&ws, CALIBRI_TEXT), "{properties}");
        assert!(result["fonts_used"].is_object(), "{properties}: {result}");
        run(&mut ws, Command::Undo).unwrap();
        assert_eq!(
            cache_of(&ws, CALIBRI_TEXT),
            Some(before.clone()),
            "{properties}: the undo puts the old cache back"
        );
    }
}

/// A result that lays text out says which font stood in for the face it asked for.
#[test]
fn fonts_used_names_the_font_that_stands_in() {
    if !fonts_installed() {
        return;
    }
    let to = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-properties/fonts_used_names_the_font_that_stands_in");
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/text/outline-fonts.kicad_pcb"),
        to.join("outline-fonts.kicad_pcb"),
    )
    .unwrap();
    let mut ws = Workspace::new(&to);
    ws.set_fonts(std::sync::Arc::new(lf_font::SystemFonts::new()));
    run(
        &mut ws,
        Command::OpenBoard {
            path: "outline-fonts.kicad_pcb".into(),
        },
    )
    .unwrap();
    let ubuntu = "7e7e0000-0000-4000-8000-000000000005";
    let result = set(
        &mut ws,
        &[ubuntu],
        serde_json::json!({"Text": "Noto Sans stands in"}),
    )
    .unwrap();
    assert_eq!(result["fonts_used"]["Ubuntu Sans"], "Noto Sans", "{result}");
    assert_eq!(cache_of(&ws, ubuntu), Some(laid_out(&ws, ubuntu)));
    // A change that keeps the cache lays nothing out.
    let result = set(&mut ws, &[ubuntu], serde_json::json!({"Locked": true})).unwrap();
    assert!(result.get("fonts_used").is_none(), "{result}");
}

/// Without a font lookup, a change that would lay an outline-font text out again is refused,
/// naming the font it can't find.
#[test]
fn without_a_resolver_outline_edits_are_still_refused() {
    let mut ws = opened_copy(
        "without_a_resolver_outline_edits_are_still_refused",
        "qa/data/pcbnew",
        "issue14549",
    );
    let before = cache_of(&ws, CALIBRI_TEXT);
    for properties in [
        serde_json::json!({"Height": 2.5}),
        serde_json::json!({"Font": "Liberation Mono"}),
        serde_json::json!({"Bold": false}),
        serde_json::json!({"Italic": true}),
        serde_json::json!({"Orientation": 90}),
        serde_json::json!({"Mirrored": false}),
        serde_json::json!({"Horizontal Justification": "Right"}),
        serde_json::json!({"Text": "RELEASE", "Height": 2.5}),
    ] {
        let e = set(&mut ws, &[CALIBRI_TEXT], properties.clone()).expect_err("the call is refused");
        assert_eq!(e.code, ErrorCode::Unsupported, "{properties}: {e:?}");
        // The message names the font the text would need: the new one for a new font.
        let face = properties["Font"].as_str().unwrap_or("Calibri");
        assert!(e.message.contains(face), "{properties}: {e:?}");
        assert!(!e.message.contains("ported"), "{properties}: {e:?}");
    }
    assert_eq!(cache_of(&ws, CALIBRI_TEXT), before);
    assert_eq!(revision(&mut ws), 0);
    // A change that keeps the cache still goes through.
    set(
        &mut ws,
        &[CALIBRI_TEXT],
        serde_json::json!({"Locked": true}),
    )
    .unwrap();
    // So does a change to the text alone, which went through before Leadframe laid text out:
    // the text loses its glyphs and is drawn approximately.
    set(
        &mut ws,
        &[CALIBRI_TEXT],
        serde_json::json!({"Locked": false}),
    )
    .unwrap();
    set(
        &mut ws,
        &[CALIBRI_TEXT],
        serde_json::json!({"Text": "RELEASE"}),
    )
    .unwrap();
    assert_eq!(cache_of(&ws, CALIBRI_TEXT), None);
}

/// Leadframe's outline-font board with a stand-in glyph cached for each of U7's fields, as a
/// board saved by KiCad carries them.
fn outline_board_with_cached_fields() -> String {
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/text/outline-fonts.kicad_pcb");
    let text = std::fs::read_to_string(src).unwrap();
    let footprint = text
        .find("(footprint \"Leadframe:Outline_Fields\"")
        .unwrap();
    let start = footprint
        + text[footprint..]
            .find("\t\t(property \"Reference\"")
            .unwrap();
    let end = start
        + text[start..]
            .find("\t\t(duplicate_pad_numbers_are_jumpers")
            .unwrap();
    let cache =
        "\t\t\t(render_cache \"x\" 0 (polygon (pts (xy 250 42) (xy 251 42) (xy 251 41))))\n";
    let fields = text[start..end].replace(
        "\t\t)\n\t\t(property",
        &format!("{cache}\t\t)\n\t\t(property"),
    );
    let fields = format!("{}{cache}\t\t)\n", fields.strip_suffix("\t\t)\n").unwrap());
    format!("{}{fields}{}", &text[..start], &text[end..])
}

/// Without a font lookup, a footprint whose fields are in an outline font can still be
/// renamed, as before Leadframe laid text out: its reference loses its glyphs and is drawn
/// approximately, and an undo puts them back.
#[test]
fn without_a_resolver_a_footprint_with_outline_fields_is_renamed() {
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../target/tmp/lf-api-properties/without_a_resolver_a_footprint_with_outline_fields_is_renamed",
    );
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(
        to.join("outline-fonts.kicad_pcb"),
        outline_board_with_cached_fields(),
    )
    .unwrap();
    let mut ws = Workspace::new(&to);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "outline-fonts.kicad_pcb".into(),
        },
    )
    .unwrap();
    let field = reference_field(&ws, "U7");
    let before = cache_of(&ws, &field).expect("read with its cache");
    set(&mut ws, &["U7"], serde_json::json!({"Reference": "U70"})).unwrap();
    assert_eq!(
        value_of(&mut ws, "U70", "Reference").as_deref(),
        Some("U70")
    );
    assert_eq!(cache_of(&ws, &field), None);
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(cache_of(&ws, &field), Some(before));
}

/// A property given the value the text already has changes nothing: the glyphs stay and
/// nothing is laid out.
#[test]
fn an_outline_font_property_set_to_its_value_changes_nothing() {
    if !fonts_installed() {
        return;
    }
    let mut ws = opened_copy(
        "an_outline_font_property_set_to_its_value_changes_nothing",
        "qa/data/pcbnew",
        "issue14549",
    );
    ws.set_fonts(std::sync::Arc::new(lf_font::SystemFonts::new()));
    let before = cache_of(&ws, CALIBRI_TEXT);
    let result = set(&mut ws, &[CALIBRI_TEXT], serde_json::json!({"Bold": true})).unwrap();
    assert_eq!(result["changed"], serde_json::json!([]), "{result}");
    assert!(result.get("fonts_used").is_none(), "{result}");
    assert_eq!(revision(&mut ws), 0);
    assert_eq!(cache_of(&ws, CALIBRI_TEXT), before);
}

#[test]
fn the_set_properties_tool_is_listed() {
    let tool = lf_api::schema::commands()
        .into_iter()
        .find(|c| c.name == "set_properties")
        .expect("set_properties is a command");
    for code in [
        "invalid_argument",
        "not_found",
        "ambiguous_ref",
        "unsupported",
        "revision_mismatch",
    ] {
        assert!(tool.description.contains(code), "{code}");
    }
    assert_eq!(tool.result, Some("set_properties_result"));
    assert!(tool.input_schema["properties"].get("frame").is_some());
}

/// A footprint's position and reference set together: its pads follow it, its reference field
/// takes the text, and one undo takes back all of it.
#[test]
fn a_footprints_position_and_reference_carry_its_children() {
    let mut ws = opened("a_footprints_position_and_reference_carry_its_children");
    let (_, pad, pad_id, _) = track_and_pad(&mut ws);
    let reference = pad.rsplit_once('.').unwrap().0.to_string();
    let x = |ws: &mut Workspace, id: &str| -> f64 {
        value_of(ws, id, "Position X").unwrap().parse().unwrap()
    };
    let field = reference_field(&ws, &reference);
    let field_x = |ws: &Workspace| -> f64 {
        let board = &ws.documents()[0].board;
        let page = lf_inspect::Frame::default().resolve(board);
        let key = lf_board::Kiid::parse(&field).unwrap();
        lf_inspect::item_properties(board, &key, &page)
            .into_iter()
            .find(|p| p.name == "Position X")
            .unwrap()
            .value
            .parse()
            .unwrap()
    };
    let (fp_x, pad_x, ref_x) = (x(&mut ws, &reference), x(&mut ws, &pad_id), field_x(&ws));
    let result = set(
        &mut ws,
        &[&reference],
        serde_json::json!({"Position X": fp_x + 5.0, "Reference": "MOVED1"}),
    )
    .unwrap();
    assert_eq!(result["changed"].as_array().unwrap().len(), 1, "{result}");
    assert!((x(&mut ws, &pad_id) - (pad_x + 5.0)).abs() < 1e-6);
    assert!((field_x(&ws) - (ref_x + 5.0)).abs() < 1e-6);
    assert_eq!(value_of(&mut ws, "MOVED1", "Reference").unwrap(), "MOVED1");
    run(&mut ws, Command::Undo).unwrap();
    assert!((x(&mut ws, &pad_id) - pad_x).abs() < 1e-6);
    assert!(value_of(&mut ws, &reference, "Reference").is_some());
}

/// A refused call changes nothing, whichever item refuses: an unknown id after a good one, or a
/// pad that KiCad's pad checks refuse, whose message the error carries.
#[test]
fn a_refused_call_changes_nothing() {
    let mut ws = opened("a_refused_call_changes_nothing");
    let track = first_of(&mut ws, "track");
    let width = value_of(&mut ws, &track, "Width").unwrap();
    let before = revision(&mut ws);
    let e = set(
        &mut ws,
        &[&track, "NO_SUCH_PART"],
        serde_json::json!({"Width": 0.9}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
    assert_eq!(revision(&mut ws), before);
    assert_eq!(value_of(&mut ws, &track, "Width").unwrap(), width);

    // A through-hole pad with no hole fails KiCad's pad check, as the pad dialog's OK does.
    let (_, pad, _, _) = track_and_pad(&mut ws);
    assert_invalid(
        set(
            &mut ws,
            &[&track, &pad],
            serde_json::json!({"Width": 0.9, "Hole Size X": 0}),
        ),
        &[&pad, "Through hole pad has no hole."],
    );
    assert_eq!(revision(&mut ws), before);
    assert_eq!(value_of(&mut ws, &track, "Width").unwrap(), width);
}

/// `create_nets` works inside a batch, and a batch that fails takes the net it made back off.
#[test]
fn create_nets_in_a_batch() {
    let mut ws = opened("create_nets_in_a_batch");
    let (_, pad, _, _) = track_and_pad(&mut ws);
    let listed = |ws: &mut Workspace, net: &str| {
        run(
            ws,
            Command::ListNets {
                net: Some(net.into()),
                name_contains: None,
            },
        )
        .is_ok()
    };
    let batch = |steps: Value| -> Command {
        serde_json::from_value(serde_json::json!({"command": "batch", "commands": steps})).unwrap()
    };
    run(
        &mut ws,
        batch(serde_json::json!([
            {"command": "set_properties", "ids": [pad], "properties": {"Net": "IN_A_BATCH"}, "create_nets": true},
        ])),
    )
    .unwrap();
    assert!(listed(&mut ws, "IN_A_BATCH"));

    let before = revision(&mut ws);
    let e = run(
        &mut ws,
        batch(serde_json::json!([
            {"command": "set_properties", "ids": [pad], "properties": {"Net": "NEVER_MADE"}, "create_nets": true},
            {"command": "move_footprint", "id": "NO_SUCH_PART", "x": 1.0, "y": 1.0},
        ])),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert_eq!(revision(&mut ws), before);
    assert!(!listed(&mut ws, "NEVER_MADE"));
    assert!(ws.documents()[0].board.find_net("NEVER_MADE").is_none());
}

#[test]
fn a_ratio_read_back_is_no_change() {
    let mut ws = opened_copy(
        "a_ratio_read_back_is_no_change",
        "demos/stickhub",
        "StickHub",
    );
    let pad = first_of(&mut ws, "pad");
    set(
        &mut ws,
        &[&pad],
        serde_json::json!({"Corner Radius Ratio": 0.1428571429}),
    )
    .unwrap();
    let read = value_of(&mut ws, &pad, "Corner Radius Ratio").unwrap();
    assert_eq!(read, "0.1428571429");
    let before = revision(&mut ws);
    let result = set(
        &mut ws,
        &[&pad],
        serde_json::json!({"Corner Radius Ratio": read}),
    )
    .unwrap();
    assert_eq!(revision(&mut ws), before);
    assert!(result["changed"].as_array().unwrap().is_empty(), "{result}");
}

#[test]
fn a_tiny_change_to_a_locked_item_is_refused() {
    let mut ws = opened("a_tiny_change_to_a_locked_item_is_refused");
    let (_, pad, _, _) = track_and_pad(&mut ws);
    let reference = pad.rsplit_once('.').unwrap().0.to_string();
    set(&mut ws, &[&reference], serde_json::json!({"Locked": true})).unwrap();
    let current: f64 = value_of(&mut ws, &reference, "Orientation")
        .unwrap()
        .parse()
        .unwrap();
    let before = revision(&mut ws);
    assert_invalid(
        set(
            &mut ws,
            &[&reference],
            serde_json::json!({"Orientation": current + 1e-7}),
        ),
        &[&reference, "locked"],
    );
    assert_eq!(revision(&mut ws), before);
}

/// `PCB_DRILL_MAP::SetLayerProp` ignores a layer that isn't a documentation layer, so
/// `Layer = F.Cu` on a track and a drill map together moves the track and leaves the map, as
/// KiCad's panel sets a mixed selection's layer on each item in turn.
#[test]
fn a_copper_layer_moves_a_track_and_leaves_a_drill_map() {
    use lf_board::{BoardItem, PcbLayerId};
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-properties")
        .join("a_copper_layer_moves_a_track_and_leaves_a_drill_map");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb"),
        dir.join("board.kicad_pcb"),
    )
    .unwrap();
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "board.kicad_pcb".into(),
        },
    )
    .unwrap();
    let board = &ws.documents()[0].board;
    let (track, map, map_layer) = {
        let track = board
            .items()
            .find_map(|(id, item)| match item {
                BoardItem::Track(t) if t.layer != PcbLayerId::F_CU => Some(*id),
                _ => None,
            })
            .expect("a track off F.Cu");
        let (map, layer) = board
            .items()
            .find_map(|(id, item)| match item {
                BoardItem::DrillMap(m) => Some((*id, m.layer)),
                _ => None,
            })
            .expect("a drill map");
        (track, map, layer)
    };
    run(
        &mut ws,
        serde_json::from_value(serde_json::json!({
            "command": "set_properties",
            "ids": [track.to_string(), map.to_string()],
            "properties": {"Layer": "F.Cu"},
        }))
        .unwrap(),
    )
    .unwrap();
    let board = &ws.documents()[0].board;
    assert!(matches!(board.item(&track), Some(BoardItem::Track(t)) if t.layer == PcbLayerId::F_CU));
    assert!(matches!(board.item(&map), Some(BoardItem::DrillMap(m)) if m.layer == map_layer));
}
