// Ported from KiCad: qa/tests/common/test_library_tables.cpp (NestedTablesDisabledHidden, the cycle fixtures of ParseFromFile) @ 717864d
// Deliberate differences: KiCad's symbol-table fixtures are read as footprint tables by swapping the header word; KiCad checks the nested cases through its library manager, and these check the rows `Libraries::rows` gives; the project-over-global, versioned-variable, first-run, not-loading and settings cases have no KiCad counterpart
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lf_library::{
    Libraries, LibraryConfig, ResolvedRow, Scope, expand, read_table_file, user_settings_path,
};

/// A clean directory under `target/tmp`, one per test.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("resolve-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn config_in(dir: &Path) -> LibraryConfig {
    LibraryConfig {
        settings_dir: Some(dir.join("settings")),
        ..LibraryConfig::default()
    }
}

/// A table text with one `KiCad` row per `(name, uri)`.
fn table_text(rows: &[(&str, &str)]) -> String {
    let mut text = String::from("(fp_lib_table\n\t(version 7)\n");
    for (name, uri) in rows {
        text.push_str(&format!(
            "\t(lib (name \"{name}\") (type \"KiCad\") (uri \"{uri}\") (options \"\") (descr \"\"))\n"
        ));
    }
    text.push_str(")\n");
    text
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A config whose global table has `rows`, in a settings directory of its own.
fn libraries_with(mut config: LibraryConfig, rows: &[(&str, &str)]) -> Libraries {
    write(
        &config.settings_dir.clone().unwrap().join("fp-lib-table"),
        &table_text(rows),
    );
    config.env = BTreeMap::new();
    Libraries::new(config)
}

/// The fixtures of KiCad's `qa/data/libraries`, read as footprint tables, copied into `dir`.
fn install_fixtures(dir: &Path) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    for entry in std::fs::read_dir(data).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let text = std::fs::read_to_string(&path).unwrap();
            let text = text.replacen("(sym_lib_table", "(fp_lib_table", 1);
            write(&dir.join(path.file_name().unwrap()), &text);
        }
    }
}

fn names(rows: &[ResolvedRow]) -> Vec<&str> {
    rows.iter().map(|r| r.name.as_str()).collect()
}

fn find<'a>(rows: &'a [ResolvedRow], name: &str) -> &'a ResolvedRow {
    rows.iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no row {name}"))
}

#[test]
fn a_project_row_hides_the_global_row_of_the_same_name() {
    let dir = scratch("project-hides-global");
    let mut config = config_in(&dir);
    config.install_footprint_dir = Some(dir.join("footprints"));
    let libs = libraries_with(
        config,
        &[
            ("Device", "${KICAD11_FOOTPRINT_DIR}/Device.pretty"),
            ("Other", "${KICAD11_FOOTPRINT_DIR}/Other.pretty"),
        ],
    );
    let board = dir.join("board");
    write(
        &board.join("fp-lib-table"),
        &table_text(&[("Device", "${KIPRJMOD}/local.pretty")]),
    );
    let rows = libs.rows(Some(&board), &BTreeMap::new());
    let device: Vec<_> = rows.iter().filter(|r| r.name == "Device").collect();
    assert_eq!(device.len(), 1);
    assert_eq!(device[0].scope, Scope::Project);
    assert_eq!(
        device[0].path.as_deref(),
        Some(board.join("local.pretty").as_path())
    );
    // The project row keeps the global row's place.
    assert_eq!(names(&rows), ["Device", "Other"]);
}

#[test]
fn project_rows_not_in_the_global_table_follow_it() {
    let dir = scratch("project-after-global");
    let libs = libraries_with(config_in(&dir), &[("A", "/a.pretty"), ("B", "/b.pretty")]);
    let board = dir.join("board");
    write(
        &board.join("fp-lib-table"),
        &table_text(&[("C", "/c.pretty"), ("A", "/a2.pretty")]),
    );
    let rows = libs.rows(Some(&board), &BTreeMap::new());
    assert_eq!(names(&rows), ["A", "B", "C"]);
    assert_eq!(find(&rows, "A").uri, "/a2.pretty");
    assert_eq!(find(&rows, "C").scope, Scope::Project);
    assert_eq!(find(&rows, "B").scope, Scope::Global);
}

