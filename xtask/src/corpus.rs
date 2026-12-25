// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask corpus` (tiers 1 and 2) and `cargo xtask oracle`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use lf_conformance::manifest::CURRENT_FORMAT_VERSION;
use lf_conformance::project::{self, ProjectEntry, ProjectSet};
use lf_conformance::{Allowlist, Entry, Manifest, drc, oracle};
use lf_sexpr::Node;

use crate::yaml;

const SCAN_ROOTS: [(&str, &str); 2] = [
    ("vendor/kicad/demos", "kicad-demos"),
    ("vendor/kicad/qa/data/pcbnew", "kicad-qa"),
];

/// Directories holding other tools' formats, which KiCad imports rather than reads natively.
fn is_importer_dir(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["altium", "eagle", "cadstar", "pads", "fabmaster", "geda"].contains(&name.as_str())
        || name.starts_with("easyeda")
        || name.starts_with("legacy")
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut children: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("reading {dir:?}: {e}"))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    children.sort();
    for path in children {
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
    Ok(())
}

pub fn board_version(tree: &Node) -> u32 {
    tree.children()
        .iter()
        .find(|c| c.head() == Some("version"))
        .and_then(|v| match v.children().first() {
            Some(Node::Number(n)) => n.parse().ok(),
            _ => None,
        })
        .unwrap_or(0)
}

pub fn generate(root: &Path) -> Result<(), String> {
    let allow = Allowlist::load(root)?;
    let mut manifest = Manifest::default();
    let mut scanned = 0usize;
    let mut excluded: BTreeMap<&str, usize> = BTreeMap::new();
    let mut unparsed = Vec::new();
    for (dir, source) in SCAN_ROOTS {
        let mut files = Vec::new();
        collect(&root.join(dir), &mut files)?;
        for file in files {
            scanned += 1;
            let rel = file
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            let under_scan_root = file.strip_prefix(root.join(dir)).unwrap_or(&file);
            let in_importer = under_scan_root
                .components()
                .any(|c| is_importer_dir(&c.as_os_str().to_string_lossy()));
            if in_importer {
                *excluded.entry("importer directory").or_default() += 1;
                continue;
            }
            if allow.malformed.contains_key(&rel) {
                *excluded.entry("listed under [malformed]").or_default() += 1;
                continue;
            }
            let Ok(text) = fs::read_to_string(&file) else {
                *excluded.entry("not UTF-8").or_default() += 1;
                continue;
            };
            // A board our parser can't read is a parser bug unless it is listed as malformed:
            // leaving it out quietly would hide the bug from every gate.
            let tree = match lf_sexpr::parse(&text) {
                Ok(tree) => tree,
                Err(e) => {
                    unparsed.push(format!("{rel}: {e}"));
                    continue;
                }
            };
            if tree.head() != Some("kicad_pcb") {
                *excluded.entry("head is not kicad_pcb").or_default() += 1;
                continue;
            }
            let version = board_version(&tree);
            manifest.boards.push(Entry {
                path: rel,
                tier: 1,
                version,
                current_format: version >= CURRENT_FORMAT_VERSION,
                source: source.to_string(),
            });
        }
    }
    if !unparsed.is_empty() {
        return Err(format!(
            "{} board(s) don't parse and aren't listed under [malformed] in corpus/allowlist.toml:\n{}",
            unparsed.len(),
            unparsed.join("\n")
        ));
    }
    let out = root.join("corpus/manifest.toml");
    fs::write(&out, manifest.to_toml()?).map_err(|e| format!("writing {out:?}: {e}"))?;
    let projects = project_set(root, &manifest)?;
    let out = root.join(project::PROJECTS_TOML);
    fs::write(&out, projects.to_toml()?).map_err(|e| format!("writing {out:?}: {e}"))?;
    let current = manifest.current_format().count();
    println!("scanned {scanned} board(s)");
    for (reason, n) in &excluded {
        println!("excluded {n}: {reason}");
    }
    println!(
        "manifest: {} board(s), {current} current format, {} older",
        manifest.boards.len(),
        manifest.boards.len() - current
    );
    println!("projects: {}", projects.projects.len());
    yaml::build_tier2(root)
}

/// The projects the project oracle resaves: each `.kicad_pro` beside a board of the manifest,
/// then each one beside a board of the same stem under `corpus/edits`.
fn project_set(root: &Path, manifest: &Manifest) -> Result<ProjectSet, String> {
    let mut set = ProjectSet::default();
    for board in &manifest.boards {
        if let Some(stem) = board.path.strip_suffix(".kicad_pcb") {
            let path = format!("{stem}.kicad_pro");
            if root.join(&path).is_file() {
                set.projects.push(ProjectEntry { path });
            }
        }
    }
    let mut files = Vec::new();
    collect_projects(&root.join("corpus/edits"), &mut files)?;
    for file in files {
        if file.with_extension("kicad_pcb").is_file() {
            let path = file
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            set.projects.push(ProjectEntry { path });
        }
    }
    Ok(set)
}

fn collect_projects(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut children: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("reading {dir:?}: {e}"))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    children.sort();
    for path in children {
        if path.is_dir() {
            collect_projects(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "kicad_pro") {
            out.push(path);
        }
    }
    Ok(())
}

