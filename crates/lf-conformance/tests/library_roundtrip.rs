// Ported from KiCad: none (Leadframe's check that every library footprint places and saves back)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every footprint of the stock library, placed and saved. For each library of the stock table,
//! `place_footprint` puts each of its footprints on an empty two-layer board, on a 25 mm grid,
//! and the board is saved. `kicad-cli pcb upgrade` on a copy must warn of nothing and write back
//! the same bytes, apart from the footprints listed in [`KICAD_CHANGES`]: KiCad's load rewrites
//! those, so their lines may differ, as long as Leadframe's reader rewrites them the same way (a
//! read and a write of Leadframe's save gives KiCad's resave).
//!
//! The library is the one [`lf_conformance::footprints`] reads: `LEADFRAME_FOOTPRINT_DIR` (such
//! as the folder `leadframe libraries fetch` unpacks) or the installed `kicad-nightly`'s. Without
//! a library or a `kicad-cli` the test prints why and passes, unless `LEADFRAME_REQUIRE_ORACLE`
//! is set. It runs a kicad-cli per library, so it is ignored by default:
//!
//! ```sh
//! cargo test --release -j 8 -p lf-conformance --test library_roundtrip -- --ignored --test-threads=8
//! ```
//!
//! `LIBRARY_ROUNDTRIP_ONLY=Resistor_SMD,Capacitor_SMD` checks those libraries only.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command as Process;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use lf_api::{Envelope, Workspace};
use lf_commit::Origin;
use lf_conformance::compare::{Outcome, diff};
use lf_conformance::footprints::harness_libraries;
use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{
    REQUIRE_ORACLE_VAR, cli_version, find_cli_from_env, require_oracle_from_env,
};
use lf_conformance::scratch::scratch_dir;
use serde_json::json;

/// The empty two-layer board KiCad opened for the place-footprint reference edit.
const BOARD: &str = "corpus/edits/place-footprint/before.kicad_pcb";

/// The grid the footprints are placed on, in millimetres.
const PITCH: f64 = 25.0;

/// The most kicad-cli runs at once.
const MAX_THREADS: usize = 8;

/// Footprints, by lib id, whose lines KiCad's resave changes where Leadframe's placement can't
/// follow, each with the reason.
const KICAD_CHANGES: &[(&str, &str)] = &[(
    "Symbol:Smolhaj_Scale_0.1",
    "its four leader dimensions: KiCad's reader takes the text position of a dimension in a \
     footprint as one in the footprint's frame (`SetLibTextPos` in `parsePCB_TEXT_effects`), \
     while its writer saves the text's board position, so every load moves the text by the \
     footprint's position. Placing the footprint, in KiCad as in Leadframe, saves the text where \
     it is drawn.",
)];

/// What checking one library found wrong.
struct Failure {
    library: String,
    detail: String,
}

