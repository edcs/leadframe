// Ported from KiCad: none (tests of Leadframe's data directory and fetched-library config)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::path::PathBuf;

use lf_library::{FOOTPRINTS_PIN, LibraryConfig, data_dir_in, fetched_footprints_dir};

fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("data-dir-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_data_directory_variable_wins() {
    let e = env(&[
        ("LEADFRAME_DATA_DIR", "/somewhere"),
        ("HOME", "/home/x"),
        ("XDG_DATA_HOME", "/xdg"),
    ]);
    assert_eq!(data_dir_in(&e), Some(PathBuf::from("/somewhere")));
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn on_linux_it_is_the_xdg_data_home_or_the_local_share() {
    let e = env(&[("HOME", "/home/x"), ("XDG_DATA_HOME", "/xdg")]);
    assert_eq!(data_dir_in(&e), Some(PathBuf::from("/xdg/leadframe")));
    let e = env(&[("HOME", "/home/x")]);
    assert_eq!(
        data_dir_in(&e),
        Some(PathBuf::from("/home/x/.local/share/leadframe"))
    );
    assert_eq!(data_dir_in(&env(&[])), None);
}

#[cfg(target_os = "macos")]
#[test]
fn on_macos_it_is_application_support() {
    let e = env(&[("HOME", "/Users/x")]);
    assert_eq!(
        data_dir_in(&e),
        Some(PathBuf::from(
            "/Users/x/Library/Application Support/leadframe"
        ))
    );
}

#[test]
fn a_fetched_library_stands_in_for_a_missing_install() {
    let dir = scratch("fetched");
    let fetched = fetched_footprints_dir(&dir);
    assert!(fetched.ends_with(FOOTPRINTS_PIN.commit));
    let kicad_home = dir.join("kicad");
    let vars = |extra: &[(&str, &str)]| {
        let mut pairs = vec![
            ("LEADFRAME_DATA_DIR", dir.to_str().unwrap()),
            ("PATH", ""),
            ("KICAD_CONFIG_HOME", kicad_home.to_str().unwrap()),
        ];
        pairs.extend_from_slice(extra);
        env(&pairs)
    };

    // Nothing fetched yet: KiCad's own settings directory, no install.
    let config = LibraryConfig::from_variables_with(vars(&[]), &[]);
    assert_eq!(config.install_footprint_dir, None);
    assert_eq!(config.settings_dir, Some(dir.join("kicad/11.0")));

    // Fetched: the data directory holds the global table and the install.
    std::fs::create_dir_all(&fetched).unwrap();
    let config = LibraryConfig::from_variables_with(vars(&[]), &[]);
    assert_eq!(config.install_footprint_dir, Some(fetched.clone()));
    assert_eq!(config.settings_dir, Some(dir.clone()));

    // KiCad's install, when found, wins.
    let install = dir.join("install");
    let config = LibraryConfig::from_variables(vars(&[(
        "KICAD11_FOOTPRINT_DIR",
        install.to_str().unwrap(),
    )]));
    assert_eq!(config.install_footprint_dir, Some(install));
    assert_eq!(config.settings_dir, Some(dir.join("kicad/11.0")));
}
