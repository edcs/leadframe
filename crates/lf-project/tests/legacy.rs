// Ported from KiCad: none (Leadframe's tests of the legacy `.pro` migration)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A KiCad 5 `.pro` read as `wxFileConfig` reads it, and migrated into a project as
//! `PROJECT_FILE::MigrateFromLegacy` migrates it.

use lf_project::{LegacyConfig, ProjectFile};
use serde_json::{Value, json};

/// The project a board named `board.kicad_pcb` gets from the `.pro` text `pro`.
fn migrated(pro: &str) -> ProjectFile {
    let mut project = ProjectFile::new("board.kicad_pro");
    project.migrate_from_legacy(&LegacyConfig::parse(pro));
    project
}

fn at<'a>(project: &'a ProjectFile, path: &str) -> &'a Value {
    path.split('.').fold(project.settings(), |v, key| &v[key])
}

#[test]
fn groups_and_keys_read_as_wx_file_config_reads_them() {
    let config = LegacyConfig::parse(
        "top=1\n\
         ; a comment\n\
         # another\n\
         [a/b]\n\
         \x20 spaced  =  value with spaces\n\
         dup=first\n\
         DUP=second\n\
         [a]\n\
         plain=x\n",
    );
    assert_eq!(config.get("", "top"), Some("1"));
    assert_eq!(config.get("/a/b", "spaced"), Some("value with spaces"));
    // A key read twice keeps its last value, under either case.
    assert_eq!(config.get("/a/b", "dup"), Some("second"));
    assert_eq!(config.get("/A/B", "Dup"), Some("second"));
    assert_eq!(config.get("/a", "plain"), Some("x"));
    assert_eq!(config.get("", "; a comment"), None);
    assert_eq!(config.get("", "# another"), None);
    assert_eq!(config.groups(""), vec!["a"]);
    assert_eq!(config.groups("/a"), vec!["b"]);
}

#[test]
fn a_quoted_or_escaped_value_reads_as_wx_file_config_reads_it() {
    let config = LegacyConfig::parse("q=\"quoted value\"\ne=a\\tb\\\\c\n");
    assert_eq!(config.get("", "q"), Some("quoted value"));
    assert_eq!(config.get("", "e"), Some("a\tb\\c"));
}

#[test]
fn pcbnew_rules_move_into_board_design_settings() {
    let project = migrated(
        "[pcbnew]\nMinTrackWidth=0.3\nMinViaDrill=0.4\nTrackWidth1=0.25\nTrackWidth2=0.5\n\
         ViaDiameter1=0.8\n",
    );
    let bds = "board.design_settings";
    assert_eq!(at(&project, &format!("{bds}.rules.min_track_width")), 0.3);
    assert_eq!(
        at(&project, &format!("{bds}.rules.min_through_hole_diameter")),
        0.4
    );
    assert_eq!(
        at(&project, &format!("{bds}.track_widths")),
        &json!([0.25, 0.5])
    );
    assert_eq!(
        at(&project, &format!("{bds}.via_dimensions")),
        &json!([{"diameter": 0.8, "drill": 1.0}])
    );
    assert_eq!(
        at(&project, &format!("{bds}.zones_allow_external_fillets")),
        true
    );
}

#[test]
fn old_key_names_are_read_when_the_new_ones_are_missing() {
    let project = migrated("[pcbnew]\nModuleOutlineThickness=0.2\nPcbTextSizeV=1.7\n");
    let defaults = "board.design_settings.defaults";
    assert_eq!(at(&project, &format!("{defaults}.silk_line_width")), 0.2);
    assert_eq!(at(&project, &format!("{defaults}.other_line_width")), 0.2);
    assert_eq!(at(&project, &format!("{defaults}.copper_text_size_v")), 1.7);
}

/// `Set( "legacy." + group + "." + key )` names a group by its path, which starts with `/` (or
/// is empty, for the root), so the JSON pointer has an empty token after `legacy`. nlohmann makes
/// the missing `legacy` an array for that token, then can't index the array with it and throws:
/// KiCad's resave of issue4257 holds `"legacy": []`.
#[test]
fn an_unknown_group_leaves_legacy_an_empty_array() {
    let project = migrated("[myplugin]\nfoo=bar\n");
    assert_eq!(at(&project, "legacy"), &json!([]));
    // A group of only the entries the migration deletes adds nothing.
    let project = migrated("update=x\nversion=1\nlast_client=kicad\n[PcbFrame]\nversion=1\n");
    assert_eq!(at(&project, "legacy"), &Value::Null);
}

