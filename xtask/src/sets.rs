// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sets of boards the checks against KiCad run on.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use lf_conformance::Manifest;

/// Which boards to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Set {
    /// The check's list for CI.
    Ci,
    Tier1,
    Tier2,
    /// Tiers 1 and 2.
    All,
    /// One board, by its path.
    Board(String),
}

/// The arguments: `[--set ci|tier1|tier2|all] [--board <path>]`.
pub fn parse_args(args: &[String]) -> Result<Set, String> {
    let mut set = Set::Ci;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--set" => {
                set = match it.next().map(String::as_str) {
                    Some("ci") => Set::Ci,
                    Some("tier1") => Set::Tier1,
                    Some("tier2") => Set::Tier2,
                    Some("all") => Set::All,
                    other => {
                        return Err(format!(
                            "--set takes ci, tier1, tier2 or all, not {other:?}"
                        ));
                    }
                }
            }
            "--board" => {
                let path = it.next().ok_or("--board takes a board's path")?;
                set = Set::Board(path.clone());
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(set)
}

/// The boards a set holds, as paths from the workspace root. `ci` is the list of the CI set.
pub fn boards(root: &Path, set: &Set, ci: &str) -> Result<Vec<String>, String> {
    let tier = |n: u8| -> Result<Vec<String>, String> {
        let manifest = match n {
            1 => Manifest::load(root)?,
            _ => Manifest::load_tier2(root)?,
        };
        Ok(manifest
            .boards
            .into_iter()
            .filter(|b| b.tier == n)
            .map(|b| b.path)
            .collect())
    };
    Ok(match set {
        Set::Ci => ci_set(root, ci)?,
        Set::Tier1 => tier(1)?,
        Set::Tier2 => tier(2)?,
        Set::All => {
            let mut all = tier(1)?;
            all.extend(tier(2)?);
            all
        }
        Set::Board(path) => vec![path.clone()],
    })
}

/// Where `cargo xtask corpus` builds the tier-2 boards, as a prefix of their paths.
const TIER2_DIR: &str = "target/corpus/";

/// The allowlist entries, as `(table, board)`, for a board that no set names. Entries for a
/// board outside the set being checked are otherwise left alone: each check finds the
/// stale ones of the boards it checks. Without the tier-2 list (kicad-yaml not built here)
/// a tier-2 board can't be told from one that was dropped, so it passes.
fn unknown_boards<'a>(
    listed: impl IntoIterator<Item = (&'a str, &'a str)>,
    known: &BTreeSet<String>,
    tier2_built: bool,
) -> Vec<String> {
    listed
        .into_iter()
        .filter(|(_, board)| !known.contains(*board))
        .filter(|(_, board)| tier2_built || !board.starts_with(TIER2_DIR))
        .map(|(table, board)| format!("{board}: [{table}] lists a board no set holds"))
        .collect()
}

/// The allowlist entries, as `(table, board)`, for a board that neither the corpus nor the CI set
/// `ci` holds: see [`unknown_boards`].
pub fn stale_boards<'a>(
    root: &Path,
    ci: &str,
    listed: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Vec<String>, String> {
    let mut known: BTreeSet<String> = boards(root, &Set::All, ci)?.into_iter().collect();
    known.extend(ci_set(root, ci)?);
    let tier2_built = Manifest::tier2_path(root).exists();
    Ok(unknown_boards(listed, &known, tier2_built))
}

/// A check's list of boards for CI, with what else the check keeps there.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CiSet {
    boards: Vec<String>,
    #[serde(default)]
    ties: Ties,
}

/// The nets on which a board passes only as a tie, by board and then by net, each with why.
pub type Ties = BTreeMap<String, BTreeMap<String, String>>;

/// The boards in the list `file`, a path from the workspace root.
pub fn ci_set(root: &Path, file: &str) -> Result<Vec<String>, String> {
    Ok(read_ci_set(root, file)?.boards)
}

/// The ties in the list `file`.
pub fn ties(root: &Path, file: &str) -> Result<Ties, String> {
    Ok(read_ci_set(root, file)?.ties)
}

fn read_ci_set(root: &Path, file: &str) -> Result<CiSet, String> {
    let path = root.join(file);
    let text = fs::read_to_string(&path).map_err(|e| format!("reading {path:?}: {e}"))?;
    toml::from_str(&text).map_err(|e| format!("parsing {path:?}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry for a board outside the set checked is left alone, even a tier-2 board that
    /// isn't built here; one for a board no set names fails.
    #[test]
    fn only_entries_for_boards_no_set_names_are_stale() {
        let tier2 = "target/corpus/kicad-yaml/neopixel_grid/neopixel_grid.kicad_pcb";
        let tier1 = "vendor/kicad/demos/flat_hierarchy/flat_hierarchy.kicad_pcb";
        let gone = "vendor/kicad/demos/gone/gone.kicad_pcb";
        // `--set ci` on a machine without kicad-yaml: the corpus is tier 1 and render.toml.
        let known: BTreeSet<String> = [tier1.to_string()].into();
        assert!(unknown_boards([("render_gaps", tier2)], &known, false).is_empty());
        assert!(unknown_boards([("render_gaps", tier1)], &known, false).is_empty());
        assert_eq!(
            unknown_boards([("render_exceptions", gone)], &known, false),
            [format!(
                "{gone}: [render_exceptions] lists a board no set holds"
            )]
        );
        // With the tier-2 list built, a tier-2 board it doesn't hold is stale too.
        assert_eq!(unknown_boards([("font_cap", tier2)], &known, true).len(), 1);
    }

    #[test]
    fn args_pick_a_set() {
        let args = |a: &[&str]| parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(args(&[]).unwrap(), Set::Ci);
        assert_eq!(args(&["--set", "all"]).unwrap(), Set::All);
        assert_eq!(
            args(&["--board", "a.kicad_pcb"]).unwrap(),
            Set::Board("a.kicad_pcb".into())
        );
        assert!(args(&["--set", "every"]).is_err());
    }
}