#[test]
fn an_older_versioned_footprint_dir_falls_back_to_the_current_one() {
    let dir = scratch("versioned-fallback");
    let mut config = config_in(&dir);
    config.install_footprint_dir = Some("/opt/kicad/footprints".into());
    let libs = libraries_with(config, &[("R", "${KICAD10_FOOTPRINT_DIR}/R.pretty")]);
    let rows = libs.rows(None, &BTreeMap::new());
    assert_eq!(
        find(&rows, "R").path.as_deref(),
        Some(Path::new("/opt/kicad/footprints/R.pretty"))
    );

    let vars =
        |name: &str| (name == "KICAD11_FOOTPRINT_DIR").then(|| "/opt/kicad/footprints".to_string());
    assert_eq!(
        expand("${KICAD10_FOOTPRINT_DIR}/R.pretty", &vars),
        "/opt/kicad/footprints/R.pretty"
    );
}

#[test]
fn a_missing_global_table_reads_as_kicads_first_run_table() {
    let dir = scratch("first-run");
    let footprints = dir.join("share/footprints");
    std::fs::create_dir_all(footprints.join("A.pretty")).unwrap();
    write(
        &dir.join("share/template/fp-lib-table"),
        &table_text(&[
            ("A", "${KICAD10_FOOTPRINT_DIR}/A.pretty"),
            ("B", "${KICAD10_FOOTPRINT_DIR}/B.pretty"),
        ]),
    );
    let libs = Libraries::new(LibraryConfig {
        settings_dir: Some(dir.join("no-such-settings")),
        install_footprint_dir: Some(footprints.clone()),
        template_dir: Some(dir.join("share/template")),
        env: BTreeMap::new(),
        notice: None,
    });
    let rows = libs.rows(None, &BTreeMap::new());
    assert_eq!(names(&rows), ["A", "B"]);
    assert!(find(&rows, "A").loads);
    assert_eq!(
        find(&rows, "A").path.as_deref(),
        Some(footprints.join("A.pretty").as_path())
    );
    assert!(!find(&rows, "B").loads);
    // Nothing was written.
    assert!(!dir.join("no-such-settings").exists());

    // With no stock table either, there are no libraries.
    let bare = Libraries::new(config_in(&scratch("first-run-bare")));
    assert!(bare.rows(None, &BTreeMap::new()).is_empty());
}

#[test]
fn rows_that_do_not_load_say_why() {
    let dir = scratch("not-loading");
    let present = dir.join("present.pretty");
    std::fs::create_dir_all(&present).unwrap();
    write(
        &dir.join("settings/fp-lib-table"),
        &format!(
            "(fp_lib_table\n\t(version 7)\n\
             \t(lib (name \"Missing\") (type \"KiCad\") (uri \"{dir}/missing.pretty\") (options \"\") (descr \"\"))\n\
             \t(lib (name \"Eagle\") (type \"Eagle\") (uri \"{dir}/x.lbr\") (options \"\") (descr \"\"))\n\
             \t(lib (name \"Undef\") (type \"KiCad\") (uri \"${{NOBODY_DEFINED}}/u.pretty\") (options \"\") (descr \"\"))\n\
             \t(lib (name \"Off\") (type \"KiCad\") (uri \"{dir}/off.pretty\") (options \"\") (descr \"\") (disabled))\n\
             \t(lib (name \"Hid\") (type \"KiCad\") (uri \"{dir}/present.pretty\") (options \"\") (descr \"\") (hidden))\n\
             )\n",
            dir = dir.display()
        ),
    );
    let libs = Libraries::new(config_in(&dir));
    let rows = libs.rows(None, &BTreeMap::new());

    let missing = find(&rows, "Missing");
    assert!(!missing.loads);
    assert_eq!(
        missing.error.as_deref(),
        Some(
            format!(
                "Footprint library '{}/missing.pretty' not found.",
                dir.display()
            )
            .as_str()
        )
    );

    let eagle = find(&rows, "Eagle");
    assert!(!eagle.loads);
    assert!(eagle.error.as_deref().unwrap().contains("Eagle"));
    assert!(eagle.path.is_none());

    let undef = find(&rows, "Undef");
    assert!(!undef.loads);
    assert!(undef.error.as_deref().unwrap().contains("NOBODY_DEFINED"));
    assert!(undef.path.is_none());

    let off = find(&rows, "Off");
    assert!(off.disabled && !off.loads && off.error.is_none());

    let hid = find(&rows, "Hid");
    assert!(hid.hidden && hid.loads && hid.error.is_none());
}

