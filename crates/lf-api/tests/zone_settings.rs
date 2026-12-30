// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{ApiError, Envelope, ErrorCode, Workspace};
use lf_board::{BoardItem, Kiid};
use lf_commit::Origin;
use serde_json::{Value, json};

/// The three zones `opened` adds, by their places.
struct Zones {
    copper: String,
    silk: String,
    rule: String,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn run(ws: &mut Workspace, command: Value) -> Result<Value, ApiError> {
    let envelope: Envelope = serde_json::from_value(command).unwrap();
    ws.execute(envelope, Origin::default()).map(|o| o.0)
}

fn ok(ws: &mut Workspace, command: Value) -> Value {
    run(ws, command).unwrap()
}

fn zone(id: &str, layer: &str, extra: &str) -> Value {
    json!({"sexpr": format!(
        "(zone (net 0) (net_name \"\") (layer \"{layer}\") (uuid \"{id}\") (hatch edge 0.5) \
         {extra} (connect_pads (clearance 0.5)) (min_thickness 0.25) \
         (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) \
         (polygon (pts (xy 10 10) (xy 20 10) (xy 20 20) (xy 10 20))))"
    )})
}

/// The pic_programmer demo with a copper zone, a silk screen zone and a rule area added, or
/// `None` where KiCad isn't vendored.
fn opened(name: &str) -> Option<(Workspace, Zones)> {
    let demo = root().join("vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    if !demo.is_file() {
        return None;
    }
    let dir = root().join("target/tmp/lf-api-zone-settings").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(demo, dir.join("b.kicad_pcb")).unwrap();
    let mut ws = Workspace::new(dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "b.kicad_pcb"}),
    );
    let keepout = "(keepout (tracks not_allowed) (vias not_allowed) (pads allowed) \
                   (copperpour allowed) (footprints allowed))";
    let added = ok(
        &mut ws,
        json!({"command": "add_items", "items": [
            zone("acacacac-0000-4000-8000-000000000001", "F.Cu", ""),
            zone("acacacac-0000-4000-8000-000000000002", "F.SilkS", ""),
            zone("acacacac-0000-4000-8000-000000000003", "F.Cu", keepout),
        ]}),
    );
    let id = |i: usize| added["added"][i].as_str().unwrap().to_string();
    let zones = Zones {
        copper: id(0),
        silk: id(1),
        rule: id(2),
    };
    Some((ws, zones))
}

fn item(ws: &mut Workspace, id: &str) -> Value {
    ok(ws, json!({"command": "get_item", "id": id}))
}

fn settings(ws: &mut Workspace, id: &str) -> Value {
    item(ws, id)["zone_settings"].clone()
}

fn set(ws: &mut Workspace, id: &str, settings: Value) -> Result<Value, ApiError> {
    run(
        ws,
        json!({"command": "set_zone_settings", "id": id, "settings": settings}),
    )
}

fn revision(ws: &mut Workspace) -> Value {
    ok(ws, json!({"command": "board_summary"}))["revision"].clone()
}

#[test]
fn get_item_gives_the_settings_of_each_kind() {
    let Some((mut ws, z)) = opened("get") else {
        return;
    };
    let copper = settings(&mut ws, &z.copper);
    assert_eq!(copper["layers"], json!(["F.Cu"]));
    assert_eq!(copper["net"], "");
    assert_eq!(copper["clearance_mm"], 0.5);
    assert_eq!(copper["outline_display"], "hatched");
    assert!(copper.get("keep_out").is_none());
    let silk = settings(&mut ws, &z.silk);
    assert_eq!(silk["min_width_mm"], 0.25);
    assert!(silk.get("net").is_none());
    let rule = settings(&mut ws, &z.rule);
    assert_eq!(rule["keep_out"]["tracks"], true);
    assert_eq!(rule["keep_out"]["pads"], false);
    assert!(rule.get("min_width_mm").is_none());
}

#[test]
fn the_settings_get_item_gave_are_no_change() {
    let Some((mut ws, z)) = opened("same") else {
        return;
    };
    let before = revision(&mut ws);
    for id in [&z.copper, &z.silk, &z.rule] {
        let same = settings(&mut ws, id);
        set(&mut ws, id, same).unwrap();
    }
    assert_eq!(revision(&mut ws), before);
}

#[test]
fn new_settings_are_one_undo_step_and_leave_the_fill_stale() {
    let Some((mut ws, z)) = opened("undo") else {
        return;
    };
    let before = settings(&mut ws, &z.copper);
    let changed = json!({
        "layers": ["F.Cu", "B.Cu"],
        "net": "GND",
        "name": "pour",
        "min_width_mm": 0.3,
        "pad_connection": "solid",
        "fill_mode": "hatch",
        "hatch_width_mm": 1.0,
        "hatch_gap_mm": 1.5,
        "hatch_offsets": [{"layer": "B.Cu", "x_mm": 0.5, "y_mm": 0.0}],
        "island_removal": "below_area_limit",
        "min_island_area_mm2": 4.0
    });
    set(&mut ws, &z.copper, changed.clone()).unwrap();
    let after = item(&mut ws, &z.copper);
    assert_eq!(after["fill_stale"], true);
    for (key, value) in changed.as_object().unwrap() {
        assert_eq!(&after["zone_settings"][key], value, "{key}");
    }
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(settings(&mut ws, &z.copper), before);
}

