// Ported from KiCad: qa/tests/common/test_net_settings.cpp (every case but RemovedChainNetclassIsDroppedFromProjectFile, which is a project file test and is ported in lf-project), qa/tests/eeschema/test_sch_netclass.cpp (TestMultiNetclasses, from the project file) @ 717864d
// Deliberate differences: KiCad's settings objects are compared, copied and stored through `NET_SETTINGS`'s own members; here `NetSettings` is a value, so `CopyFrom` is `copy_from`, `Store` and `Load` are `to_json` and `from_json`, and a composite class is an `EffectiveClass` that owns its names. The cases about caches (CopyFromClearsStaleDerivedCaches) check the effective class instead, as there is no cache to look in. TestSubsheetNetclass needs a schematic's connectivity and isn't ported.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `NET_SETTINGS` and the effective net class.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::path::Path;

use lf_board::css_color::Rgba;
use lf_board::net_bus::{parse_bus_group_with_prefix, parse_bus_vector};
use lf_board::net_settings::{CompiledNetSettings, NetChainSource, NetSettings};
use lf_board::project::NetClass;

/// `std::make_shared<NETCLASS>( name, false )`.
fn class(name: &str) -> NetClass {
    NetClass::new(name)
}

/// `resolvesToNetclass`: the net's effective class is `expected`, or has it as a constituent.
fn resolves_to(settings: &NetSettings, net: &str, expected: &str) -> bool {
    let resolved = settings.effective_class(net);
    resolved.name == expected || resolved.constituents.iter().any(|c| c == expected)
}

fn with_classes(names: &[&str]) -> NetSettings {
    let mut settings = NetSettings::default();
    settings.set_net_classes(names.iter().map(|n| class(n)).collect());
    settings
}

#[test]
fn chain_class_assignment_affects_equality() {
    let mut a = NetSettings::default();
    let mut b = NetSettings::default();
    assert_eq!(a, b);
    a.set_net_chain_class("CHAIN_A", "Default");
    assert_ne!(a, b);
    b.set_net_chain_class("CHAIN_A", "Default");
    assert_eq!(a, b);
}

#[test]
fn chain_class_value_and_clear_affect_equality() {
    let mut a = NetSettings::default();
    let mut b = NetSettings::default();
    a.set_net_chain_class("CHAIN_A", "Default");
    b.set_net_chain_class("CHAIN_A", "HighSpeed");
    assert_ne!(a, b);
    b.set_net_chain_class("CHAIN_A", "Default");
    assert_eq!(a, b);
    a.set_net_chain_class("CHAIN_A", "");
    assert_ne!(a, b);
    b.set_net_chain_class("CHAIN_A", "");
    assert_eq!(a, b);
}

#[test]
fn assignment_size_differences_affect_equality() {
    let a = NetSettings::default();
    let mut b = NetSettings::default();
    b.set_netclass_label_assignment("NET_A", ["Default"]);
    assert_ne!(a, b);
    assert_ne!(b, a);
}

#[test]
fn chain_pattern_assignment_resolves_and_clears() {
    let mut settings = with_classes(&["HighSpeed"]);
    settings.set_chain_pattern_assignment(NetChainSource::Schematic, "DDR_DQ0", "HighSpeed");
    assert!(resolves_to(&settings, "DDR_DQ0", "HighSpeed"));
    settings.clear_chain_pattern_assignments(NetChainSource::Schematic);
    assert!(!resolves_to(&settings, "DDR_DQ0", "HighSpeed"));
}