#[test]
fn variables_resolve_in_kicads_order() {
    let dir = scratch("variable-order");
    let mut config = config_in(&dir);
    config.install_footprint_dir = Some("/install".into());
    write(
        &dir.join("settings/kicad_common.json"),
        r#"{"environment": {"vars": {"FROM_JSON": "/json", "BOTH": "/json", "KICAD11_FOOTPRINT_DIR": "/user"}}}"#,
    );
    config.env.insert("BOTH".into(), "/env".into());
    config.env.insert("TEXT".into(), "/env-text".into());
    let libs = libraries_with_existing_settings(
        config,
        &[
            ("Json", "${FROM_JSON}/a.pretty"),
            ("Both", "${BOTH}/a.pretty"),
            ("Text", "${TEXT}/a.pretty"),
            ("Fp", "${KICAD11_FOOTPRINT_DIR}/a.pretty"),
        ],
        &dir,
    );
    let text: BTreeMap<String, String> = [("TEXT".to_string(), "/text".to_string())].into();
    let rows = libs.rows(None, &text);
    let path = |n: &str| find(&rows, n).path.clone().unwrap();
    assert_eq!(path("Json"), Path::new("/json/a.pretty"));
    assert_eq!(path("Both"), Path::new("/env/a.pretty"));
    assert_eq!(path("Text"), Path::new("/text/a.pretty"));
    // The user's own definition beats the install default.
    assert_eq!(path("Fp"), Path::new("/user/a.pretty"));
}

fn libraries_with_existing_settings(
    config: LibraryConfig,
    rows: &[(&str, &str)],
    dir: &Path,
) -> Libraries {
    write(&dir.join("settings/fp-lib-table"), &table_text(rows));
    Libraries::new(config)
}

#[test]
fn nested_tables_expand_in_place_and_a_disabled_one_is_left_out() {
    let dir = scratch("nested-disabled");
    install_fixtures(&dir);
    std::fs::rename(dir.join("nested-disabled"), dir.join("settings-table")).unwrap();
    let libs = global_from(&dir, "settings-table");
    let rows = libs.rows(None, &BTreeMap::new());
    assert_eq!(names(&rows), ["4xxx", "4xxx_IEEE", "74xx"]);
    // The fixtures name a symbol directory nobody defined.
    assert!(!rows[0].loads);
    assert!(
        rows[0]
            .error
            .as_deref()
            .unwrap()
            .contains("KICAD8_SYMBOL_DIR")
    );
}

#[test]
fn a_hidden_nested_table_hides_its_rows() {
    let dir = scratch("nested-hidden");
    install_fixtures(&dir);
    let libs = global_from(&dir, "nested-hidden");
    let rows = libs.rows(None, &BTreeMap::new());
    let names = names(&rows);
    assert_eq!(&names[..2], ["4xxx", "4xxx_IEEE"]);
    assert_eq!(names.last().copied(), Some("74xx"));
    assert!(names.len() > 4);
    // Every row of the nested table is hidden; the parent's own rows are not.
    assert!(rows[2..rows.len() - 1].iter().all(|r| r.hidden));
    assert_eq!(rows[2].name, "MCU_AnalogDevices");
    assert!(!rows[0].hidden && !rows.last().unwrap().hidden);
}

