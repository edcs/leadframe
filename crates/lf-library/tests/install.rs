// Ported from KiCad: none (tests of finding KiCad's install as common/paths.cpp does)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's install found where its installers put it, from fixture folders laid out as a Mac app
//! bundle and a Windows install, so the tests run on any platform. Each test works in its own
//! folder under `target/tmp/`.
//!
//! The Mac lookup was also checked against a real install: a KiCad nightly's disk image copied
//! to `/Applications/KiCad/KiCad.app` on an Apple Silicon Mac that had never opened its
//! window. `a_real_kicad_install_is_found` repeats that check on a Mac with
//! `LEADFRAME_REAL_KICAD` set.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lf_library::{LibraryConfig, Platform, fetched_footprints_dir, standard_stock_dirs};

fn env(pairs: &[(&str, &Path)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned()))
        .chain([("PATH".to_string(), String::new())])
        .collect()
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("install-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A KiCad stock data folder: `footprints` with one library, and `template` with the stock table.
fn stock_data(dir: &Path) {
    std::fs::create_dir_all(dir.join("footprints/Device.pretty")).unwrap();
    std::fs::create_dir_all(dir.join("template")).unwrap();
    std::fs::write(
        dir.join("template/fp-lib-table"),
        "(fp_lib_table\n\t(version 7)\n\t(lib (name \"Device\") (type \"KiCad\") (uri \"${KICAD10_FOOTPRINT_DIR}/Device.pretty\") (options \"\") (descr \"\"))\n)\n",
    )
    .unwrap();
}

#[test]
fn a_mac_app_bundle_in_applications_is_found() {
    let root = scratch("mac");
    let home = root.join("Users/x");
    std::fs::create_dir_all(&home).unwrap();
    let shared = root.join("Applications/KiCad/KiCad.app/Contents/SharedSupport");
    stock_data(&shared);
    let e = env(&[("HOME", &home), ("KICAD_CONFIG_HOME", &root.join("cfg"))]);

    let stock = standard_stock_dirs(Platform::MacOs, &e, &root);
    assert_eq!(stock[0], shared);
    let config = LibraryConfig::from_variables_with(e, &stock);
    assert_eq!(
        config.install_footprint_dir,
        Some(shared.join("footprints"))
    );
    assert_eq!(config.template_dir, Some(shared.join("template")));
    assert_eq!(config.settings_dir, Some(root.join("cfg/11.0")));

    // The stock table's rows resolve into the bundle.
    let rows = lf_library::Libraries::new(config).rows(None, &BTreeMap::new());
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].name, "Device");
    assert!(rows[0].loads, "{rows:?}");
    assert_eq!(rows[0].path, Some(shared.join("footprints/Device.pretty")));
}

#[test]
fn a_mac_app_bundle_in_the_home_applications_is_found() {
    let root = scratch("mac-home");
    let home = root.join("Users/x");
    let shared = home.join("Applications/KiCad/KiCad.app/Contents/SharedSupport");
    stock_data(&shared);
    let e = env(&[("HOME", &home)]);
    let config = LibraryConfig::from_variables_with(
        e.clone(),
        &standard_stock_dirs(Platform::MacOs, &e, &root),
    );
    assert_eq!(
        config.install_footprint_dir,
        Some(shared.join("footprints"))
    );
}

#[test]
fn a_kicad_cli_inside_a_mac_app_bundle_finds_its_shared_support() {
    let root = scratch("mac-cli");
    let bundle = root.join("Somewhere/KiCad.app");
    stock_data(&bundle.join("Contents/SharedSupport"));
    let bin = bundle.join("Contents/MacOS");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("kicad-cli"), "").unwrap();
    let mut e = env(&[("HOME", &root)]);
    e.insert("PATH".into(), bin.to_string_lossy().into_owned());
    let config = LibraryConfig::from_variables_with(e, &[]);
    assert_eq!(
        config.install_footprint_dir,
        Some(bundle.join("Contents/SharedSupport/footprints"))
    );
}

#[test]
fn a_windows_install_in_program_files_is_found() {
    let root = scratch("windows");
    let program_files = root.join("Program Files");
    let share = program_files.join("KiCad/11.0/share/kicad");
    stock_data(&share);
    let appdata = root.join("AppData/Roaming");

    // From `ProgramFiles`, and from the drive's root when it isn't set.
    let e = env(&[("ProgramFiles", &program_files), ("APPDATA", &appdata)]);
    let stock = standard_stock_dirs(Platform::Windows, &e, Path::new("/nowhere"));
    assert!(stock.contains(&share), "{stock:?}");
    let e = env(&[("APPDATA", &appdata)]);
    let stock = standard_stock_dirs(Platform::Windows, &e, &root);
    assert!(stock.contains(&share), "{stock:?}");

    let config = LibraryConfig::from_variables_with(e, &stock);
    assert_eq!(config.install_footprint_dir, Some(share.join("footprints")));
    assert_eq!(config.template_dir, Some(share.join("template")));
}