#[test]
fn clear_chain_pattern_assignments_leaves_user_patterns() {
    let mut settings = with_classes(&["HighSpeed", "Power"]);
    settings.set_netclass_pattern_assignment("VCC_*", "Power");
    settings.set_chain_pattern_assignment(NetChainSource::Schematic, "DDR_DQ0", "HighSpeed");
    assert!(resolves_to(&settings, "VCC_3V3", "Power"));
    assert!(resolves_to(&settings, "DDR_DQ0", "HighSpeed"));
    settings.clear_chain_pattern_assignments(NetChainSource::Schematic);
    assert!(resolves_to(&settings, "VCC_3V3", "Power"));
    assert!(!resolves_to(&settings, "DDR_DQ0", "HighSpeed"));
}

#[test]
fn plain_and_wildcard_patterns_both_apply() {
    let mut settings = with_classes(&["Power", "HighSpeed"]);
    settings.set_netclass_pattern_assignment("VCC_3V3", "Power");
    settings.set_netclass_pattern_assignment("VCC_*", "HighSpeed");
    assert!(resolves_to(&settings, "VCC_3V3", "Power"));
    assert!(resolves_to(&settings, "VCC_3V3", "HighSpeed"));
    // A wildcard still has to reach the nets no pattern names outright.
    assert!(resolves_to(&settings, "VCC_5V", "HighSpeed"));
    assert!(!resolves_to(&settings, "VCC_5V", "Power"));
}

#[test]
fn chain_pattern_assignment_sources_are_independent() {
    let mut settings = with_classes(&["HighSpeed", "Power"]);
    settings.set_chain_pattern_assignment(NetChainSource::Schematic, "DDR_DQ0", "HighSpeed");
    settings.set_chain_pattern_assignment(NetChainSource::Board, "VCC_3V3", "Power");
    assert!(resolves_to(&settings, "DDR_DQ0", "HighSpeed"));
    assert!(resolves_to(&settings, "VCC_3V3", "Power"));
    settings.clear_chain_pattern_assignments(NetChainSource::Board);
    assert!(resolves_to(&settings, "DDR_DQ0", "HighSpeed"));
    assert!(!resolves_to(&settings, "VCC_3V3", "Power"));
    assert!(settings.has_chain_pattern_assignments(NetChainSource::Schematic));
    assert!(!settings.has_chain_pattern_assignments(NetChainSource::Board));
    settings.clear_chain_pattern_assignments(NetChainSource::Schematic);
    assert!(!resolves_to(&settings, "DDR_DQ0", "HighSpeed"));
}

#[test]
fn clear_net_chain_classes_removes_all_entries() {
    let mut settings = NetSettings::default();
    settings.set_net_chain_class("CHAIN_A", "Default");
    settings.set_net_chain_class("CHAIN_B", "HighSpeed");
    assert_eq!(settings.net_chain_classes.len(), 2);
    settings.clear_net_chain_classes();
    assert!(settings.net_chain_classes.is_empty());
    assert_eq!(settings.net_chain_class("CHAIN_A"), "");
}

#[test]
fn chain_pattern_assignment_excluded_from_equality() {
    let mut a = with_classes(&["HighSpeed", "Power"]);
    let mut b = with_classes(&["HighSpeed", "Power"]);
    assert_eq!(a, b);
    a.set_chain_pattern_assignment(NetChainSource::Schematic, "DDR_DQ0", "HighSpeed");
    assert_eq!(a, b);
    a.set_chain_pattern_assignment(NetChainSource::Schematic, "VCC_3V3", "Power");
    b.set_chain_pattern_assignment(NetChainSource::Board, "OTHER", "HighSpeed");
    assert_eq!(a, b);
    a.clear_chain_pattern_assignments(NetChainSource::Schematic);
    assert_eq!(a, b);
}

