// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask corpus` (tiers 1 and 2) and `cargo xtask oracle`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use lf_conformance::manifest::CURRENT_FORMAT_VERSION;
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
    yaml::build_tier2(root)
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

/// Checks the installed oracle package is the one the corpus baselines were made with, or with
/// `--record`, records the installed one.
pub fn check_oracle(root: &Path, record: bool) -> Result<(), String> {
    let installed = oracle::installed_package()?;
    if record {
        let path = oracle::recorded_path(root);
        std::fs::write(&path, oracle::record_text(&installed))
            .map_err(|e| format!("writing {path:?}: {e}"))?;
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