#[test]
#[ignore = "runs kicad-cli on every library of the stock table; see the module docs"]
fn every_library_footprint_places_and_saves_back() {
    let require = require_oracle_from_env();
    let libraries = match harness_libraries() {
        Ok(libraries) => libraries,
        Err(why) => {
            assert!(!require, "{why}, and {REQUIRE_ORACLE_VAR} is set");
            println!("skipped: {why}");
            return;
        }
    };
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require,
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!("skipped: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)");
        return;
    };
    println!("oracle: {}", cli_version(&cli).unwrap());

    let root = workspace_root();
    let board = std::fs::read_to_string(root.join(BOARD)).unwrap();
    let scratch = scratch_dir("library-roundtrip");

    let rows = libraries.rows(Some(scratch.path()), &BTreeMap::new());
    let broken: Vec<String> = rows
        .iter()
        .filter(|r| !r.loads)
        .map(|r| {
            format!(
                "{}: {}",
                r.name,
                r.error.as_deref().unwrap_or("doesn't load")
            )
        })
        .collect();
    assert!(broken.is_empty(), "libraries that don't load: {broken:#?}");
    let catalog = libraries.catalog(&rows);
    assert!(
        catalog.errors.is_empty(),
        "footprints that don't read: {:#?}",
        catalog.errors
    );

    let only: Option<BTreeSet<String>> = std::env::var("LIBRARY_ROUNDTRIP_ONLY")
        .ok()
        .filter(|v| !v.is_empty())
        .map(|v| v.split(',').map(|s| s.trim().to_string()).collect());
    let mut by_library: Vec<(String, Vec<String>)> = Vec::new();
    for entry in &catalog.entries {
        if only.as_ref().is_some_and(|o| !o.contains(&entry.library)) {
            continue;
        }
        match by_library.last_mut() {
            Some((library, names)) if *library == entry.library => names.push(entry.name.clone()),
            _ => by_library.push((entry.library.clone(), vec![entry.name.clone()])),
        }
    }
    assert!(!by_library.is_empty(), "no footprints to place");

    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::<Failure>::new());
    let changed = Mutex::new(BTreeSet::<String>::new());
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(MAX_THREADS);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some((library, names)) = by_library.get(at) else {
                        break;
                    };
                    let dir = scratch.join(library);
                    std::fs::create_dir_all(&dir).unwrap();
                    let outcome = check_library(&dir, &board, &libraries, library, names, &cli);
                    match outcome {
                        Ok(listed) => changed.lock().unwrap().extend(listed),
                        Err(detail) => failures.lock().unwrap().push(Failure {
                            library: library.clone(),
                            detail,
                        }),
                    }
                }
            });
        }
    });

    let mut failures = failures.into_inner().unwrap();
    // A listed footprint that KiCad no longer changes is a stale entry, when its library ran.
    let ran: BTreeSet<&str> = by_library.iter().map(|(l, _)| l.as_str()).collect();
    let changed = changed.into_inner().unwrap();
    for (lib_id, _) in KICAD_CHANGES {
        let library = lib_id.split(':').next().unwrap_or_default();
        if ran.contains(library) && !changed.contains(*lib_id) {
            failures.push(Failure {
                library: library.to_string(),
                detail: format!(
                    "{lib_id} is listed in KICAD_CHANGES but KiCad no longer changes it"
                ),
            });
        }
    }
    let footprints: usize = by_library.iter().map(|(_, n)| n.len()).sum();
    println!(
        "{footprints} footprints in {} libraries; {} listed as changed by KiCad",
        by_library.len(),
        changed.len()
    );
    failures.sort_by(|a, b| a.library.cmp(&b.library));
    assert!(
        failures.is_empty(),
        "{} of {} libraries fail:\n{}",
        failures.len(),
        by_library.len(),
        failures
            .iter()
            .map(|f| format!("{}: {}", f.library, f.detail))
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}

/// Places every footprint `names` of `library` on `board`, saves into `dir`, and has kicad-cli
/// resave a copy. Returns the listed footprints whose lines KiCad changed.
fn check_library(
    dir: &Path,
    board: &str,
    libraries: &std::sync::Arc<lf_library::Libraries>,
    library: &str,
    names: &[String],
    cli: &Path,
) -> Result<Vec<String>, String> {
    let file = format!("{library}.kicad_pcb");
    std::fs::write(dir.join(&file), board).map_err(|e| e.to_string())?;
    let mut workspace = Workspace::new(dir);
    workspace.set_libraries(libraries.clone());
    let run = |workspace: &mut Workspace, command: serde_json::Value| {
        let envelope: Envelope = serde_json::from_value(command.clone()).unwrap();
        workspace
            .execute(envelope, Origin::Server)
            .map(|_| ())
            .map_err(|e| format!("{command} failed: {e:?}"))
    };
    run(
        &mut workspace,
        json!({"command": "open_board", "path": file}),
    )?;
    let columns = (names.len() as f64).sqrt().ceil() as usize;
    for (i, name) in names.iter().enumerate() {
        let (column, row) = (i % columns, i / columns);
        run(
            &mut workspace,
            json!({
                "command": "place_footprint",
                "library": library,
                "name": name,
                "x": PITCH * (column + 1) as f64,
                "y": PITCH * (row + 1) as f64,
            }),
        )?;
    }
    let saved = lf_pcb_io::save_board(&workspace.documents()[0].board)
        .map_err(|e| format!("saving: {e}"))?;
    // Leadframe's save replaces the empty board, beside KiCad's resave, for a failure to show.
    std::fs::write(dir.join(&file), &saved).map_err(|e| e.to_string())?;

    let kicad = dir.join("kicad");
    std::fs::create_dir_all(kicad.join("config")).map_err(|e| e.to_string())?;
    let copy = kicad.join(&file);
    std::fs::write(&copy, &saved).map_err(|e| e.to_string())?;
    let upgrade = Process::new(cli)
        .args(["pcb", "upgrade", "--force"])
        .arg(&copy)
        .env("TMPDIR", &kicad)
        .env("KICAD_CONFIG_HOME", kicad.join("config"))
        .output()
        .map_err(|e| format!("running kicad-cli: {e}"))?;
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&upgrade.stdout),
        String::from_utf8_lossy(&upgrade.stderr)
    );
    if !upgrade.status.success() {
        return Err(format!("kicad-cli failed: {said}"));
    }
    let warnings: Vec<&str> = said
        .lines()
        .filter(|l| {
            let l = l.to_lowercase();
            l.contains("warning") || l.contains("error")
        })
        .collect();
    if !warnings.is_empty() {
        return Err(format!("kicad-cli warns: {warnings:?}"));
    }
    let resaved = std::fs::read_to_string(&copy).map_err(|e| e.to_string())?;
    let listed = compare_footprints(&resaved, &saved)?;
    if !listed.is_empty() {
        // KiCad's load rewrote the listed footprints; Leadframe's must rewrite them the same.
        let rewritten = lf_pcb_io::read_board(&saved)
            .map_err(|e| e.to_string())
            .and_then(|board| lf_pcb_io::save_board(&board).map_err(|e| e.to_string()))
            .map_err(|e| format!("reading and writing Leadframe's save: {e}"))?;
        if let Outcome::Fail {
            first_diff_line,
            expected,
            actual,
        } = diff(&resaved, &rewritten)
        {
            return Err(format!(
                "KiCad's load rewrites {listed:?}, and Leadframe's read and write of its save \
                 doesn't give the same, first at line {first_diff_line}\n--- KiCad\n{expected}\
                 --- Leadframe\n{actual}"
            ));
        }
    }
    Ok(listed)
}