/// `Store`, `FormatAsString`, parse, then `Load` into `sink`.
fn round_trip(source: &NetSettings) -> serde_json::Value {
    let text = serde_json::to_string(&source.to_json()).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn net_chain_classes_json_round_trip() {
    let mut source = NetSettings::default();
    source.set_net_chain_class("CHAIN_A", "Default");
    source.set_net_chain_class("CHAIN_B", "HighSpeed");
    source.set_net_chain_class("CHAIN_WITH_SPACES and: punctuation!", "Power");
    source.set_net_chain_class("Unicode_éèê", "RF_µwave");
    let reparsed = round_trip(&source);
    assert!(reparsed["net_chain_classes"].is_object());
    // A stale entry in the sink goes: the read replaces the map.
    let mut sink = NetSettings::default();
    sink.set_net_chain_class("STALE_CHAIN", "Default");
    sink = NetSettings::from_json(&reparsed);
    assert_eq!(sink.net_chain_classes, source.net_chain_classes);
    assert_eq!(sink.net_chain_class("CHAIN_A"), "Default");
    assert_eq!(sink.net_chain_class("CHAIN_B"), "HighSpeed");
    assert_eq!(
        sink.net_chain_class("CHAIN_WITH_SPACES and: punctuation!"),
        "Power"
    );
    assert_eq!(sink.net_chain_class("Unicode_éèê"), "RF_µwave");
    assert_eq!(sink.net_chain_class("STALE_CHAIN"), "");
    assert_eq!(source, sink);
}

#[test]
fn net_chain_classes_json_round_trip_empty() {
    let reparsed = round_trip(&NetSettings::default());
    assert_eq!(reparsed["net_chain_classes"], serde_json::json!({}));
    let sink = NetSettings::from_json(&reparsed);
    assert!(sink.net_chain_classes.is_empty());
}

#[test]
fn net_chain_classes_json_drops_empty_values() {
    let mut source = NetSettings::default();
    source.set_net_chain_class("KEEP", "Default");
    let mut reparsed = round_trip(&source);
    assert_eq!(reparsed["net_chain_classes"].as_object().unwrap().len(), 1);
    reparsed["net_chain_classes"]["EMPTY"] = "".into();
    let sink = NetSettings::from_json(&reparsed);
    assert_eq!(sink.net_chain_classes.len(), 1);
    assert_eq!(sink.net_chain_class("KEEP"), "Default");
    assert_eq!(sink.net_chain_class("EMPTY"), "");
}

#[test]
fn chain_netclass_assignment_affects_equality() {
    let mut a = NetSettings::default();
    let mut b = NetSettings::default();
    a.set_net_chain_netclass("CHAIN_A", "HighSpeed");
    assert_ne!(a, b);
    b.set_net_chain_netclass("CHAIN_A", "Power");
    assert_ne!(a, b);
    b.set_net_chain_netclass("CHAIN_A", "HighSpeed");
    assert_eq!(a, b);
    a.set_net_chain_netclass("CHAIN_A", "");
    assert_ne!(a, b);
    b.clear_net_chain_netclasses();
    assert_eq!(a, b);
}

#[test]
fn chain_netclasses_json_round_trip() {
    let mut source = NetSettings::default();
    source.set_net_chain_netclass("CHAIN_A", "HighSpeed");
    source.set_net_chain_netclass("Unicode_éèê", "RF_µwave");
    let mut reparsed = round_trip(&source);
    assert!(reparsed["net_chain_netclasses"].is_object());
    reparsed["net_chain_netclasses"]["EMPTY"] = "".into();
    let sink = NetSettings::from_json(&reparsed);
    assert_eq!(sink.net_chain_netclasses, source.net_chain_netclasses);
    assert_eq!(sink.net_chain_netclass("CHAIN_A"), "HighSpeed");
    assert_eq!(sink.net_chain_netclass("Unicode_éèê"), "RF_µwave");
    assert_eq!(sink.net_chain_netclass("EMPTY"), "");
    assert_eq!(sink.net_chain_netclass("STALE_CHAIN"), "");
    assert_eq!(source, sink);
}

#[test]
fn default_netclass_in_place_edit_affects_equality() {
    let mut a = NetSettings::default();
    let mut b = NetSettings::default();
    assert_eq!(a, b);
    a.default_netclass_mut().clearance = Some(350_000);
    assert_ne!(a, b);
    b.default_netclass_mut().clearance = Some(350_000);
    assert_eq!(a, b);
    a.default_netclass_mut().track_width = Some(254_000);
    assert_ne!(a, b);
}

#[test]
fn default_netclass_replacement_affects_equality() {
    let mut a = NetSettings::default();
    let b = NetSettings::default();
    let mut replacement = NetClass::new_default();
    replacement.track_width = Some(300_000);
    a.set_default_netclass(replacement);
    assert_ne!(a, b);
}

#[test]
fn named_netclass_parameter_edit_affects_equality() {
    let mut a = NetSettings::default();
    let mut b = NetSettings::default();
    a.set_net_class(class("HighSpeed"));
    b.set_net_class(class("HighSpeed"));
    assert_eq!(a, b);
    a.net_class_mut("HighSpeed").unwrap().clearance = Some(100_000);
    assert_ne!(a, b);
    b.net_class_mut("HighSpeed").unwrap().clearance = Some(100_000);
    assert_eq!(a, b);
}

#[test]
fn copy_from_produces_equal_instance() {
    let mut source = NetSettings::default();
    source.default_netclass_mut().clearance = Some(250_000);
    source.default_netclass_mut().track_width = Some(200_000);
    source.default_netclass_mut().description = "Project default".into();
    let mut high_speed = class("HighSpeed");
    high_speed.clearance = Some(150_000);
    high_speed.track_width = Some(127_000);
    source.set_net_classes(vec![high_speed]);
    source.set_netclass_pattern_assignment("DDR_*", "HighSpeed");
    source.set_netclass_label_assignment("EXACT_NET", ["HighSpeed"]);
    source.set_net_chain_class("DDR_BUS", "HighSpeed");

    let mut sink = NetSettings::default();
    sink.copy_from(&source);
    assert_eq!(source, sink);

    // The copy is its own.
    source.default_netclass_mut().clearance = Some(999_999);
    assert_ne!(source, sink);
    assert_eq!(sink.default_netclass().clearance, Some(250_000));
}

#[test]
fn copy_from_drops_pre_existing_sink_state() {
    let mut source = NetSettings::default();
    source.default_netclass_mut().clearance = Some(100_000);
    let mut sink = NetSettings::default();
    sink.default_netclass_mut().clearance = Some(999_999);
    sink.set_net_classes(vec![class("StaleClass")]);
    sink.set_netclass_pattern_assignment("STALE_*", "StaleClass");
    sink.set_net_chain_class("STALE_CHAIN", "StaleClass");

    sink.copy_from(&source);
    assert_eq!(source, sink);
    assert_eq!(sink.default_netclass().clearance, Some(100_000));
    assert!(sink.net_classes().next().is_none());
    assert!(sink.patterns.is_empty());
    assert!(sink.net_chain_classes.is_empty());
}

#[test]
fn copy_from_clears_stale_derived_results() {
    let mut sink = with_classes(&["StalePower"]);
    sink.set_netclass_pattern_assignment("VCC_*", "StalePower");
    assert!(resolves_to(&sink, "VCC_3V3", "StalePower"));
    sink.copy_from(&NetSettings::default());
    assert_eq!(sink.effective_class("VCC_3V3").name, "Default");
}

#[test]
fn copy_from_clears_stale_chain_derived_patterns() {
    let mut sink = with_classes(&["HighSpeed"]);
    sink.set_chain_pattern_assignment(NetChainSource::Schematic, "DDR_DQ0", "HighSpeed");
    assert!(resolves_to(&sink, "DDR_DQ0", "HighSpeed"));
    sink.copy_from(&NetSettings::default());
    assert!(!resolves_to(&sink, "DDR_DQ0", "HighSpeed"));
}

#[test]
fn copy_from_self_is_a_no_op() {
    let mut settings = NetSettings::default();
    settings.default_netclass_mut().clearance = Some(200_000);
    let same = settings.clone();
    settings.copy_from(&same);
    assert_eq!(settings.default_netclass().clearance, Some(200_000));
}

#[test]
fn rename_net_path_prefix_retargets_assignments() {
    let mut settings = with_classes(&["HighSpeed"]);
    for pattern in [
        "/Sheet1/CLK",
        "/Sheet1/DATA*",
        "/Sheet1/Sub/EN",
        "/Other/RST",
        "/Sheet10/BUS",
    ] {
        settings.set_netclass_pattern_assignment(pattern, "HighSpeed");
    }
    let red: Rgba = (255, 0, 0, 255);
    settings.set_net_color("/Sheet1/CLK", red);
    assert!(resolves_to(&settings, "/Sheet1/CLK", "HighSpeed"));
    assert!(!resolves_to(&settings, "/Sheet2/CLK", "HighSpeed"));

    assert!(settings.rename_net_path_prefix("/Sheet1/", "/Sheet2/"));

    assert!(resolves_to(&settings, "/Sheet2/CLK", "HighSpeed"));
    assert!(resolves_to(&settings, "/Sheet2/DATA0", "HighSpeed"));
    assert!(resolves_to(&settings, "/Sheet2/Sub/EN", "HighSpeed"));
    assert!(!resolves_to(&settings, "/Sheet1/CLK", "HighSpeed"));
    assert!(resolves_to(&settings, "/Other/RST", "HighSpeed"));
    assert!(resolves_to(&settings, "/Sheet10/BUS", "HighSpeed"));
    assert!(settings.net_colors.contains_key("/Sheet2/CLK"));
    assert!(!settings.net_colors.contains_key("/Sheet1/CLK"));

    assert!(!settings.rename_net_path_prefix("/Nope/", "/Nada/"));
}

#[test]
fn shared_parser_rejects_malformed_bounds_without_expansion() {
    assert!(parse_bus_vector("D[..2]").is_none());
    assert!(parse_bus_vector("D[1..]").is_none());
    assert!(parse_bus_vector("D[1..2").is_none());
    assert!(parse_bus_vector("D[1..999999999999999999999999999999]").is_none());
}

#[test]
fn shared_parser_expands_largest_vector_index() {
    let last = i64::MAX;
    let members = parse_bus_vector(&format!("D[{}..{last}]", last - 1)).unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[1], format!("D{last}"));
}