#[test]
fn a_rule_area_takes_its_keep_outs_and_placement() {
    let Some((mut ws, z)) = opened("rule") else {
        return;
    };
    let wanted = json!({
        "keep_out": {"tracks": false, "vias": false, "pads": true, "zone_fills": true,
                     "footprints": false},
        "placement": {"enabled": true, "source_type": "group", "source": "supply"}
    });
    set(&mut ws, &z.rule, wanted.clone()).unwrap();
    let after = settings(&mut ws, &z.rule);
    assert_eq!(after["keep_out"], wanted["keep_out"]);
    assert_eq!(after["placement"], wanted["placement"]);
}

/// As KiCad's OK: a rule area loses the priority its file gave it, with nothing else changed.
#[test]
fn a_rule_areas_priority_is_cleared() {
    let Some((mut ws, _)) = opened("priority") else {
        return;
    };
    let extra = "(priority 3) (keepout (tracks not_allowed) (vias allowed) (pads allowed) \
                 (copperpour allowed) (footprints allowed))";
    let added = ok(
        &mut ws,
        json!({"command": "add_items", "items": [
            zone("acacacac-0000-4000-8000-000000000004", "F.Cu", extra),
        ]}),
    );
    let rule = added["added"][0].as_str().unwrap().to_string();
    let id = Kiid::parse(&rule).unwrap();
    let priority = |ws: &Workspace| match ws.documents()[0].board.item(&id) {
        Some(BoardItem::Zone(zone)) => zone.priority,
        _ => panic!("a zone"),
    };
    assert_eq!(priority(&ws), 3);
    set(&mut ws, &rule, json!({})).unwrap();
    assert_eq!(priority(&ws), 0);
}

/// Clearing the priority doesn't stand in the way of unlocking.
#[test]
fn a_locked_rule_area_with_a_priority_unlocks() {
    let Some((mut ws, _)) = opened("unlock") else {
        return;
    };
    let extra = "(locked yes) (priority 3) (keepout (tracks not_allowed) (vias allowed) \
                 (pads allowed) (copperpour allowed) (footprints allowed))";
    let added = ok(
        &mut ws,
        json!({"command": "add_items", "items": [
            zone("acacacac-0000-4000-8000-000000000005", "F.Cu", extra),
        ]}),
    );
    let rule = added["added"][0].as_str().unwrap().to_string();
    assert_eq!(settings(&mut ws, &rule)["locked"], true);
    set(&mut ws, &rule, json!({"locked": false})).unwrap();
    assert_eq!(settings(&mut ws, &rule)["locked"], false);
}

/// Only the copper zone dialog has a least width.
#[test]
fn a_non_copper_zone_takes_a_narrow_minimum_width() {
    let Some((mut ws, z)) = opened("narrow") else {
        return;
    };
    set(&mut ws, &z.silk, json!({"min_width_mm": 0.01})).unwrap();
    assert_eq!(settings(&mut ws, &z.silk)["min_width_mm"], 0.01);
}

#[test]
fn refuses_what_the_dialogs_refuse() {
    let Some((mut ws, z)) = opened("refused") else {
        return;
    };
    let before = revision(&mut ws);
    for (id, wrong) in [
        (&z.silk, json!({"net": "GND"})),
        (&z.rule, json!({"clearance_mm": 1.0})),
        (
            &z.copper,
            json!({"keep_out": {"tracks": true, "vias": true, "pads": true,
                                     "zone_fills": true, "footprints": true}}),
        ),
        (&z.copper, json!({"layers": []})),
        (&z.copper, json!({"layers": ["F.SilkS"]})),
        (&z.silk, json!({"layers": ["F.Cu"]})),
        (&z.copper, json!({"net": "no such net"})),
        (&z.copper, json!({"clearance_mm": 101.0})),
        (&z.copper, json!({"min_width_mm": 0.01})),
        (&z.copper, json!({"spoke_width_mm": 0.1})),
        (&z.copper, json!({"hatch_pitch_mm": 3.0})),
        (
            &z.copper,
            json!({"fill_mode": "hatch", "hatch_width_mm": 0.1}),
        ),
    ] {
        let error = set(&mut ws, id, wrong.clone()).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidArgument, "{wrong}");
    }
    assert_eq!(revision(&mut ws), before);
}

#[test]
fn a_locked_zone_needs_include_locked() {
    let Some((mut ws, z)) = opened("locked") else {
        return;
    };
    set(&mut ws, &z.copper, json!({"locked": true})).unwrap();
    let error = set(&mut ws, &z.copper, json!({"name": "a"})).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidArgument, "{}", error.message);
    ok(
        &mut ws,
        json!({"command": "set_zone_settings", "id": &z.copper, "settings": {"name": "a"},
               "include_locked": true}),
    );
    set(&mut ws, &z.copper, json!({"locked": false})).unwrap();
}
