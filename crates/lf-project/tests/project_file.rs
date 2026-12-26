// Ported from KiCad: qa/tests/common/test_project_file.cpp (NoRewriteWhenUnchanged, WorkspaceLibrarySourcesKeepUnknownKeys, Ipc2581ExplicitEmptySectionsRoundTrips, AliasMigrationPreservesNonemptyDefinitions, LegacyFieldNameTemplatesSurviveMigration), qa/tests/common/test_nested_settings.cpp (DefaultFillDoesNotChurnExistingFile, RemovedKeyInDeepNestedMapIsDroppedFromFile, MigratedSaveDropsRenamedKey, AbsentDefaultIsModifiedWhenNotResetIfMissing), qa/tests/common/test_net_settings.cpp (RemovedChainNetclassIsDroppedFromProjectFile), qa/tests/pcbnew/test_board_design_settings.cpp (MigratedSaveDropsRenamedKeys, LoadTimeConvertedKeysDropOnSave, OneMalformedPresetDoesNotDropTheRest, AnAbsurdPresetPitchIsClampedOnLoad) @ 717864d
// Deliberate differences: KiCad's tests drive its settings classes through C++ members, a settings manager and files on disk; these drive `ProjectFile` through its JSON tree and text. The nested settings tests use test-only settings classes; these use the real nested settings of a project file that behave the same way (`net_settings` for a map that drops removed keys and for default fill, `board.design_settings` for a migration that renames keys and for a setting kept when the file omits it). A project file holds no legacy `.pro` import, so the legacy field name test gives the field names in the string form that import leaves.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::Path;
use std::sync::LazyLock;

use lf_project::{ProjectFile, to_kicad_json};
use serde_json::{Value, json};

/// A file under `vendor/kicad`, read when a test first needs it, so the tests build without
/// the submodule.
fn vendored(path: &str) -> String {
    let full = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(path);
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{}: {e}", full.display()))
}

static DEMO_WITH_PADS_DEFAULTS: LazyLock<String> =
    LazyLock::new(|| vendored("demos/multichannel/multichannel_mixer.kicad_pro"));
static KITCHEN_SINK: LazyLock<String> =
    LazyLock::new(|| vendored("qa/data/pcbnew/api_kitchen_sink.kicad_pro"));
static CTRL_BOARD: LazyLock<String> =
    LazyLock::new(|| vendored("qa/data/common/git/mdw_ctrl_board/ctrl-board.kicad_pro"));

fn parse(text: &str, file_name: &str) -> ProjectFile {
    ProjectFile::parse(text, file_name).unwrap()
}

fn written(p: &ProjectFile) -> Value {
    serde_json::from_str(&p.to_text()).unwrap()
}

/// `CTRL_BOARD` after `edit`, as text.
fn ctrl_board(edit: impl FnOnce(&mut Value)) -> String {
    let mut doc: Value = serde_json::from_str(&CTRL_BOARD).unwrap();
    edit(&mut doc);
    to_kicad_json(&doc)
}

/// The fixture's save: the project with `edit`, its minimum clearance raised by 0.05 mm,
/// written.
fn save_ctrl_board(edit: impl FnOnce(&mut Value)) -> Value {
    let mut p = parse(&ctrl_board(edit), "ctrl-board.kicad_pro");
    let rules = &mut p.settings_mut()["board"]["design_settings"]["rules"];
    let clearance = rules["min_clearance"].as_f64().unwrap();
    rules["min_clearance"] = json!(clearance + 0.05);
    written(&p)
}

#[test]
fn a_future_project_is_read_but_not_written() {
    let p = ProjectFile::parse(
        r#"{"meta":{"filename":"x.kicad_pro","version":99}}"#,
        "x.kicad_pro",
    )
    .unwrap();
    assert!(p.is_future_format());
}

#[test]
fn unknown_keys_survive_a_change() {
    let mut p =
        ProjectFile::parse(&DEMO_WITH_PADS_DEFAULTS, "multichannel_mixer.kicad_pro").unwrap();
    p.settings_mut()["text_variables"]["REV"] = "B".into();
    let out: serde_json::Value = serde_json::from_str(&p.to_text()).unwrap();
    assert!(
        out["board"]["design_settings"]["defaults"]
            .get("pads")
            .is_some()
    );
}

