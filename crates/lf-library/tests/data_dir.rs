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

/// The variables of a machine without KiCad whose data directory is `dir`.
fn without_kicad(dir: &std::path::Path) -> BTreeMap<String, String> {
    let kicad_home = dir.join("kicad");
    env(&[
        ("LEADFRAME_DATA_DIR", dir.to_str().unwrap()),
        ("PATH", ""),
        ("KICAD_CONFIG_HOME", kicad_home.to_str().unwrap()),
    ])
}

/// A fetched commit's folder under `data/footprints`, holding the `.pretty` folders named.
fn fetched_commit(data: &std::path::Path, commit: &str, libraries: &[&str]) -> PathBuf {
    let folder = data.join("footprints").join(commit);
    for lib in libraries {
        std::fs::create_dir_all(folder.join(format!("{lib}.pretty"))).unwrap();
    }
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// The table a fetch writes, with a row of the user's own after the fetched ones.
fn write_fetched_table(data: &std::path::Path, libraries: &[&str]) {
    let mut text = String::from("(fp_lib_table\n\t(version 7)\n");
    for lib in libraries {
        text.push_str(&format!(
            "\t(lib (name \"{lib}\") (type \"KiCad\") (uri \"${{KICAD11_FOOTPRINT_DIR}}/{lib}.pretty\") (options \"\") (descr \"\"))\n"
        ));
    }
    let mine = data.join("mine.pretty");
    std::fs::create_dir_all(&mine).unwrap();
    text.push_str(&format!(
        "\t(lib (name \"Mine\") (type \"KiCad\") (uri \"{}\") (options \"\") (descr \"\"))\n)\n",
        mine.display()
    ));
    std::fs::write(data.join("fp-lib-table"), text).unwrap();
}

/// Sets the modification time of the folder `dir`.
fn set_modified(dir: &std::path::Path, time: std::time::SystemTime) {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_BACKUP_SEMANTICS, which opening a folder needs; writing its times needs
        // write access.
        options.write(true).custom_flags(0x0200_0000);
    }
    options.open(dir).unwrap().set_modified(time).unwrap();
}

fn loaded(config: &LibraryConfig) -> Vec<(String, bool)> {
    lf_library::Libraries::new(config.clone())
        .rows(None, &BTreeMap::new())
        .into_iter()
        .map(|r| (r.name, r.loads))
        .collect()
}

#[test]
fn an_older_fetch_keeps_loading_after_the_pin_moves() {
    let dir = scratch("older");
    let old = "0123456789abcdef0123456789abcdef01234567";
    let folder = fetched_commit(&dir, old, &["A", "B"]);
    write_fetched_table(&dir, &["A", "B"]);

    let config = LibraryConfig::from_variables_with(without_kicad(&dir), &[]);
    assert_eq!(config.install_footprint_dir, Some(folder));
    assert_eq!(config.settings_dir, Some(dir.clone()));
    assert_eq!(
        loaded(&config),
        [
            ("A".to_string(), true),
            ("B".to_string(), true),
            ("Mine".to_string(), true)
        ]
    );
    let notice = config.notice.expect("a notice that the fetch is older");
    assert!(notice.contains(old), "{notice}");
    assert!(notice.contains(FOOTPRINTS_PIN.commit), "{notice}");
    assert!(notice.contains("leadframe libraries fetch"), "{notice}");
}

#[test]
fn the_pinned_fetch_is_used_without_a_notice() {
    let dir = scratch("pinned");
    fetched_commit(&dir, "0123456789abcdef0123456789abcdef01234567", &["Old"]);
    let pinned = fetched_commit(&dir, FOOTPRINTS_PIN.commit, &["A"]);
    write_fetched_table(&dir, &["A"]);

    let config = LibraryConfig::from_variables_with(without_kicad(&dir), &[]);
    assert_eq!(config.install_footprint_dir, Some(pinned));
    assert_eq!(config.settings_dir, Some(dir.clone()));
    assert_eq!(config.notice, None);
    assert_eq!(
        loaded(&config),
        [("A".to_string(), true), ("Mine".to_string(), true)]
    );
}

#[test]
fn without_any_fetch_there_is_no_fetched_mode() {
    let dir = scratch("none");
    std::fs::create_dir_all(dir.join("footprints")).unwrap();
    let config = LibraryConfig::from_variables_with(without_kicad(&dir), &[]);
    assert_eq!(config.install_footprint_dir, None);
    assert_eq!(config.settings_dir, Some(dir.join("kicad/11.0")));
    assert_eq!(config.notice, None);
}

#[test]
fn the_newest_older_fetch_wins() {
    let dir = scratch("newest");
    let older = fetched_commit(&dir, "1111111111111111111111111111111111111111", &["A"]);
    let newer = fetched_commit(&dir, "2222222222222222222222222222222222222222", &["A"]);
    let now = std::time::SystemTime::now();
    set_modified(&older, now - std::time::Duration::from_secs(3600));
    set_modified(&newer, now - std::time::Duration::from_secs(60));

    let config = LibraryConfig::from_variables_with(without_kicad(&dir), &[]);
    assert_eq!(config.install_footprint_dir, Some(newer.clone()));
    assert!(config.notice.unwrap().contains("2222222222"));

    // The other way round, the other one.
    set_modified(&older, now);
    let config = LibraryConfig::from_variables_with(without_kicad(&dir), &[]);
    assert_eq!(config.install_footprint_dir, Some(older));
}

#[test]
fn a_leftover_fetch_scratch_folder_is_ignored() {
    let dir = scratch("scratch");
    fetched_commit(&dir, ".fetch-12345", &["A"]);
    std::fs::create_dir_all(dir.join(".fetch-12345/unpacked/A.pretty")).unwrap();
    // A folder without libraries isn't a fetch either.
    std::fs::create_dir_all(dir.join("footprints/empty")).unwrap();

    let config = LibraryConfig::from_variables_with(without_kicad(&dir), &[]);
    assert_eq!(config.install_footprint_dir, None);
    assert_eq!(config.settings_dir, Some(dir.join("kicad/11.0")));
    assert_eq!(config.notice, None);
}