#[test]
fn shared_parser_preserves_padding() {
    let members = parse_bus_vector("D[01..03]").unwrap();
    assert_eq!(members.len(), 3);
    assert_eq!(members[0], "D01");
    assert_eq!(members[2], "D03");
}

#[test]
fn shared_parser_group_prefix_boundary_uses_source_spelling() {
    let (_, boundary) = parse_bus_group_with_prefix("I^{2}C\\ BUS{A}").unwrap();
    assert_eq!(boundary, "I^{2}C\\ BUS".chars().count());
    let (_, boundary) = parse_bus_group_with_prefix("{A}").unwrap();
    assert_eq!(boundary, 0);
    assert!(parse_bus_group_with_prefix("G{A").is_none());
}

#[test]
fn a_composite_owns_its_constituents() {
    let mut settings = NetSettings::default();
    settings.set_net_class(class("Signal"));
    settings.set_netclass_label_assignment("N1", ["Signal"]);
    let composite = settings.effective_class("N1");
    assert_eq!(composite.constituents.len(), 2);
    settings.clear_net_classes();
    assert_eq!(composite.name, "Signal,Default");
}

/// `TestMultiNetclasses`: the classes of the multinetclasses project, from its assignments.
#[test]
fn multiple_classes_make_kicads_composites() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/eeschema/netlists/multinetclasses/multinetclasses.kicad_pro",
    );
    let text = std::fs::read_to_string(&path).unwrap();
    let project: serde_json::Value = serde_json::from_str(&text).unwrap();
    let settings = NetSettings::from_json(&project["net_settings"]);
    let expect = [
        ("/BUS.SIGNAL", "CLASS2,CLASS1,Default"),
        ("/BUS.A0", "CLASS1,CLASS3,Default"),
        ("/BUS.A1", "CLASS1,Default"),
        ("/BUS.A2", "CLASS1,CLASS4,Default"),
        ("/NET_1", "CLASS2,CLASS3,Default"),
        ("/NET_2", "CLASS_COMPLETE"),
        ("/NET_3", "CLASS_COMPLETE,CLASS3,CLASS4"),
        ("/NET_4", "CLASS_COMPLETE,CLASS3,CLASS4"),
    ];
    let compiled = CompiledNetSettings::new(settings.clone());
    for (net, name) in expect {
        assert_eq!(settings.effective_class(net).name, name, "{net}");
        assert_eq!(compiled.effective_class(net).name, name, "{net}");
    }
}