#[test]
fn a_change_is_a_reason_to_write() {
    let mut p = parse(&DEMO_WITH_PADS_DEFAULTS, "multichannel_mixer.kicad_pro");
    assert!(!p.needs_write());
    p.settings_mut()["text_variables"]["REV"] = "B".into();
    assert!(p.needs_write());
    assert_eq!(written(&p)["text_variables"]["REV"], "B");
}

#[test]
fn no_rewrite_when_unchanged() {
    // A canonical, fully populated file of the current version, from the writer itself.
    let seed = parse(r#"{"meta":{"version":3}}"#, "unchanged_project.kicad_pro").to_text();

    // Files saved before ipc2581 and bus_aliases existed omit both keys, and a no-op load must
    // not resurrect their defaults.
    let mut js: Value = serde_json::from_str(&seed).unwrap();
    js["board"].as_object_mut().unwrap().remove("ipc2581");
    js["schematic"]
        .as_object_mut()
        .unwrap()
        .remove("bus_aliases");
    let before = to_kicad_json(&js);
    assert!(!before.contains("ipc2581"));
    assert!(!before.contains("bus_aliases"));

    let mut p = parse(&before, "unchanged_project.kicad_pro");
    assert!(!p.needs_write(), "nothing changed, so nothing is written");

    // An explicitly cleared alias table survives, though the old file omitted it.
    assert!(p.settings()["schematic"]["bus_aliases"].is_null());
    p.settings_mut()["schematic"]["bus_aliases"] = json!({});
    assert!(p.needs_write());
    let saved = written(&p);
    assert!(saved["schematic"]["bus_aliases"].is_object());
    assert!(
        saved["schematic"]["bus_aliases"]
            .as_object()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn ipc2581_explicit_empty_sections_round_trips() {
    let mut p = parse(&KITCHEN_SINK, "api_kitchen_sink.kicad_pro");
    assert_eq!(p.settings()["board"]["ipc2581"]["custom_sections"], false);

    // An explicitly empty choice of sections: an empty key, marked as a choice.
    p.settings_mut()["board"]["ipc2581"]["sections"] = json!("");
    p.settings_mut()["board"]["ipc2581"]["custom_sections"] = json!(true);

    let loaded = parse(&p.to_text(), "api_kitchen_sink.kicad_pro");
    assert_eq!(
        loaded.settings()["board"]["ipc2581"]["custom_sections"],
        true
    );
    assert_eq!(loaded.settings()["board"]["ipc2581"]["sections"], "");
}

#[test]
fn alias_migration_preserves_nonempty_definitions() {
    let aliases = json!({ "USB": ["D+", "D-"] });
    let text = to_kicad_json(
        &json!({ "meta": { "version": 3 }, "schematic": { "bus_aliases": aliases } }),
    );
    let p = parse(&text, "aliases.kicad_pro");
    assert_eq!(p.settings()["schematic"]["bus_aliases"], aliases);

    let saved = written(&p);
    assert_eq!(saved["meta"]["version"], 4);
    assert_eq!(saved["schematic"]["bus_aliases"], aliases);
}

#[test]
fn legacy_field_name_templates_survive_migration() {
    let text = to_kicad_json(&json!({
        "meta": { "version": 4 },
        "schematic": { "drawing": {
            "field_names": "(templatefields (field (name \"Manufacturer\") visible url))"
        } }
    }));
    let p = parse(&text, "field_names.kicad_pro");
    let fields = &written(&p)["schematic"]["drawing"]["field_names"];
    assert_eq!(
        fields,
        &json!([{ "name": "Manufacturer", "url": true, "visible": true }])
    );
}

#[test]
fn workspace_library_sources_keep_unknown_keys() {
    let text = ctrl_board(|doc| {
        doc["workspace"]["library_sources"] = serde_json::from_str(
            r#"[
                { "id": "a", "backend_id": "org.kicad.mdw.git",
                  "locator": "https://git.example.com/acme-library.git", "future": true,
                  "pin": { "token": "t1", "label": "v1", "future": 2 } },
                { "id": "b", "backend_id": "org.kicad.mdw.git", "name": "lost" },
                "https://alice:tok@git.example.com/acme-bare.git" ]"#,
        )
        .unwrap();
    });
    let p = parse(&text, "ctrl-board.kicad_pro");
    let list = &written(&p)["workspace"]["library_sources"];

    assert_eq!(list.as_array().unwrap().len(), 3);
    assert_eq!(list[0]["future"], true);
    assert_eq!(
        list[0]["pin"],
        json!({ "token": "t1", "label": "v1", "future": 2 })
    );
    assert_eq!(list[1]["name"], "lost");
    assert_eq!(list[2], "https://git.example.com/acme-bare.git");
}

#[test]
fn default_fill_does_not_churn_existing_file() {
    // An older file: the net settings hold their classes but not the newer chain maps.
    let seed = parse(r#"{"meta":{"version":4}}"#, "churn.kicad_pro").to_text();
    let mut js: Value = serde_json::from_str(&seed).unwrap();
    let net_settings = js["net_settings"].as_object_mut().unwrap();
    net_settings.remove("net_chain_classes");
    net_settings.remove("net_chain_netclasses");
    let before = to_kicad_json(&js);

    let p = parse(&before, "churn.kicad_pro");
    assert!(
        !p.needs_write(),
        "an unchanged project must not be rewritten with default keys"
    );
}

#[test]
fn removed_key_in_deep_nested_map_is_dropped_from_file() {
    let seed = parse(r#"{"meta":{"version":4}}"#, "colours.kicad_pro").to_text();
    let mut js: Value = serde_json::from_str(&seed).unwrap();
    js["net_settings"]["net_colors"] = json!({ "GND": "rgb(0, 0, 255)", "VCC": "rgb(255, 0, 0)" });
    let mut p = parse(&to_kicad_json(&js), "colours.kicad_pro");

    let colours = p.settings_mut()["net_settings"]["net_colors"]
        .as_object_mut()
        .unwrap();
    assert_eq!(colours.len(), 2);
    colours.remove("VCC");

    let saved = written(&p);
    let colours = &saved["net_settings"]["net_colors"];
    assert!(colours.get("GND").is_some());
    assert!(colours.get("VCC").is_none());
}

/// `RemovedChainNetclassIsDroppedFromProjectFile`: a chain taken out of either chain map
/// leaves the saved file, which the merge over the file as read would otherwise bring back.
#[test]
fn removed_chain_netclass_is_dropped_from_project_file() {
    let seed = parse(r#"{"meta":{"version":4}}"#, "chains.kicad_pro").to_text();
    let mut js: Value = serde_json::from_str(&seed).unwrap();
    js["net_settings"]["net_chain_classes"] = json!({ "CHAIN_A": "DDR", "CHAIN_B": "DDR" });
    js["net_settings"]["net_chain_netclasses"] =
        json!({ "CHAIN_A": "HighSpeed", "CHAIN_B": "Power" });
    let mut p = parse(&to_kicad_json(&js), "chains.kicad_pro");
    for map in ["net_chain_classes", "net_chain_netclasses"] {
        let chains = p.settings_mut()["net_settings"][map]
            .as_object_mut()
            .unwrap();
        assert_eq!(chains.len(), 2);
        chains.remove("CHAIN_B");
    }
    let saved = written(&p);
    for map in ["net_chain_classes", "net_chain_netclasses"] {
        let chains = &saved["net_settings"][map];
        assert!(chains.get("CHAIN_A").is_some(), "{map}");
        assert!(chains.get("CHAIN_B").is_none(), "{map}");
    }
}

#[test]
fn migrated_save_drops_renamed_key() {
    let text = to_kicad_json(&json!({
        "meta": { "version": 4 },
        "board": { "design_settings": {
            "meta": { "version": 3 },
            "rule_severities": { "text_thickness": "ignore" },
            "rules": { "min_text_thickness": 0.12 },
            "unknown_key": 2
        } }
    }));
    let saved = written(&parse(&text, "renamed.kicad_pro"));
    let bds = &saved["board"]["design_settings"];

    assert!(bds["rule_severities"].get("text_thickness").is_none());
    assert_eq!(bds["rule_severities"]["line_width"], "ignore");
    assert!(bds["rules"].get("min_text_thickness").is_none());
    assert_eq!(bds["rules"]["min_silk_line_width"], 0.12);
    assert_eq!(bds["unknown_key"], 2);
}

#[test]
fn absent_default_is_modified_when_not_reset_if_missing() {
    // The design settings keep what they hold when the file omits a key, rather than taking the
    // key's default: the text upright flags hold false, though their keys default to true.
    let text = to_kicad_json(&json!({
        "meta": { "version": 4 },
        "board": { "design_settings": { "meta": { "version": 4 } } }
    }));
    let p = parse(&text, "absent.kicad_pro");

    // KiCad counts the absent BOM settings as a change, so the defaults are persisted.
    assert!(p.needs_write());
    let saved = written(&p);
    let bds = &saved["board"]["design_settings"];
    assert_eq!(bds["defaults"]["silk_text_upright"], false);
    assert_eq!(bds["bom_settings"]["name"], "Default Editing");
}

#[test]
fn migrated_save_drops_renamed_keys() {
    let saved = save_ctrl_board(|doc| {
        doc["from_a_newer_kicad"] = json!(true);
        doc["board"]["design_settings"]["rule_severities"]["from_a_newer_kicad"] = json!("ignore");
    });
    let bds = &saved["board"]["design_settings"];

    assert!(bds["rules"].get("min_text_thickness").is_none());
    assert!(bds["rules"].get("min_silk_line_width").is_some());
    assert!(bds["rule_severities"].get("text_thickness").is_none());
    assert!(bds["rule_severities"].get("line_width").is_some());
    assert!(saved.get("from_a_newer_kicad").is_some());
    assert!(bds["rule_severities"].get("from_a_newer_kicad").is_some());
}

#[test]
fn load_time_converted_keys_drop_on_save() {
    let saved = save_ctrl_board(|doc| {
        let severities = doc["board"]["design_settings"]["rule_severities"]
            .as_object_mut()
            .unwrap();
        // The fixture carries both hole keys, and only the old one exercises its conversion.
        severities.remove("hole_to_hole");
        severities.insert("legacy_no_courtyard_defined".into(), json!(true));
        severities.insert("legacy_courtyards_overlap".into(), json!(false));
    });
    let bds = &saved["board"]["design_settings"];
    let severities = &bds["rule_severities"];

    assert!(severities.get("hole_near_hole").is_none());
    assert_eq!(severities["hole_to_hole"], "error");
    assert!(severities.get("legacy_no_courtyard_defined").is_none());
    assert_eq!(severities["missing_courtyard"], "error");
    assert!(severities.get("legacy_courtyards_overlap").is_none());
    assert_eq!(severities["courtyards_overlap"], "ignore");
    assert!(
        bds.get("rule_severitieslegacy_no_courtyard_defined")
            .is_none()
    );
    assert!(
        bds.get("rule_severitieslegacy_courtyards_overlap")
            .is_none()
    );
}

/// A project whose design settings hold `presets` as their via stack presets.
fn with_presets(presets: Value) -> ProjectFile {
    let text = to_kicad_json(&json!({
        "meta": { "version": 4 },
        "board": { "design_settings": { "meta": { "version": 4 }, "via_stack_presets": presets } }
    }));
    parse(&text, "presets.kicad_pro")
}

#[test]
fn one_malformed_preset_does_not_drop_the_rest() {
    let presets: Vec<Value> = (0..3)
        .map(|i| {
            json!({
                "name": format!("preset{i}"),
                "start_layer": 0,
                "end_layer": 4,
                // The middle one carries its size as a string, the way a hand edit would leave it.
                "via_size": if i == 1 { json!("0.25") } else { json!(0.25) },
            })
        })
        .collect();
    let p = with_presets(Value::Array(presets));
    let loaded = &p.settings()["board"]["design_settings"]["via_stack_presets"];

    assert_eq!(loaded.as_array().unwrap().len(), 3);
    assert_eq!(loaded[2]["name"], "preset2");
    // The unreadable size falls back rather than carrying a garbage value.
    assert_eq!(loaded[1]["via_size"], 0.0);
    assert_eq!(loaded[2]["via_size"], 0.25);
}

#[test]
fn an_absurd_preset_pitch_is_clamped_on_load() {
    let p = with_presets(json!([{
        "name": "silly", "start_layer": 0, "end_layer": 4, "staggered": true, "pitch": 100000.0
    }]));
    let loaded = &p.settings()["board"]["design_settings"]["via_stack_presets"];

    assert_eq!(loaded.as_array().unwrap().len(), 1);
    // MAX_MICROVIA_STACK_PITCH_MM.
    assert_eq!(loaded[0]["pitch"], 25.0);
}

#[test]
fn a_new_project_holds_the_defaults_named_for_its_file() {
    let p = ProjectFile::new("fresh.kicad_pro");
    let tree = written(&p);
    assert_eq!(tree["meta"]["filename"], "fresh.kicad_pro");
    assert_eq!(tree["meta"]["version"], 4);
    assert_eq!(tree["net_settings"]["meta"]["version"], 5);
    assert_eq!(tree["board"]["design_settings"]["meta"]["version"], 4);
    assert_eq!(tree["net_settings"]["classes"][0]["name"], "Default");
}

#[test]
fn view_reads_the_migrated_tree() {
    // A version 3 net settings block: one class with its nets in a list and string assignments.
    let text = to_kicad_json(&json!({
        "meta": { "version": 3 },
        "net_settings": {
            "meta": { "version": 3 },
            "classes": [
                { "name": "Default", "clearance": 0.2 },
                { "name": "Power", "clearance": 0.3, "track_width": 0.5 }
            ],
            "netclass_assignments": { "VCC": "Power", "GND": "" }
        },
        "text_variables": { "REV": "A" }
    }));
    let view = parse(&text, "view.kicad_pro").view();
    assert_eq!(view.text_variables["REV"], "A");
    assert_eq!(view.net_classes.len(), 2);
    let power = view.net_classes.iter().find(|c| c.name == "Power").unwrap();
    assert_eq!(power.track_width, Some(500_000));
    assert_eq!(power.priority, Some(0));
}

#[test]
fn a_non_ascii_colour_is_read_without_a_panic() {
    let seed = parse(r#"{"meta":{"version":4}}"#, "colours.kicad_pro").to_text();
    let mut js: Value = serde_json::from_str(&seed).unwrap();
    js["net_settings"]["net_colors"] = json!({ "GND": "éé", "VCC": "rgbé(1, 2, 3)" });
    js["net_settings"]["classes"][0]["pcb_color"] = json!("ééé");
    let p = parse(&to_kicad_json(&js), "colours.kicad_pro");
    // A colour `wxColour` can't read is the default `COLOR4D`, opaque black.
    let colours = &written(&p)["net_settings"]["net_colors"];
    assert_eq!(colours["GND"], "rgb(0, 0, 0)");
    assert_eq!(colours["VCC"], "rgb(0, 0, 0)");
}

#[test]
fn a_save_moves_the_baseline_a_later_change_is_judged_by() {
    let mut p = parse(&DEMO_WITH_PADS_DEFAULTS, "multichannel_mixer.kicad_pro");
    p.settings_mut()["text_variables"]["REV"] = "B".into();
    assert!(p.needs_write());
    let first = p.to_text();
    p.saved();

    // Saving again with nothing changed writes nothing.
    assert!(!p.needs_write());
    assert_eq!(p.to_text(), first);

    // Taking the change back is a change from what was written.
    p.settings_mut()["text_variables"]
        .as_object_mut()
        .unwrap()
        .remove("REV");
    assert!(p.needs_write());
    assert!(written(&p)["text_variables"].get("REV").is_none());
    p.saved();
    assert!(!p.needs_write());
}

#[test]
fn a_project_kicad_always_finds_changed_writes_the_same_bytes_after_a_save() {
    // Without BOM settings KiCad's store never matches, so each save is a write unless the bytes
    // equal the file's.
    let mut p = parse(r#"{"meta":{"version":4}}"#, "bare.kicad_pro");
    assert!(p.needs_write());
    let first = p.to_text();
    p.saved();
    assert!(p.needs_write());
    assert_eq!(p.to_text(), first);
}

/// KiCad's New Project, as `cargo xtask new-project` had KiCad make it: the default template's
/// project file migrated and saved by a project of its own, with no board.
#[test]
fn a_new_project_is_the_one_new_project_writes() {
    let kicad = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/edits/new-board.kicad_pro"),
    )
    .unwrap();
    assert_eq!(ProjectFile::new_project_text("new-board.kicad_pro"), kicad);
    // The name is the project's.
    let other: Value =
        serde_json::from_str(&ProjectFile::new_project_text("amp.kicad_pro")).unwrap();
    assert_eq!(other["meta"]["filename"], "amp.kicad_pro");
    assert_eq!(other["schematic"]["top_level_sheets"][0]["name"], "amp");
}