pub fn run_oracle(root: &Path) -> Result<(), String> {
    let cli = oracle::find_cli_from_env().ok_or(
        "no kicad-cli found: set LEADFRAME_KICAD_CLI, or put kicad-cli-nightly or kicad-cli on PATH",
    )?;
    let manifest = Manifest::load(root)?;
    let entries: Vec<&Entry> = manifest.current_format().collect();
    let summary = oracle::run(root, &entries, &cli)?;
    if let Some(old) = &summary.cleared {
        println!("cleared output cached from {old}, which is no longer the installed KiCad");
    }
    if drc::prune(root, &cli)? > 0 {
        println!("cleared DRC reports made by another KiCad or with other settings");
    }
    println!(
        "oracle {cli:?}: {} generated, {} already cached",
        summary.generated, summary.cached
    );
    Ok(())
}

/// The footprint library pin recorded in `corpus/oracle.toml`, as the two keys it holds.
#[derive(serde::Deserialize)]
struct RecordedFootprints {
    footprints_commit: Option<String>,
    footprints_sha256: Option<String>,
}

/// Why `corpus/oracle.toml` and `lf_library::FOOTPRINTS_PIN` disagree on the footprint library,
/// with how to bring them together; `None` when they agree.
pub fn footprints_pin_mismatch(root: &Path) -> Option<String> {
    let pin = lf_library::FOOTPRINTS_PIN;
    let path = oracle::recorded_path(root);
    let recorded = std::fs::read_to_string(&path)
        .map_err(|e| format!("reading {path:?}: {e}"))
        .and_then(|text| {
            toml::from_str::<RecordedFootprints>(&text)
                .map_err(|e| format!("parsing {path:?}: {e}"))
        });
    let recorded = match recorded {
        Ok(recorded) => recorded,
        Err(e) => return Some(e),
    };
    let fix = "Both name the kicad-footprints commit that goes with the pinned KiCad: change \
               FOOTPRINTS_PIN in crates/lf-library/src/settings.rs and `cargo xtask oracle-check \
               --record` together, as PORTING.md says.";
    for (key, recorded, pinned) in [
        ("footprints_commit", recorded.footprints_commit, pin.commit),
        ("footprints_sha256", recorded.footprints_sha256, pin.sha256),
    ] {
        match recorded {
            Some(recorded) if recorded == pinned => {}
            Some(recorded) => {
                return Some(format!(
                    "{key} in corpus/oracle.toml is {recorded}, but FOOTPRINTS_PIN has {pinned}. {fix}"
                ));
            }
            None => {
                return Some(format!(
                    "corpus/oracle.toml has no {key}; FOOTPRINTS_PIN has {pinned}. {fix}"
                ));
            }
        }
    }
    None
}

/// Checks the installed oracle package is the one the corpus baselines were made with, and that
/// the footprint library pin recorded with it is the one the code has, or with `--record`,
/// records the installed package and the code's pin.
pub fn check_oracle(root: &Path, record: bool) -> Result<(), String> {
    if !record && let Some(why) = footprints_pin_mismatch(root) {
        return Err(why);
    }
    let installed = oracle::installed_package()?;
    if record {
        let pin = lf_library::FOOTPRINTS_PIN;
        let path = oracle::recorded_path(root);
        let text = format!(
            "{}footprints_commit = \"{}\"\nfootprints_sha256 = \"{}\"\n",
            oracle::record_text(&installed),
            pin.commit,
            pin.sha256
        );
        std::fs::write(&path, text).map_err(|e| format!("writing {path:?}: {e}"))?;
        println!("recorded {installed} in {path:?}");
        return Ok(());
    }
    let recorded = oracle::recorded_package(root)?;
    match oracle::package_mismatch(&recorded, &installed) {
        Some(why) => Err(why),
        None => {
            println!("oracle {installed} matches the baselines");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf_conformance::scratch::scratch_dir;

    fn root_with(oracle_toml: &str) -> lf_conformance::scratch::Scratch {
        let root = scratch_dir("oracle-check");
        std::fs::create_dir_all(root.join("corpus")).unwrap();
        std::fs::write(root.join("corpus/oracle.toml"), oracle_toml).unwrap();
        root
    }

    fn record(commit: &str, sha256: &str) -> String {
        format!(
            "package = \"kicad-nightly-x\"\nfootprints_commit = \"{commit}\"\nfootprints_sha256 = \"{sha256}\"\n"
        )
    }

    #[test]
    fn oracle_check_refuses_a_mismatched_footprints_pin() {
        let pin = lf_library::FOOTPRINTS_PIN;
        let root = root_with(&record("0000000", pin.sha256));
        let why = check_oracle(&root, false).unwrap_err();
        assert!(why.contains("footprints_commit"), "{why}");
        assert!(why.contains("0000000") && why.contains(pin.commit), "{why}");

        let root = root_with(&record(pin.commit, "ffff"));
        let why = check_oracle(&root, false).unwrap_err();
        assert!(why.contains("footprints_sha256"), "{why}");
    }

    #[test]
    fn a_missing_footprints_pin_is_refused() {
        let root = root_with("package = \"kicad-nightly-x\"\n");
        let why = check_oracle(&root, false).unwrap_err();
        assert!(why.contains("footprints_commit"), "{why}");
    }

    #[test]
    fn the_committed_footprints_pin_matches_the_code() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert_eq!(footprints_pin_mismatch(root), None);
    }
}