#[test]
fn a_number_kicad_cant_read_is_skipped() {
    let project = migrated("[pcbnew]\nMinClearance=0,2\n");
    assert_eq!(
        at(&project, "board.design_settings.rules.min_clearance"),
        at(
            &ProjectFile::new("board.kicad_pro"),
            "board.design_settings.rules.min_clearance"
        )
    );
}

/// A drill that is a number only in part keeps the part `wxString::ToCDouble` read.
#[test]
fn a_via_drill_read_in_part_keeps_the_part() {
    let project = migrated("[pcbnew]\nViaDiameter1=0.8\nViaDrill1=0,4\n");
    assert_eq!(
        at(&project, "board.design_settings.via_dimensions"),
        &json!([{"diameter": 0.8, "drill": 0.0}])
    );
}

#[test]
fn text_variables_keep_their_rule() {
    let project = migrated(
        "update=x\n[text_variables]\n1=plot:plot_files/\n2=stuff:whatever you want\n3=a:b:c\n\
         5=late:no\n[other]\n4=x:y\n",
    );
    assert_eq!(
        at(&project, "text_variables"),
        &json!({"plot": "plot_files/", "stuff": "whatever you want"})
    );
}

#[test]
fn sheet_names_move_into_sheets_and_a_top_level_sheet_is_named_for_the_project() {
    let project = migrated(
        "[sheetnames]\n1=00000000-0000-0000-0000-00005ea2d266:\n2=00000000-0000-0000-0000-00005e63adad:Sub\n",
    );
    assert_eq!(
        at(&project, "sheets"),
        &json!([
            ["00000000-0000-0000-0000-00005ea2d266", ""],
            ["00000000-0000-0000-0000-00005e63adad", "Sub"]
        ])
    );
    assert_eq!(
        at(&project, "schematic.top_level_sheets"),
        &json!([{
            "uuid": "00000000-0000-0000-0000-000000000000",
            "name": "board",
            "filename": "board.kicad_sch"
        }])
    );
}

/// A migration that fails (a legacy pair it can't store, visited after the sheet names) leaves
/// `LoadFromFile` unsuccessful, which adds no top-level sheet.
#[test]
fn a_failed_migration_adds_no_top_level_sheet() {
    let project = migrated("[zzz]\nfoo=bar\n");
    assert_eq!(at(&project, "schematic.top_level_sheets"), &json!([]));
    // The sheet names, visited after the failed group, make it a success again.
    let project =
        migrated("[aaa]\nfoo=bar\n[sheetnames]\n1=00000000-0000-0000-0000-000000000001:x\n");
    assert_eq!(
        at(&project, "schematic.top_level_sheets")
            .as_array()
            .map(Vec::len),
        Some(1)
    );
}

#[test]
fn schematic_and_library_settings_move_as_kicad_moves_them() {
    let project = migrated(
        "[LibeditFrame]\nPinnedItems1=device\nPinnedItems2=power\n\
         [cvpcb/equfiles]\nEquName1=a.equ\n\
         [eeschema]\nLibDir=libs\n[eeschema/libraries]\nLibName1=device\n\
         [schematic_editor]\nSubpartFirstId=65\nSpiceAjustPassiveValues=1\n\
         [pcbnew]\nLastNetListRead=net/\n",
    );
    assert_eq!(
        at(&project, "libraries.pinned_symbol_libs"),
        &json!(["device", "power"])
    );
    assert_eq!(at(&project, "cvpcb.equivalence_files"), &json!(["a.equ"]));
    assert_eq!(at(&project, "schematic.legacy_lib_dir"), "libs");
    assert_eq!(at(&project, "schematic.subpart_first_id"), 65);
    assert_eq!(at(&project, "schematic.spice_adjust_passive_values"), true);
    // With no `PinSymbolSize` or `TextOffsetRatio`, Eeschema 5's.
    assert_eq!(at(&project, "schematic.drawing.pin_symbol_size"), 0);
    assert_eq!(at(&project, "schematic.drawing.text_offset_ratio"), 0.08);
    assert_eq!(at(&project, "schematic.drawing.label_size_ratio"), 0.25);
    assert_eq!(at(&project, "pcbnew.last_paths.netlist"), "net/");
}