/// Review: a net in an explicit assignment and two patterns takes each value from the
/// highest-priority class that sets it (the lowest number), and the rest from Default.
#[test]
fn a_net_with_an_assignment_and_two_patterns_gets_kicads_composite() {
    let mut settings = NetSettings::default();
    settings.default_netclass_mut().track_width = Some(250_000);
    let mut power = class("Power");
    power.priority = Some(2);
    power.track_width = Some(500_000);
    power.clearance = Some(300_000);
    let mut wide = class("Wide");
    wide.priority = Some(0);
    wide.track_width = Some(800_000);
    let mut fast = class("Fast");
    fast.priority = Some(1);
    fast.clearance = Some(150_000);
    fast.pcb_color = (0, 128, 255, 255);
    settings.set_net_classes(vec![power, wide, fast]);
    settings.set_netclass_label_assignment("VBUS", ["Power"]);
    settings.set_netclass_pattern_assignment("V*", "Wide");
    settings.set_netclass_pattern_assignment("^VB.*", "Fast");

    let class = settings.effective_class("VBUS");
    assert_eq!(class.constituents, ["Wide", "Fast", "Power", "Default"]);
    assert_eq!(class.name, "Wide,Fast,Power,Default");
    assert_eq!(class.track_width, 800_000);
    assert_eq!(class.clearance, 150_000);
    assert_eq!(class.pcb_color, (0, 128, 255, 255));
    // Default fills what none of them sets.
    assert_eq!(class.via_diameter, 600_000);
    assert_eq!(class.via_drill, 300_000);
}