#[test]
fn on_windows_kicad_stock_data_home_comes_first() {
    let root = scratch("windows-stock-home");
    let elsewhere = root.join("elsewhere");
    stock_data(&elsewhere);
    stock_data(&root.join("Program Files/KiCad/11.0/share/kicad"));
    let e = env(&[("KICAD_STOCK_DATA_HOME", &elsewhere)]);
    let stock = standard_stock_dirs(Platform::Windows, &e, &root);
    let config = LibraryConfig::from_variables_with(e, &stock);
    assert_eq!(
        config.install_footprint_dir,
        Some(elsewhere.join("footprints"))
    );
}

#[test]
fn the_variables_and_the_kicad_cli_come_before_the_standard_places() {
    let root = scratch("order");
    let shared = root.join("Applications/KiCad/KiCad.app/Contents/SharedSupport");
    stock_data(&shared);
    let mine = root.join("mine");
    let e = env(&[("HOME", &root), ("KICAD11_FOOTPRINT_DIR", &mine)]);
    let stock = standard_stock_dirs(Platform::MacOs, &e, &root);
    let config = LibraryConfig::from_variables_with(e, &stock);
    assert_eq!(config.install_footprint_dir, Some(mine));
    // The template still comes from the install, as KiCad defines each variable on its own.
    assert_eq!(config.template_dir, Some(shared.join("template")));

    // Linux has no standard places: KiCad's are compiled in, and the kicad-cli stands in.
    assert!(standard_stock_dirs(Platform::Other, &env(&[("HOME", &root)]), &root).is_empty());
}

#[test]
fn a_kicad_table_the_fetched_library_stands_in_for_is_named() {
    let root = scratch("set-aside");
    let data = root.join("data");
    let cfg = root.join("cfg");
    std::fs::create_dir_all(fetched_footprints_dir(&data)).unwrap();
    std::fs::create_dir_all(cfg.join("11.0")).unwrap();
    let e = env(&[("LEADFRAME_DATA_DIR", &data), ("KICAD_CONFIG_HOME", &cfg)]);

    // No KiCad table: nothing is set aside.
    let config = LibraryConfig::from_variables_with(e.clone(), &[]);
    assert_eq!(config.settings_dir, Some(data.clone()));
    assert_eq!(config.kicad_table_set_aside(), None);

    // KiCad's table is there but not read: it is named, and left as it is.
    let table = cfg.join("11.0/fp-lib-table");
    std::fs::write(&table, "(fp_lib_table (version 7))\n").unwrap();
    let config = LibraryConfig::from_variables_with(e.clone(), &[]);
    assert_eq!(config.kicad_table_set_aside(), Some(table.clone()));

    // With KiCad found, its table is the one read, so none is set aside.
    let shared = root.join("Applications/KiCad/KiCad.app/Contents/SharedSupport");
    stock_data(&shared);
    let config = LibraryConfig::from_variables_with(e, &[shared]);
    assert_eq!(config.settings_dir, Some(cfg.join("11.0")));
    assert_eq!(config.kicad_table_set_aside(), None);
}

/// The check against a real install on a Mac, run with `LEADFRAME_REAL_KICAD` set: the bundle
/// the disk image installs is found both with the user's own settings and with a fresh home
/// folder, where KiCad never ran and there is no global table.
#[cfg(target_os = "macos")]
#[test]
fn a_real_kicad_install_is_found() {
    if std::env::var_os("LEADFRAME_REAL_KICAD").is_none() {
        return;
    }
    let shared = PathBuf::from("/Applications/KiCad/KiCad.app/Contents/SharedSupport");
    assert!(shared.is_dir(), "no KiCad bundle at {}", shared.display());

    let fresh = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("install-real-home");
    let _ = std::fs::remove_dir_all(&fresh);
    std::fs::create_dir_all(&fresh).unwrap();

    let real: BTreeMap<String, String> = std::env::vars().collect();
    let mut never_ran = real.clone();
    never_ran.insert("HOME".to_string(), fresh.to_string_lossy().into_owned());
    for name in [
        "KICAD_CONFIG_HOME",
        "KICAD11_FOOTPRINT_DIR",
        "KICAD11_TEMPLATE_DIR",
    ] {
        never_ran.remove(name);
    }
    // No kicad-cli on PATH, so only the standard places can find the install.
    never_ran.insert("PATH".to_string(), String::new());

    for (case, vars) in [("real home", real), ("fresh home", never_ran)] {
        let stock = standard_stock_dirs(Platform::current(), &vars, Path::new("/"));
        assert!(stock.contains(&shared), "{case}: {stock:?}");

        let config = LibraryConfig::from_variables(vars);
        let footprints = config
            .install_footprint_dir
            .clone()
            .unwrap_or_else(|| panic!("{case}: no install found"));
        assert!(footprints.starts_with(&shared), "{case}: {footprints:?}");

        let libraries = lf_library::Libraries::new(config);
        let rows = libraries.rows(None, &BTreeMap::new());
        let resistors = rows
            .iter()
            .find(|r| r.name == "Resistor_SMD")
            .unwrap_or_else(|| panic!("{case}: no Resistor_SMD row in {} rows", rows.len()));
        assert!(resistors.loads, "{case}: {resistors:?}");
        let text = libraries
            .footprint_text(resistors, "R_0603_1608Metric")
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        assert!(text.contains("R_0603_1608Metric"), "{case}");
        println!(
            "{case}: install {}, settings {:?}, Resistor_SMD at {:?}",
            footprints.display(),
            libraries.config().settings_dir,
            resistors.path
        );
    }
}