#[test]
fn a_table_that_names_itself_again_is_listed_as_not_loading() {
    let dir = scratch("cycle");
    install_fixtures(&dir);
    let libs = global_from(&dir, "cycle");
    let rows = libs.rows(None, &BTreeMap::new());
    // cycle -> cycle-child -> cycle-grandchild -> cycle: the last reference is the repeat.
    assert_eq!(names(&rows), ["4xxx", "Parent"]);
    let parent = find(&rows, "Parent");
    assert!(!parent.loads);
    assert_eq!(parent.kind, "Table");
    assert_eq!(
        parent.error.as_deref(),
        Some("A reference to this library table already exists")
    );
}

#[test]
fn a_nested_table_that_is_missing_is_listed_as_not_loading() {
    let dir = scratch("nested-missing");
    write(
        &dir.join("settings/fp-lib-table"),
        "(fp_lib_table (version 7)\n (lib (name \"Gone\") (type \"Table\") (uri \"nowhere\") (options \"\") (descr \"\")))\n",
    );
    let libs = Libraries::new(config_in(&dir));
    let rows = libs.rows(None, &BTreeMap::new());
    assert_eq!(names(&rows), ["Gone"]);
    assert!(rows[0].error.as_deref().unwrap().contains("does not exist"));
}

/// A library whose global table is the copy of the fixture `name` in `dir`.
fn global_from(dir: &Path, name: &str) -> Libraries {
    let settings = dir.join("settings");
    write(
        &settings.join("fp-lib-table"),
        &format!(
            "(fp_lib_table\n\t(version 7)\n\t(lib (name \"Root\") (type \"Table\") (uri \"{}\") (options \"\") (descr \"\"))\n)\n",
            dir.join(name).display()
        ),
    );
    Libraries::new(config_in(dir))
}

#[test]
fn a_blank_table_file_is_a_new_empty_table() {
    let dir = scratch("blank");
    write(&dir.join("settings/fp-lib-table"), "");
    let libs = Libraries::new(config_in(&dir));
    assert!(libs.rows(None, &BTreeMap::new()).is_empty());
    assert!(
        read_table_file(&dir.join("settings/fp-lib-table"))
            .unwrap()
            .rows
            .is_empty()
    );
}

#[test]
fn a_table_that_does_not_parse_names_its_file() {
    let dir = scratch("corrupt");
    install_fixtures(&dir);
    let file = dir.join("corrupted");
    let error = read_table_file(&file).unwrap_err();
    assert!(error.contains(&file.display().to_string()), "{error}");

    // And it is listed rather than silently dropped.
    write(
        &dir.join("settings/fp-lib-table"),
        "(fp_lib_table (version 7) (lib (name",
    );
    let libs = Libraries::new(config_in(&dir));
    let rows = libs.rows(None, &BTreeMap::new());
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].loads);
    assert!(rows[0].error.as_deref().unwrap().contains("fp-lib-table"));
}

#[test]
fn the_settings_directory_follows_kicads_rules() {
    let env = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    assert_eq!(
        user_settings_path(&env(&[("KICAD_CONFIG_HOME", "/cfg"), ("HOME", "/home/u")])),
        Some(PathBuf::from("/cfg/11.0"))
    );
    assert_eq!(user_settings_path(&env(&[])), None);
    if cfg!(target_os = "linux") {
        assert_eq!(
            user_settings_path(&env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/u")])),
            Some(PathBuf::from("/xdg/kicad/11.0"))
        );
        assert_eq!(
            user_settings_path(&env(&[("HOME", "/home/u")])),
            Some(PathBuf::from("/home/u/.config/kicad/11.0"))
        );
    }
}