#[test]
fn a_bus_takes_the_class_its_members_share() {
    let mut settings = with_classes(&["Data"]);
    settings.set_netclass_pattern_assignment("D[0..3]", "Data");
    assert!(resolves_to(&settings, "D2", "Data"));
    assert!(resolves_to(&settings, "D[0..3]", "Data"));
    assert_eq!(settings.effective_class("D[0..7]").name, "Default");
}

#[test]
fn colours_line_styles_and_net_colours_survive_json() {
    let mut settings = NetSettings::default();
    let mut power = class("Power");
    power.pcb_color = (255, 0, 0, 255);
    power.schematic_color = (0, 0, 255, 128);
    power.line_style = Some(2);
    settings.set_net_class(power.clone());
    settings.set_net_color("GND", (0, 255, 0, 255));
    let back = NetSettings::from_json(&round_trip(&settings));
    assert_eq!(back, settings);
    assert!(
        back.net_class("Power")
            .unwrap()
            .equals_by_persisted_fields(&power)
    );
    assert_eq!(
        back.net_colors,
        BTreeMap::from([("GND".to_string(), (0, 255, 0, 255))])
    );
    assert_eq!(
        settings.to_json()["net_colors"]["GND"],
        serde_json::json!("rgb(0, 255, 0)")
    );
}
