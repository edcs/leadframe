// Ported from KiCad: pcbnew/footprint_info_impl.cpp (FOOTPRINT_INFO_IMPL::load, FOOTPRINT_LIST_IMPL::loadFootprints), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (FP_CACHE::Load) @ 717864d
// Deliberate differences: KiCad loads a library when something asks for it and refreshes it when the files' timestamps change; these check the catalog `Libraries::catalog` builds from rows, its refresh when a folder's modification time changes, and the footprint text `footprint_text` reads, with no KiCad counterpart for the last two
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use lf_library::{Libraries, LibraryConfig, LibraryError, ResolvedRow};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("catalog-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A footprint file with the given pads, as `(number, attribute, layers)`.
fn footprint(name: &str, descr: &str, tags: &str, pads: &[(&str, &str, &str)]) -> String {
    let mut text = format!(
        "(footprint \"{name}\"\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(layer \"F.Cu\")\n\t(descr \"{descr}\")\n\t(tags \"{tags}\")\n"
    );
    for (number, attribute, layers) in pads {
        text.push_str(&format!(
            "\t(pad \"{number}\" {attribute} rect (at 0 0) (size 1 1) (layers {layers}))\n"
        ));
    }
    text.push_str(")\n");
    text
}

fn row(name: &str, path: Option<&Path>, loads: bool) -> ResolvedRow {
    ResolvedRow {
        name: name.into(),
        scope: lf_library::Scope::Global,
        kind: "KiCad".into(),
        uri: String::new(),
        path: path.map(Path::to_path_buf),
        description: String::new(),
        disabled: false,
        hidden: false,
        loads,
        error: (!loads).then(|| "Footprint library 'x' not found.".to_string()),
    }
}

fn libraries() -> Libraries {
    Libraries::new(LibraryConfig {
        env: BTreeMap::new(),
        ..LibraryConfig::default()
    })
}

const SMD: (&str, &str, &str) = ("1", "smd", "\"F.Cu\" \"F.Mask\"");

#[test]
fn the_catalog_has_what_kicads_footprint_list_has() {
    let dir = scratch("entries");
    let lib = dir.join("Mixed.pretty");
    write(
        &lib.join("Header.kicad_mod"),
        &footprint(
            "Header",
            "a pin header",
            "pin header",
            &[
                SMD,
                ("2", "smd", "\"F.Cu\""),
                // Two pads with one number count once; a pad with no copper isn't a pin;
                // an NPTH is a hole; a mounting pad name isn't a pin number.
                ("2", "smd", "\"F.Cu\""),
                ("3", "smd", "\"F.Paste\""),
                ("4", "np_thru_hole", "\"F.Cu\""),
                ("MP", "smd", "\"F.Cu\""),
                ("SH", "smd", "\"F.Cu\""),
                ("", "smd", "\"F.Cu\""),
                ("A1", "smd", "\"F.Cu\""),
                ("A12_B1", "smd", "\"F.Cu\""),
            ],
        ),
    );
    write(
        &lib.join("Another.kicad_mod"),
        &footprint("Another", "", "", &[SMD]),
    );
    write(&lib.join("notes.txt"), "not a footprint");

    let catalog = libraries().catalog(&[row("Mixed", Some(&lib), true)]);
    assert!(catalog.errors.is_empty(), "{:?}", catalog.errors);
    let names: Vec<&str> = catalog.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Another", "Header"]);

    let header = &catalog.entries[1];
    assert_eq!(header.library, "Mixed");
    assert_eq!(header.description, "a pin header");
    assert_eq!(header.keywords, "pin header");
    // `GetNumberedPadCount`: 1, 2, A1, A12 and B1. NPTH, MP, no number and no copper don't count.
    assert_eq!(header.pad_count, 5);
    // `GetUniquePadNumbers`: the distinct numbers of pads on copper, whatever they look like:
    // 1, 2, A1, A12_B1, MP and SH. An NPTH has no number.
    assert_eq!(header.unique_pad_count, 6);
}

#[test]
fn a_library_that_does_not_load_is_left_out() {
    let dir = scratch("skipped");
    let good = dir.join("Good.pretty");
    write(
        &good.join("One.kicad_mod"),
        &footprint("One", "", "", &[SMD]),
    );
    let disabled = dir.join("Off.pretty");
    write(
        &disabled.join("Two.kicad_mod"),
        &footprint("Two", "", "", &[SMD]),
    );
    let mut off = row("Off", Some(&disabled), false);
    off.disabled = true;

    let catalog = libraries().catalog(&[
        row("Missing", None, false),
        row("Good", Some(&good), true),
        off,
    ]);
    let libs: Vec<&str> = catalog.entries.iter().map(|e| e.library.as_str()).collect();
    assert_eq!(libs, ["Good"]);
}

#[test]
fn a_file_that_does_not_read_is_reported_and_the_rest_load() {
    let dir = scratch("broken");
    let lib = dir.join("Part.pretty");
    write(
        &lib.join("Fine.kicad_mod"),
        &footprint("Fine", "", "", &[SMD]),
    );
    write(&lib.join("Broken.kicad_mod"), "(footprint \"Broken\" (pad");

    let catalog = libraries().catalog(&[row("Part", Some(&lib), true)]);
    assert_eq!(catalog.entries.len(), 1);
    assert_eq!(catalog.errors.len(), 1);
    assert_eq!(catalog.errors[0].library, "Part");
    assert_eq!(catalog.errors[0].name, "Broken");
}

#[test]
fn a_library_is_read_again_when_its_folders_time_changes() {
    let dir = scratch("refresh");
    let lib = dir.join("Part.pretty");
    write(
        &lib.join("A.kicad_mod"),
        &footprint("A", "first", "", &[SMD]),
    );
    let libraries = libraries();
    let rows = [row("Part", Some(&lib), true)];
    let then = SystemTime::now() - Duration::from_secs(3600);
    let set_time = |at: SystemTime| {
        std::fs::File::open(&lib).unwrap().set_modified(at).unwrap();
    };
    set_time(then);
    let first = libraries.catalog(&rows);
    assert_eq!(first.entries.len(), 1);

    // The folder's time is the same, so the cache answers: a file edited in place isn't seen.
    write(
        &lib.join("A.kicad_mod"),
        &footprint("A", "second", "", &[SMD]),
    );
    write(&lib.join("B.kicad_mod"), &footprint("B", "", "", &[SMD]));
    set_time(then);
    let cached = libraries.catalog(&rows);
    assert_eq!(cached.entries.len(), 1);
    assert_eq!(cached.entries[0].description, "first");

    // A later time means the library is read again.
    set_time(then + Duration::from_secs(60));
    let fresh = libraries.catalog(&rows);
    assert_eq!(fresh.entries.len(), 2);
    assert_eq!(fresh.entries[0].description, "second");
}

#[test]
fn footprint_text_is_the_file_as_it_is_on_disk() {
    let dir = scratch("text");
    let lib = dir.join("Part.pretty");
    let text = footprint("Dotted.Name", "kept as written", "", &[SMD]);
    write(&lib.join("Dotted.Name.kicad_mod"), &text);
    let libraries = libraries();
    let part = row("Part", Some(&lib), true);
    assert_eq!(
        libraries.footprint_text(&part, "Dotted.Name").unwrap(),
        text
    );

    match libraries.footprint_text(&part, "Absent") {
        Err(LibraryError::NotFound { library, name }) => {
            assert_eq!((library.as_str(), name.as_str()), ("Part", "Absent"));
        }
        other => panic!("{other:?}"),
    }
    // A name can't leave the library's folder.
    for name in ["../Part.pretty/Dotted.Name", "sub/Dotted.Name", ""] {
        assert!(matches!(
            libraries.footprint_text(&part, name),
            Err(LibraryError::NotFound { .. })
        ));
    }

    let missing = row("Missing", None, false);
    match libraries.footprint_text(&missing, "Dotted.Name") {
        Err(LibraryError::NotLoaded { library, reason }) => {
            assert_eq!(library, "Missing");
            assert_eq!(reason, "Footprint library 'x' not found.");
        }
        other => panic!("{other:?}"),
    }
}

/// KiCad's own library: every footprint is in the catalog, and a second call answers from the
/// cache.
#[test]
fn the_stock_library_catalog_has_every_footprint() {
    let root = PathBuf::from("/usr/share/kicad-nightly/footprints");
    if !root.is_dir() {
        eprintln!("skipped: {} is not installed", root.display());
        return;
    }
    let mut rows = Vec::new();
    let mut files = 0;
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "pretty"))
        .collect();
    folders.sort();
    for folder in &folders {
        files += std::fs::read_dir(folder)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|e| e == "kicad_mod")
            })
            .count();
        let name = folder.file_stem().unwrap().to_string_lossy();
        rows.push(row(&name, Some(folder), true));
    }
    let libraries = libraries();
    let start = std::time::Instant::now();
    let catalog = libraries.catalog(&rows);
    let cold = start.elapsed();
    let start = std::time::Instant::now();
    let again = libraries.catalog(&rows);
    let warm = start.elapsed();
    eprintln!(
        "{} footprints in {} libraries: cold {cold:?}, cached {warm:?}",
        catalog.entries.len(),
        folders.len()
    );
    assert!(catalog.errors.is_empty(), "{:?}", catalog.errors);
    assert_eq!(catalog.entries.len(), files);
    assert_eq!(again.entries.len(), files);
}