/// Compares KiCad's resave with Leadframe's save. Everything outside the footprints must be the
/// same, and so must each footprint, unless it is listed in [`KICAD_CHANGES`]. Returns the
/// listed footprints that differ.
fn compare_footprints(kicad: &str, ours: &str) -> Result<Vec<String>, String> {
    if kicad == ours {
        return Ok(Vec::new());
    }
    let (kicad_rest, kicad_footprints) = split_footprints(kicad);
    let (our_rest, our_footprints) = split_footprints(ours);
    if kicad_footprints.len() != our_footprints.len() {
        return Err(format!(
            "KiCad's resave has {} footprints and Leadframe's save {}",
            kicad_footprints.len(),
            our_footprints.len()
        ));
    }
    if let Outcome::Fail {
        first_diff_line,
        expected,
        actual,
    } = diff(&kicad_rest, &our_rest)
    {
        return Err(format!(
            "outside the footprints, first at line {first_diff_line}\n--- KiCad\n{expected}--- Leadframe\n{actual}"
        ));
    }
    let mut listed = Vec::new();
    for ((lib_id, k), (_, o)) in kicad_footprints.iter().zip(&our_footprints) {
        if k == o {
            continue;
        }
        if KICAD_CHANGES.iter().any(|(id, _)| id == lib_id) {
            listed.push(lib_id.clone());
            continue;
        }
        let Outcome::Fail {
            first_diff_line,
            expected,
            actual,
        } = diff(k, o)
        else {
            unreachable!()
        };
        return Err(format!(
            "{lib_id} differs, first at its line {first_diff_line}\n--- KiCad\n{expected}--- Leadframe\n{actual}"
        ));
    }
    Ok(listed)
}

/// The text outside the board's footprints, with a marker where each one was, and each footprint
/// with its lib id, in file order.
fn split_footprints(text: &str) -> (String, Vec<(String, String)>) {
    let mut rest = String::new();
    let mut footprints: Vec<(String, String)> = Vec::new();
    let mut inside = false;
    for line in text.split_inclusive('\n') {
        if !inside && let Some(name) = line.strip_prefix("\t(footprint \"") {
            let lib_id = name.split('"').next().unwrap_or_default().to_string();
            footprints.push((lib_id, String::new()));
            rest.push_str("\t(footprint …)\n");
            inside = true;
        }
        if inside {
            footprints.last_mut().unwrap().1.push_str(line);
            if line == "\t)\n" {
                inside = false;
            }
        } else {
            rest.push_str(line);
        }
    }
    (rest, footprints)
}
