// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tier 2 of the corpus: boards that kicad-yaml builds from its example designs.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lf_conformance::manifest::CURRENT_FORMAT_VERSION;
use lf_conformance::{Entry, Manifest, oracle};

/// Names the directory with kicad-yaml's checkout.
const YAML_VAR: &str = "LEADFRAME_KICAD_YAML";

/// The kicad-yaml checkout: `LEADFRAME_KICAD_YAML`, else `../kicad-yaml` beside the workspace.
pub fn yaml_dir(root: &Path) -> PathBuf {
    match std::env::var_os(YAML_VAR).filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => root.join("../kicad-yaml"),
    }
}

/// The share directory of the KiCad install that `cli` belongs to: `<prefix>/share/kicad` for
/// `<prefix>/bin/kicad-cli`, and `<prefix>/share/kicad-nightly` for `kicad-cli-nightly`.
pub fn share_dir_for_cli(cli: &Path) -> Option<PathBuf> {
    let name = cli.file_name()?.to_str()?;
    let suffix = name.strip_prefix("kicad-cli")?;
    let prefix = cli.parent()?.parent()?;
    let share = prefix.join("share").join(format!("kicad{suffix}"));
    share.is_dir().then_some(share)
}

/// The `KICAD_SHARE` to give kicad-yaml: the one already set, else the oracle's.
fn kicad_share() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("KICAD_SHARE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    let cli = oracle::find_cli_from_env()?;
    // `kicad-cli` can be a symlink; the name the user gave decides the share directory.
    share_dir_for_cli(&cli).or_else(|| share_dir_for_cli(&cli.canonicalize().ok()?))
}

fn collect_boards(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = fs::read_dir(dir) else { return };
    let mut children: Vec<_> = read.filter_map(Result::ok).map(|e| e.path()).collect();
    children.sort();
    for path in children {
        if path.is_dir() {
            collect_boards(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
}

/// Builds every `examples/*/design.yaml` of kicad-yaml into `target/corpus/kicad-yaml/<example>/`
/// and writes the boards to `target/corpus/tier2.toml`. With no kicad-yaml, no `uv` or no
/// example, prints why, so tier 2 is simply absent. The list is removed first, so a run that
/// fails part-way never leaves an older one. An example that fails to build is skipped with a
/// printed line. Nothing is
/// written into the kicad-yaml directory but what `uv run` does to its own `.venv`.
pub fn build_tier2(root: &Path) -> Result<(), String> {
    let list = Manifest::tier2_path(root);
    // A run that stops early must not leave the last run's list behind.
    fs::remove_file(&list).ok();
    let skip = |why: String| {
        println!("tier 2 skipped: {why}");
        Ok(())
    };
    let yaml = yaml_dir(root);
    let examples = yaml.join("examples");
    if !examples.is_dir() {
        return skip(format!(
            "no kicad-yaml examples in {yaml:?} (set {YAML_VAR} to its checkout)"
        ));
    }
    if Command::new("uv").arg("--version").output().is_err() {
        return skip("uv is not installed".to_string());
    }
    let Some(share) = kicad_share() else {
        return skip("no KICAD_SHARE, and no kicad-cli to take it from".to_string());
    };
    let mut designs: Vec<PathBuf> = fs::read_dir(&examples)
        .map_err(|e| format!("reading {examples:?}: {e}"))?
        .filter_map(Result::ok)
        .map(|e| e.path().join("design.yaml"))
        .filter(|p| p.is_file())
        .collect();
    designs.sort();
    let out_root = root.join("target/corpus/kicad-yaml");
    let mut manifest = Manifest::default();
    for design in &designs {
        let example = design
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("bad example path {design:?}"))?;
        let dir = out_root.join(example);
        fs::remove_dir_all(&dir).ok();
        // kicad-yaml doesn't create its output directory.
        fs::create_dir_all(&dir).map_err(|e| format!("creating {dir:?}: {e}"))?;
        let out = Command::new("uv")
            .args(["run", "--frozen", "kicad-yaml", "build"])
            .arg(design)
            .arg("--output-dir")
            .arg(&dir)
            .env("KICAD_SHARE", &share)
            .current_dir(&yaml)
            .output()
            .map_err(|e| format!("running uv: {e}"))?;
        if !out.status.success() {
            println!(
                "tier 2: skipped example {example}: kicad-yaml build failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            );
            continue;
        }
        let mut boards = Vec::new();
        collect_boards(&dir, &mut boards);
        for board in boards {
            let text = fs::read_to_string(&board).map_err(|e| format!("reading {board:?}: {e}"))?;
            let tree = lf_sexpr::parse(&text).map_err(|e| format!("parsing {board:?}: {e}"))?;
            let version = crate::corpus::board_version(&tree);
            manifest.boards.push(Entry {
                path: board
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/"),
                tier: 2,
                version,
                current_format: version >= CURRENT_FORMAT_VERSION,
                source: format!("kicad-yaml/{example}"),
            });
        }
    }
    fs::create_dir_all(out_root.parent().expect("target/corpus"))
        .map_err(|e| format!("creating target/corpus: {e}"))?;
    fs::write(&list, manifest.to_toml()?).map_err(|e| format!("writing {list:?}: {e}"))?;
    println!(
        "tier 2: {} board(s) from {} kicad-yaml example(s)",
        manifest.boards.len(),
        designs.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_directory_follows_the_cli_name() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/tmp/share-test");
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("share/kicad-nightly")).unwrap();
        let nightly = root.join("bin/kicad-cli-nightly");
        assert_eq!(
            share_dir_for_cli(&nightly),
            Some(root.join("share/kicad-nightly"))
        );
        // No `share/kicad` here, so the plain name finds nothing.
        assert_eq!(share_dir_for_cli(&root.join("bin/kicad-cli")), None);
        assert_eq!(share_dir_for_cli(&root.join("bin/other")), None);
        fs::remove_dir_all(&root).ok();
    }
}
