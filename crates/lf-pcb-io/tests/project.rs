// Ported from KiCad: none (tests of the project settings reader)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::Path;

use lf_board::NetClass;
use lf_pcb_io::{ReadError, parse_project, read_project};

fn demo(path: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos")
        .join(path)
}

#[test]
fn project_text_vars_and_netclasses() {
    let project = read_project(&demo("vme-wren/vme-wren.kicad_pro")).unwrap();
    assert_eq!(project.text_variables.len(), 37);
    assert_eq!(project.text_variables["PROJECT"], "VME-WREN");
    assert_eq!(project.text_variables["DOCUMENTNUMBER"], "23");
    assert_eq!(project.text_variables["ADDRESS3"], "");
    assert_eq!(project.text_variables["ORGANIZATION"], "CERN");

    let names: Vec<&str> = project
        .net_classes
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names[0], "Default");
    assert!(names.contains(&"DDR4_BYTE0"));
    let default = &project.net_classes[0];
    assert!(default.is_default());
    assert_eq!(default.clearance, Some(100_000));
    assert_eq!(default.track_width, Some(80_000));
    let byte0 = project
        .net_classes
        .iter()
        .find(|c| c.name == "DDR4_BYTE0")
        .unwrap();
    assert_eq!(byte0.clearance, Some(100_000));
    assert_eq!(byte0.track_width, Some(80_000));
}

#[test]
fn netclass_values_are_in_internal_units() {
    let project = read_project(&demo("pic_programmer/pic_programmer.kicad_pro")).unwrap();
    let by_name =
        |n: &str| -> &NetClass { project.net_classes.iter().find(|c| c.name == n).unwrap() };
    assert_eq!(by_name("Default").clearance, Some(250_000));
    assert_eq!(by_name("Default").track_width, Some(500_000));
    assert_eq!(by_name("POWER").clearance, Some(280_000));
    assert_eq!(by_name("POWER").track_width, Some(800_000));
}

#[test]
fn a_class_leaves_unset_values_to_the_default_class() {
    let project = read_project(&demo(
        "jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_pro",
    ))
    .unwrap();
    let diff = project
        .net_classes
        .iter()
        .find(|c| c.name == "85Ohm-diff_DP")
        .unwrap();
    assert_eq!(diff.clearance, None);
    assert_eq!(diff.track_width, None);
    assert_eq!(diff.priority, Some(1));
}

#[test]
fn design_rules_are_the_board_rules_object() {
    let project = read_project(&demo("pic_programmer/pic_programmer.kicad_pro")).unwrap();
    assert!(project.design_rules.is_object());
    assert!(project.design_rules.get("min_clearance").is_some());
}

#[test]
fn a_missing_file_is_an_io_error() {
    let err = read_project(&demo("no_such_dir/none.kicad_pro")).unwrap_err();
    assert!(matches!(err, ReadError::Io(_)), "{err}");
}

#[test]
fn text_that_is_not_json_is_refused() {
    assert!(matches!(
        parse_project("(kicad_pcb)"),
        Err(ReadError::Json(_))
    ));
}

#[test]
fn a_file_without_the_sections_reads_as_the_defaults() {
    let project = parse_project("{}").unwrap();
    assert!(project.text_variables.is_empty());
    assert_eq!(project.net_classes.len(), 1);
    assert_eq!(project.net_classes[0].name, "Default");
    assert_eq!(project.net_classes[0].clearance, Some(200_000));
    assert!(project.design_rules.is_object());
}

#[test]
fn entries_without_a_name_are_skipped_and_non_string_variables_dropped() {
    let project = parse_project(
        r#"{"text_variables": {"A": "x", "B": 3},
            "net_settings": {"classes": [{"clearance": 0.2}, {"name": "N", "track_width": 0.25, "priority": 4}]}}"#,
    )
    .unwrap();
    assert_eq!(project.text_variables.len(), 1);
    // The Default class is always there.
    assert_eq!(project.net_classes.len(), 2);
    assert_eq!(project.net_classes[0].name, "Default");
    assert_eq!(project.net_classes[1].track_width, Some(250_000));
    assert_eq!(project.net_classes[1].priority, Some(4));
}

#[test]
fn reads_pic_programmer_project() {
    let project = read_project(&demo("pic_programmer/pic_programmer.kicad_pro")).unwrap();
    let settings = &project.net_settings;
    assert_eq!(settings.classes.len(), 2);
    assert_eq!(
        settings.patterns,
        [
            ("POWER".to_string(), "GND".to_string()),
            ("POWER".to_string(), "VCC".to_string())
        ]
    );
    assert!(settings.assignments.is_empty());
    assert_eq!(settings.effective_class("GND").constituents, ["POWER"]);
    assert_eq!(settings.effective_class("VCC").constituents, ["POWER"]);
    assert_eq!(settings.effective_class("/other").constituents, ["Default"]);
}

#[test]
fn reads_assignments_given_as_a_list() {
    let project =
        read_project(&demo("royalblue54L_feather/RoyalBlue54L-Feather.kicad_pro")).unwrap();
    assert_eq!(
        project.net_settings.effective_class("/USB/D+").constituents[0],
        "USB_DIFF"
    );
}
