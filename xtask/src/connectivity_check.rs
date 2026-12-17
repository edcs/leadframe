// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask connectivity-check`: the missing connections and dangling ends Leadframe finds on
//! each board, against `kicad-cli pcb drc`'s report on it.
//!
//! - [`drc`] has the rules: what must be the same, what passes as a tie, and what is still
//!   compared where KiCad stopped at a limit.
//! - Both sides work from the board alone. KiCad checks a copy with settings of the check's own.
//! - `corpus/allowlist.toml`'s `[connectivity_exceptions]` lists the nets allowed to differ, by
//!   board, each with why. One that isn't needed fails, so the list stays honest.
//! - `corpus/connectivity.toml`'s `[ties]` lists the nets that pass only as ties in the same way. A
//!   tie it doesn't list fails, and so does a listed one that is a tie no longer.
//! - The boards that pass only as ties, or only as far as a full report goes, are printed.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use lf_conformance::drc::{self, Comparison, Judged};
use lf_conformance::{Allowlist, Manifest, oracle};
use lf_connectivity::Connectivity;

use crate::sets::{Set, Ties, boards, parse_args, stale_boards, ties};

/// The list of the CI set, and of the ties.
const CI_SET: &str = "corpus/connectivity.toml";

/// How many boards are checked at once, each with a kicad-cli of its own.
const WORKERS: usize = 4;

/// What became of one board.
enum Outcome {
    Compared {
        comparison: Comparison,
        judged: Judged,
        full: bool,
    },
    /// The reader refuses it, as `[malformed]` says.
    Refused,
    /// There is no kicad-cli to ask.
    NoOracle,
    Failed(String),
}

/// What a run found. Each board compared counts once: as failed, excepted, full, tied or the same,
/// whichever comes first.
#[derive(Debug, Default)]
struct Tally {
    compared: usize,
    same: usize,
    tied: usize,
    full: usize,
    excepted: usize,
    /// The boards that differ, or couldn't be compared.
    failed: usize,
    no_oracle: usize,
    refused: Vec<String>,
    /// For each board with a net that passes only as a tie, the board and its nets.
    ties: Vec<String>,
    /// The boards on which KiCad stopped at a limit.
    full_boards: Vec<String>,
    failures: Vec<String>,
}

impl Tally {
    fn add(&mut self, rel: &str, outcome: Outcome) {
        let (comparison, judged, full) = match outcome {
            Outcome::Compared {
                comparison,
                judged,
                full,
            } => (comparison, judged, full),
            Outcome::Refused => return self.refused.push(rel.to_string()),
            Outcome::NoOracle => {
                self.no_oracle += 1;
                return;
            }
            Outcome::Failed(why) => {
                self.failed += 1;
                return self.failures.push(format!("{rel}: {why}"));
            }
        };
        self.compared += 1;
        if !comparison.tied.is_empty() {
            let nets = comparison.tied.join(", ");
            self.ties.push(format!("{rel}: {nets}"));
        }
        if full {
            self.full_boards.push(rel.to_string());
        }
        let count = if !judged.failures.is_empty() {
            &mut self.failed
        } else if judged.excepted > 0 {
            &mut self.excepted
        } else if full {
            &mut self.full
        } else if !comparison.tied.is_empty() {
            &mut self.tied
        } else {
            &mut self.same
        };
        *count += 1;
        let failures = judged.failures.iter().map(|why| format!("{rel}: {why}"));
        self.failures.extend(failures);
    }

    fn print(&self) {
        println!(
            "connectivity-check: {} board(s) compared: {} the same, {} tied, {} at a limit, {} \
             excepted; {} failed; {} skipped",
            self.compared,
            self.same,
            self.tied,
            self.full,
            self.excepted,
            self.failed,
            self.refused.len() + self.no_oracle
        );
        for (boards, what) in [
            (&self.ties, "passes only as a tie on"),
            (&self.full_boards, "KiCad stopped at a limit"),
            (&self.refused, "skipped, as [malformed] lists it"),
        ] {
            for board in boards {
                println!("connectivity-check: {what}: {board}");
            }
        }
    }

    /// Whether the run passes, or why not. With `require` set, a board KiCad wasn't asked about
    /// fails.
    fn result(&self, require: bool) -> Result<(), String> {
        if !self.failures.is_empty() {
            let (count, failures) = (self.failures.len(), self.failures.join("\n"));
            return Err(format!("{count} failure(s):\n{failures}"));
        }
        if self.compared == 0 && self.no_oracle == 0 {
            return Err("no board was compared".to_string());
        }
        oracle::check_skips(self.no_oracle, require)
    }
}

pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let set = parse_args(args)?;
    let allow = Allowlist::load(root)?;
    if matches!(set, Set::Tier2 | Set::All) && !Manifest::tier2_path(root).exists() {
        println!("connectivity-check: tier 2 isn't built; `cargo xtask corpus` builds it");
    }
    let cli = oracle::find_cli_from_env();
    let ties = ties(root, CI_SET)?;
    let boards = boards(root, &set, CI_SET)?;
    let mut tally = check(root, &boards, &allow, &ties, cli.as_deref());
    let excepted = allow.connectivity_exceptions.keys();
    let excepted = excepted.map(|board| ("connectivity_exceptions", board.as_str()));
    let listed = excepted.chain(ties.keys().map(|board| ("ties", board.as_str())));
    tally.failures.extend(stale_boards(root, CI_SET, listed)?);
    tally.print();
    tally.result(oracle::require_oracle_from_env())
}

/// Checks the boards, [`WORKERS`] at a time.
fn check(
    root: &Path,
    boards: &[String],
    allow: &Allowlist,
    ties: &Ties,
    cli: Option<&Path>,
) -> Tally {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, Outcome)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(boards.len()) {
            scope.spawn(|| {
                while let Some((i, rel)) = {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    boards.get(i).map(|rel| (i, rel))
                } {
                    let outcome =
                        check_board(root, rel, allow, ties, cli).unwrap_or_else(Outcome::Failed);
                    done.lock().expect("no worker panicked").push((i, outcome));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no worker panicked");
    done.sort_by_key(|(i, _)| *i);
    let mut tally = Tally::default();
    for (i, outcome) in done {
        tally.add(&boards[i], outcome);
    }
    tally
}

fn check_board(
    root: &Path,
    rel: &str,
    allow: &Allowlist,
    ties: &Ties,
    cli: Option<&Path>,
) -> Result<Outcome, String> {
    let path = root.join(rel);
    let bytes = fs::read(&path).map_err(|e| format!("reading it: {e}"))?;
    let board = String::from_utf8(bytes)
        .map_err(|e| e.to_string())
        .and_then(|text| lf_pcb_io::read_board(&text).map_err(|e| e.to_string()));
    let mut board = match board {
        Ok(board) => board,
        Err(_) if allow.malformed.contains_key(rel) => return Ok(Outcome::Refused),
        Err(e) => return Err(format!("reading it: {e}")),
    };
    let Some(cli) = cli else {
        return Ok(Outcome::NoOracle);
    };
    let report = drc::drc_report(root, &path, cli)?;
    let (connectivity, _) = Connectivity::load(&mut board);
    let comparison = drc::compare_by_net(&board, &connectivity, &report);
    let mut judged = comparison.judge(&board, allow.connectivity_exceptions.get(rel));
    judged
        .failures
        .extend(wrong_ties(&comparison.tied, ties.get(rel)));
    Ok(Outcome::Compared {
        comparison,
        judged,
        full: report.is_full(),
    })
}

/// The ties of a board that aren't listed, and the listed ones that aren't ties or give no reason.
fn wrong_ties(tied: &[String], listed: Option<&BTreeMap<String, String>>) -> Vec<String> {
    let is_listed = |net: &String| listed.is_some_and(|l| l.contains_key(net));
    let unlisted = tied.iter().filter(|net| !is_listed(net)).map(|net| {
        format!("net {net:?}: passes only as a tie, which [ties] in {CI_SET} doesn't list")
    });
    let wrong = listed.into_iter().flatten().filter_map(|(net, why)| {
        let fault = if !tied.contains(net) {
            "is no longer a tie, so it should go"
        } else if why.trim().is_empty() {
            "gives no reason"
        } else {
            return None;
        };
        Some(format!("net {net:?}: its [ties] entry in {CI_SET} {fault}"))
    });
    unlisted.chain(wrong).collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use lf_conformance::scratch::{Scratch, scratch_dir};
    use lf_conformance::workspace_root;

    use super::*;

    /// A root with two pads on one net in `two.kicad_pcb`, and text no reader takes in
    /// `bad.kicad_pcb`.
    fn root(name: &str) -> Scratch {
        let root = scratch_dir(name);
        let pad = |n: u32| {
            format!(
                "(footprint \"lib:part\" (layer \"F.Cu\") (at 0 0)
                   (uuid \"00000000-0000-4000-8000-00000000001{n}\")
                   (pad \"1\" smd rect (at {n} 0) (size 0.5 0.5) (layers \"F.Cu\") (net \"A\")
                     (uuid \"00000000-0000-4000-8000-00000000000{n}\")))"
            )
        };
        let two = format!(
            "(kicad_pcb (version 20260206) (generator \"pcbnew\")
               (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)) {} {})",
            pad(1),
            pad(3)
        );
        fs::write(root.join("two.kicad_pcb"), two).unwrap();
        fs::write(root.join("bad.kicad_pcb"), "(kicad_pcb").unwrap();
        root
    }

    /// A kicad-cli that reports the line between the pads `from` and `to`.
    fn cli(root: &Path, from: u32, to: u32) -> PathBuf {
        cli_of(root, &[[from, to].map(|n| (n, n, 0))])
    }

    /// A kicad-cli that reports lines between pads, each given by its number and place.
    fn cli_of(root: &Path, lines: &[[(u32, u32, u32); 2]]) -> PathBuf {
        let pos = |x: u32, y: u32| format!("\"pos\": {{\"x\": {x}.0, \"y\": {y}.0}}");
        let item = |(n, x, y): (u32, u32, u32)| {
            format!(
                "{{\"description\": \"Pad 1 [A] of R1 on F.Cu\", {}, \"uuid\": \
                 \"00000000-0000-4000-8000-00000000000{n}\"}}",
                pos(x, y)
            )
        };
        let shown: Vec<String> = lines
            .iter()
            .map(|[a, b]| {
                let (start, a, b) = (pos(a.1, a.2), item(*a), item(*b));
                format!("{{\"type\": \"unconnected_items\", {start}, \"items\": [{a}, {b}]}}")
            })
            .collect();
        let report = format!(
            "{{\"coordinate_units\": \"mm\", \"ignored_checks\": [], \"violations\": [], \
             \"unconnected_items\": [{}]}}",
            shown.join(",")
        );
        let name: Vec<String> = lines
            .iter()
            .map(|[a, b]| format!("{}-{}", a.0, b.0))
            .collect();
        let name = name.join("-");
        let dir = root.join(format!("cli-{name}"));
        fs::create_dir_all(&dir).unwrap();
        let script = "crates/lf-conformance/tests/fixtures/fake-kicad-drc.sh";
        let cli = dir.join("kicad-cli");
        std::os::unix::fs::symlink(workspace_root().join(script), &cli).unwrap();
        fs::write(dir.join("version"), format!("Version: {name}")).unwrap();
        fs::write(dir.join("status"), "0").unwrap();
        fs::write(dir.join("report.json"), report).unwrap();
        cli
    }

    fn checked(root: &Path, boards: &[&str], allow: &Allowlist, cli: Option<&Path>) -> Tally {
        checked_with(root, boards, allow, &Ties::default(), cli)
    }

    fn checked_with(
        root: &Path,
        boards: &[&str],
        allow: &Allowlist,
        ties: &Ties,
        cli: Option<&Path>,
    ) -> Tally {
        let boards: Vec<String> = boards.iter().map(|b| b.to_string()).collect();
        check(root, &boards, allow, ties, cli)
    }

    #[track_caller]
    fn fails(tally: &Tally, why: &str) {
        let error = tally.result(false).unwrap_err();
        assert!(error.contains(why), "{error}");
    }

    #[test]
    fn a_board_that_matches_passes() {
        let root = root("connectivity-same");
        let cli = cli(&root, 1, 3);
        let tally = checked(&root, &["two.kicad_pcb"], &Allowlist::default(), Some(&cli));
        assert_eq!(tally.result(true), Ok(()));
        assert_eq!((tally.compared, tally.same), (1, 1));
    }

    #[test]
    fn a_board_that_differs_fails_unless_its_net_is_listed() {
        let root = root("connectivity-differs");
        let cli = cli(&root, 1, 1);
        let mut allow = Allowlist::default();
        let tally = checked(&root, &["two.kicad_pcb"], &allow, Some(&cli));
        fails(&tally, "two.kicad_pcb: net \"A\"");
        assert_eq!((tally.compared, tally.failed), (1, 1));
        let why = [("A".to_string(), "why".to_string())].into();
        let of = "two.kicad_pcb".to_string();
        allow.connectivity_exceptions.insert(of, why);
        let tally = checked(&root, &["two.kicad_pcb"], &allow, Some(&cli));
        assert_eq!(tally.result(true), Ok(()));
        assert_eq!((tally.compared, tally.excepted), (1, 1));
    }

    #[test]
    fn a_tie_must_be_listed_and_a_listed_tie_must_be_one() {
        let root = root("connectivity-ties");
        // The third pad is as far from the first as from the second.
        let pads = [(1, 0, 0), (2, 4, 0), (3, 2, 5)];
        let pad = |(n, x, y): (u32, u32, u32)| {
            format!(
                "(footprint \"lib:part\" (layer \"F.Cu\") (at 0 0)
                   (uuid \"00000000-0000-4000-8000-00000000001{n}\")
                   (pad \"1\" smd rect (at {x} {y}) (size 0.5 0.5) (layers \"F.Cu\") (net \"A\")
                     (uuid \"00000000-0000-4000-8000-00000000000{n}\")))"
            )
        };
        let tie = format!(
            "(kicad_pcb (version 20260206) (generator \"pcbnew\")
               (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)) {})",
            pads.map(pad).join(" ")
        );
        fs::write(root.join("tie.kicad_pcb"), tie).unwrap();
        let [a, b, c] = pads;
        let clis = [[[a, b], [a, c]], [[a, b], [b, c]]].map(|lines| cli_of(&root, &lines));
        let tallies = |why: Option<&str>| {
            let mut ties = Ties::default();
            if let Some(why) = why {
                let nets = [("A".to_string(), why.to_string())].into();
                ties.insert("tie.kicad_pcb".to_string(), nets);
            }
            let check = |cli: &PathBuf| {
                let allow = Allowlist::default();
                checked_with(&root, &["tie.kicad_pcb"], &allow, &ties, Some(cli))
            };
            // Leadframe draws one of the two.
            let mut tallies = clis.each_ref().map(check);
            tallies.sort_by_key(|t| t.ties.len());
            assert_eq!(tallies.each_ref().map(|t| t.ties.len()), [0, 1]);
            tallies
        };
        let [same, tied] = tallies(None);
        assert_eq!(same.result(true), Ok(()));
        fails(&tied, "doesn't list");
        assert_eq!(tied.failed, 1);
        let [same, tied] = tallies(Some("why"));
        fails(&same, "no longer a tie");
        assert_eq!(tied.result(true), Ok(()));
        assert_eq!((tied.compared, tied.tied), (1, 1));
        fails(&tallies(Some(" "))[1], "no reason");
    }

    #[test]
    fn a_missing_board_fails() {
        let root = root("connectivity-missing");
        let cli = cli(&root, 1, 3);
        let boards = ["two.kicad_pcb", "gone.kicad_pcb"];
        for cli in [Some(&*cli), None] {
            let tally = checked(&root, &boards, &Allowlist::default(), cli);
            fails(&tally, "gone.kicad_pcb: reading it");
        }
    }

    #[test]
    fn a_board_the_reader_refuses_fails_unless_it_is_listed() {
        let root = root("connectivity-refused");
        let cli = cli(&root, 1, 3);
        let boards = ["two.kicad_pcb", "bad.kicad_pcb"];
        let mut allow = Allowlist::default();
        fails(
            &checked(&root, &boards, &allow, Some(&cli)),
            "bad.kicad_pcb: reading it",
        );
        let of = "bad.kicad_pcb".to_string();
        allow.malformed.insert(of, "cut short".to_string());
        let tally = checked(&root, &boards, &allow, Some(&cli));
        assert_eq!(tally.result(true), Ok(()));
        assert_eq!((tally.compared, tally.refused.len()), (1, 1));
        // A listed board alone compares nothing.
        let tally = checked(&root, &boards[1..], &allow, Some(&cli));
        fails(&tally, "no board was compared");
    }

    #[test]
    fn a_kicad_that_gives_no_report_fails() {
        let root = root("connectivity-no-report");
        let cli = cli(&root, 1, 3);
        fs::remove_file(cli.with_file_name("report.json")).unwrap();
        let tally = checked(&root, &["two.kicad_pcb"], &Allowlist::default(), Some(&cli));
        fails(&tally, "no report");
    }

    #[test]
    fn nothing_compared_is_a_skip_only_without_kicad() {
        let root = root("connectivity-nothing");
        fails(
            &checked(&root, &[], &Allowlist::default(), None),
            "no board",
        );
        let tally = checked(&root, &["two.kicad_pcb"], &Allowlist::default(), None);
        assert_eq!(tally.no_oracle, 1);
        assert_eq!(tally.result(false), Ok(()));
        assert!(tally.result(true).unwrap_err().contains("1 board(s)"));
    }

    #[test]
    fn the_ci_set_holds_the_render_checks_and_only_boards_of_the_corpus() {
        let root = workspace_root();
        let ci = boards(&root, &Set::Ci, CI_SET).unwrap();
        let tier1 = boards(&root, &Set::Tier1, CI_SET).unwrap();
        let unknown: Vec<&String> = ci.iter().filter(|b| !tier1.contains(b)).collect();
        assert_eq!(unknown, [] as [&String; 0]);
        let render = boards(&root, &Set::Ci, "corpus/render.toml").unwrap();
        let missing: Vec<&String> = render.iter().filter(|b| !ci.contains(b)).collect();
        assert_eq!(missing, [] as [&String; 0]);
    }
}