/// The migrated project is the project as loaded: a change makes it changed, nothing else.
#[test]
fn a_migrated_project_is_as_loaded() {
    let project = migrated("[text_variables]\n1=BOARD:Mine\n");
    assert!(!project.changed());
}

/// KiCad sets `KIPRJMOD` to the project's folder before it reads the file, and wxWidgets
/// expands it in every value read, in each of its three forms. No other variable is set here.
/// A backslash before `$` (written `\\` in the file, which unescapes it) is dropped whether or
/// not a variable follows.
#[test]
fn kiprjmod_expands_to_the_project_folder() {
    let config = LegacyConfig::parse(
        "[eeschema]\nLibDir=${KIPRJMOD}/lib\n\
         [schematic_editor]\nPlotDirectoryName=$KIPRJMOD/plot\nNetFmtName=$(KIPRJMOD)\n\
         PageLayoutDescrFile=${plot}/a\\\\$b\n",
    )
    .with_project_dir("/work/board");
    let mut project = ProjectFile::new("board.kicad_pro");
    project.migrate_from_legacy(&config);
    assert_eq!(at(&project, "schematic.legacy_lib_dir"), "/work/board/lib");
    assert_eq!(at(&project, "schematic.plot_directory"), "/work/board/plot");
    assert_eq!(at(&project, "schematic.net_format_name"), "/work/board");
    assert_eq!(
        at(&project, "schematic.page_layout_descr_file"),
        "${plot}/a$b"
    );
    // With no folder known, `KIPRJMOD` stays as written.
    let project = migrated("[eeschema]\nLibDir=${KIPRJMOD}/lib\n");
    assert_eq!(at(&project, "schematic.legacy_lib_dir"), "${KIPRJMOD}/lib");
}

/// `wxSplit`'s backslash keeps an escaped colon in the token, and stays before anything else.
#[test]
fn a_text_variable_splits_as_wx_split_splits_it() {
    // The file's `\\` is one backslash in the value.
    let project = migrated("[text_variables]\n1=a\\\\:b:c\n2=x\\\\y:z\n3=end:\n");
    assert_eq!(
        at(&project, "text_variables"),
        &json!({"a:b": "c", "x\\y": "z", "end": ""})
    );
}

/// `wxSplitPath` skips a `.` part but keeps the dot at the start of the next one.
#[test]
fn a_dot_in_a_group_path_reads_as_wx_split_path_reads_it() {
    let config = LegacyConfig::parse("[a/./b]\nk=v\n[c/../d]\nk=w\n");
    assert_eq!(config.groups("/a"), vec![".b"]);
    assert_eq!(config.get("/a/.b", "k"), Some("v"));
    assert_eq!(config.get("/d", "k"), Some("w"));
}

/// A file that isn't UTF-8 reads as Latin-1, as `wxConvAuto` falls back to it.
#[test]
fn a_file_that_isnt_utf8_reads_as_latin1() {
    let config = LegacyConfig::parse_bytes(b"[text_variables]\n1=N:caf\xe9\n");
    assert_eq!(config.get("/text_variables", "1"), Some("N:caf\u{e9}"));
}

const LF_PRO: &str = "update=22/05/2015 07:44:53\n[pcbnew]\nMinTrackWidth=0.3\nTrackWidth1=0.25\n\
                      ViaDrill1=0.4\n[general]\nTextVar=\"a b\"\n";

/// A `.pro` KiCad 5 wrote on Windows has CRLF line endings.
#[test]
fn crlf_line_endings_read_as_lf_does() {
    let crlf = LF_PRO.replace('\n', "\r\n");
    assert_eq!(migrated(&crlf).settings(), migrated(LF_PRO).settings());
    let config = LegacyConfig::parse_bytes(crlf.as_bytes());
    assert_eq!(config.get("/pcbnew", "MinTrackWidth"), Some("0.3"));
    assert_eq!(config.get("/general", "TextVar"), Some("a b"));
}

#[test]
fn a_utf8_byte_order_mark_reads_as_none_does() {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(LF_PRO.as_bytes());
    let config = LegacyConfig::parse_bytes(&bytes);
    let mut with_bom = ProjectFile::new("board.kicad_pro");
    with_bom.migrate_from_legacy(&config);
    assert_eq!(with_bom.settings(), migrated(LF_PRO).settings());
    assert_eq!(config.get("", "update"), Some("22/05/2015 07:44:53"));
}
