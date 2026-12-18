// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Byte-for-byte comparison of a writer's output against the oracle's.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::manifest::{Allowlist, Entry};
use crate::oracle;

const CONTEXT: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    /// A failure listed in `allowlist.toml`; holds the issue URL or reason.
    Allowlisted(String),
    /// `first_diff_line` is 1-based. `expected` and `actual` hold the differing line with
    /// three lines of context on each side.
    Fail {
        first_diff_line: usize,
        expected: String,
        actual: String,
    },
}

/// The raw writer: parse, then write in KiCad's file layout.
pub fn raw_writer(text: &str) -> Result<String, String> {
    lf_sexpr::parse(text)
        .map(|n| lf_sexpr::to_kicad_text(&n))
        .map_err(|e| e.to_string())
}

fn window(lines: &[&str], at: usize) -> String {
    let start = at.saturating_sub(CONTEXT);
    let end = (at + CONTEXT + 1).min(lines.len());
    (start..end)
        .map(|i| format!("{:>6}| {}\n", i + 1, lines[i]))
        .collect()
}

/// Compares two texts byte for byte: a pass, or the first differing line with its context.
pub fn diff(expected: &str, actual: &str) -> Outcome {
    if expected == actual {
        return Outcome::Pass;
    }
    let exp: Vec<&str> = expected.split('\n').collect();
    let act: Vec<&str> = actual.split('\n').collect();
    let at = (0..exp.len().max(act.len()))
        .find(|&i| exp.get(i) != act.get(i))
        .unwrap_or(0);
    Outcome::Fail {
        first_diff_line: at + 1,
        expected: window(&exp, at),
        actual: window(&act, at),
    }
}

/// The allowlist under `root`, read once per process for each root. A file that can't be read or
/// parsed is an error carrying the message, never an empty list that excuses nothing.
fn allowlist(root: &Path) -> Result<Arc<Allowlist>, String> {
    type Loaded = Result<Arc<Allowlist>, String>;
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Loaded>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache
        .entry(root.to_path_buf())
        .or_insert_with(|| Allowlist::load(root).map(Arc::new))
        .clone()
}

/// Failures excused for the oracle comparison: known failures only.
fn known_failure(list: &Allowlist, entry: &Entry) -> Option<String> {
    list.known_failures.get(&entry.path).cloned()
}

/// Failures excused for the self round-trip: known failures and hand-formatted boards.
fn excused_self_roundtrip(list: &Allowlist, entry: &Entry) -> Option<String> {
    list.known_failures
        .get(&entry.path)
        .or_else(|| list.non_canonical.get(&entry.path))
        .cloned()
}

fn missing(what: String) -> Outcome {
    Outcome::Fail {
        first_diff_line: 0,
        expected: what,
        actual: String::new(),
    }
}

fn resolve(outcome: Outcome, excuse: Option<String>) -> Outcome {
    match outcome {
        Outcome::Fail { .. } => match excuse {
            Some(why) => Outcome::Allowlisted(why),
            None => outcome,
        },
        other => other,
    }
}

/// Checks a board against the oracle's output for it: the writer must reproduce the oracle's
/// file from itself, and from the input file.
pub fn check_board(entry: &Entry, writer: &dyn Fn(&str) -> Result<String, String>) -> Outcome {
    check_board_in(&crate::manifest::workspace_root(), entry, writer)
}

/// [`check_board`] against an explicit workspace root.
pub fn check_board_in(
    root: &Path,
    entry: &Entry,
    writer: &dyn Fn(&str) -> Result<String, String>,
) -> Outcome {
    let list = match allowlist(root) {
        Ok(list) => list,
        Err(e) => return missing(e),
    };
    let input = match fs::read_to_string(root.join(&entry.path)) {
        Ok(t) => t,
        Err(e) => return missing(format!("reading {}: {e}", entry.path)),
    };
    let expected = match oracle::expected_text(root, input.as_bytes()) {
        Ok(Some(t)) => t,
        Ok(None) => return missing(format!("no oracle output for {}", entry.path)),
        Err(e) => return missing(e),
    };
    let outcome = [expected.as_str(), input.as_str()]
        .iter()
        .map(|source| match writer(source) {
            Ok(actual) => diff(&expected, &actual),
            Err(e) => missing(format!("writer failed: {e}")),
        })
        .find(|o| *o != Outcome::Pass)
        .unwrap_or(Outcome::Pass);
    resolve(outcome, known_failure(&list, entry))
}

/// The oracle's output for this board must survive a raw parse and write byte for byte.
pub fn check_oracle_idempotent(entry: &Entry) -> Outcome {
    check_oracle_idempotent_in(&crate::manifest::workspace_root(), entry)
}

/// [`check_oracle_idempotent`] against an explicit workspace root.
pub fn check_oracle_idempotent_in(root: &Path, entry: &Entry) -> Outcome {
    check_oracle_idempotent_with_in(root, entry, &raw_writer)
}

/// The writer must reproduce the oracle's output for this board from that output, byte for
/// byte. Only KiCad 11's canonical text is involved, so no format upgrade is asked of the writer.
pub fn check_oracle_idempotent_with(
    entry: &Entry,
    writer: &dyn Fn(&str) -> Result<String, String>,
) -> Outcome {
    check_oracle_idempotent_with_in(&crate::manifest::workspace_root(), entry, writer)
}

/// [`check_oracle_idempotent_with`] against an explicit workspace root.
pub fn check_oracle_idempotent_with_in(
    root: &Path,
    entry: &Entry,
    writer: &dyn Fn(&str) -> Result<String, String>,
) -> Outcome {
    let list = match allowlist(root) {
        Ok(list) => list,
        Err(e) => return missing(e),
    };
    let input = match fs::read(root.join(&entry.path)) {
        Ok(t) => t,
        Err(e) => return missing(format!("reading {}: {e}", entry.path)),
    };
    let expected = match oracle::expected_text(root, &input) {
        Ok(Some(t)) => t,
        Ok(None) => return missing(format!("no oracle output for {}", entry.path)),
        Err(e) => return missing(e),
    };
    let outcome = match writer(&expected) {
        Ok(actual) => diff(&expected, &actual),
        Err(e) => missing(format!("writer failed: {e}")),
    };
    resolve(outcome, known_failure(&list, entry))
}

/// The oracle-free gate: the writer must reproduce the board's own bytes.
pub fn check_self_roundtrip(
    entry: &Entry,
    writer: &dyn Fn(&str) -> Result<String, String>,
) -> Outcome {
    let root = crate::manifest::workspace_root();
    let list = match allowlist(&root) {
        Ok(list) => list,
        Err(e) => return missing(e),
    };
    let input = match fs::read_to_string(root.join(&entry.path)) {
        Ok(t) => t,
        Err(e) => return missing(format!("reading {}: {e}", entry.path)),
    };
    let outcome = match writer(&input) {
        Ok(actual) => diff(&input, &actual),
        Err(e) => missing(format!("writer failed: {e}")),
    };
    resolve(outcome, excused_self_roundtrip(&list, entry))
}

/// The heads from the board down to the line at `line` (1-based) of KiCad-formatted text, such as
/// `kicad_pcb > footprint > point > at`. On a line that only closes an item, the path stops at
/// that item's parent.
pub fn head_path(text: &str, line: usize) -> String {
    let mut stack: Vec<&str> = Vec::new();
    let mut last = None;
    for l in text.lines().take(line) {
        let depth = l.chars().take_while(|c| *c == '\t').count();
        let rest = &l[depth..];
        last = Some((depth, rest));
        if let Some(open) = rest.strip_prefix('(') {
            let end = open
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(open.len());
            stack.truncate(depth);
            stack.push(&open[..end]);
        }
    }
    if let Some((depth, rest)) = last
        && rest.starts_with(')')
    {
        stack.truncate(depth);
    }
    stack.join(" > ")
}

/// True when line `line` (1-based) of `expected` is a `(uuid "...")` whose value the board
/// `input` doesn't contain: KiCad made it up on load, so no writer can match it byte for byte.
pub fn is_invented_uuid(expected: &str, line: usize, input: &str) -> bool {
    expected
        .lines()
        .nth(line.saturating_sub(1))
        .and_then(|l| l.trim().strip_prefix("(uuid \""))
        .and_then(|l| l.strip_suffix("\")"))
        .is_some_and(|id| !input.contains(id))
}

/// A failure report: the board, the first differing line and the context around it.
pub fn format_failure(entry: &Entry, outcome: &Outcome) -> String {
    match outcome {
        Outcome::Fail {
            first_diff_line,
            expected,
            actual,
        } => format!(
            "{}: first difference at line {first_diff_line}\n--- expected\n{expected}--- actual\n{actual}",
            entry.path
        ),
        other => format!("{}: {other:?}", entry.path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::scratch_dir;

    #[test]
    fn a_malformed_allowlist_fails_the_check() {
        let root = scratch_dir("malformed-allowlist");
        let root = root.path();
        fs::create_dir_all(root.join("corpus")).unwrap();
        let input = "(kicad_pcb (version 20261031))\n";
        fs::write(root.join("b.kicad_pcb"), input).unwrap();
        fs::write(
            root.join("corpus/allowlist.toml"),
            "[known_failures\nb = \n",
        )
        .unwrap();
        let stored = oracle::expected_path(root, input.as_bytes());
        fs::create_dir_all(stored.parent().unwrap()).unwrap();
        fs::write(&stored, "(kicad_pcb\n\t(version 20261031)\n)\n").unwrap();
        let entry = Entry {
            path: "b.kicad_pcb".into(),
            tier: 1,
            version: 20261031,
            current_format: true,
            source: "test".into(),
        };
        // The writer matches the oracle, so only the allowlist can make this fail.
        match check_board_in(root, &entry, &raw_writer) {
            Outcome::Fail { expected, .. } => {
                assert!(expected.contains("parsing"), "{expected}");
                assert!(expected.contains("allowlist.toml"), "{expected}");
            }
            other => panic!("expected a failure, got {other:?}"),
        }
        assert!(matches!(
            check_oracle_idempotent_in(root, &entry),
            Outcome::Fail { .. }
        ));
    }

    #[test]
    fn non_canonical_does_not_excuse_an_oracle_mismatch() {
        let root = scratch_dir("compare-test");
        let root = root.path();
        fs::create_dir_all(root.join("corpus")).unwrap();
        let input = "(kicad_pcb (version 20261031))\n";
        fs::write(root.join("b.kicad_pcb"), input).unwrap();
        fs::write(
            root.join("corpus/allowlist.toml"),
            "[non_canonical]\n\"b.kicad_pcb\" = \"hand-formatted\"\n",
        )
        .unwrap();
        let stored = oracle::expected_path(root, input.as_bytes());
        fs::create_dir_all(stored.parent().unwrap()).unwrap();
        fs::write(&stored, "(kicad_pcb\n\t(version 20261031)\n)\n").unwrap();
        let entry = Entry {
            path: "b.kicad_pcb".into(),
            tier: 1,
            version: 20261031,
            current_format: true,
            source: "test".into(),
        };
        // The writer reformats the input, so it matches the oracle's output.
        let ok = check_board_in(root, &entry, &raw_writer);
        assert_eq!(ok, Outcome::Pass);
        // A writer that leaves the input alone differs from the oracle and stays a failure.
        let identity = |t: &str| Ok(t.to_string());
        let out = check_board_in(root, &entry, &identity);
        assert!(matches!(out, Outcome::Fail { .. }), "{out:?}");
        // The self round-trip does honour non_canonical.
        let list = allowlist(root).unwrap();
        let out = resolve(
            diff(input, "other\n"),
            excused_self_roundtrip(&list, &entry),
        );
        assert_eq!(out, Outcome::Allowlisted("hand-formatted".into()));
    }

    #[test]
    fn oracle_idempotence_checks_only_the_oracle_output() {
        let root = scratch_dir("idempotent-test");
        let root = root.path();
        fs::create_dir_all(root.join("corpus")).unwrap();
        fs::write(root.join("corpus/allowlist.toml"), "").unwrap();
        // The input has an older header than the oracle's output; that must not matter.
        let input = "(kicad_pcb (version 20260206))\n";
        fs::write(root.join("b.kicad_pcb"), input).unwrap();
        let entry = Entry {
            path: "b.kicad_pcb".into(),
            tier: 1,
            version: 20260206,
            current_format: true,
            source: "test".into(),
        };
        let stored = oracle::expected_path(root, input.as_bytes());
        fs::create_dir_all(stored.parent().unwrap()).unwrap();
        fs::write(&stored, "(kicad_pcb\n\t(version 20261031)\n)\n").unwrap();
        assert_eq!(check_oracle_idempotent_in(root, &entry), Outcome::Pass);
        // Oracle output the raw writer would change fails.
        fs::write(&stored, "(kicad_pcb (version 20261031))\n").unwrap();
        assert!(matches!(
            check_oracle_idempotent_in(root, &entry),
            Outcome::Fail { .. }
        ));
        // The writer is the caller's: one that leaves text alone passes the same output.
        let identity = |t: &str| Ok(t.to_string());
        assert_eq!(
            check_oracle_idempotent_with_in(root, &entry, &identity),
            Outcome::Pass
        );
    }

    #[test]
    fn head_path_follows_the_indentation() {
        let text = "(kicad_pcb\n\t(footprint\n\t\t(point\n\t\t\t(at 1 2)\n\t\t)\n\t)\n)\n";
        assert_eq!(head_path(text, 4), "kicad_pcb > footprint > point > at");
        assert_eq!(head_path(text, 5), "kicad_pcb > footprint");
        assert_eq!(head_path(text, 7), "");
        assert_eq!(head_path(text, 2), "kicad_pcb > footprint");
    }

    #[test]
    fn an_invented_uuid_is_one_the_input_lacks() {
        let expected = "(a\n\t(uuid \"x-1\")\n)\n";
        assert!(is_invented_uuid(expected, 2, "(a)"));
        assert!(!is_invented_uuid(expected, 2, "(a (uuid \"x-1\"))"));
        assert!(!is_invented_uuid(expected, 1, "(a)"));
    }

    #[test]
    fn identical_text_passes() {
        assert_eq!(diff("a\nb\n", "a\nb\n"), Outcome::Pass);
    }

    #[test]
    fn reports_first_differing_line_with_context() {
        let expected = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let actual = "1\n2\n3\n4\nX\n6\n7\n8\n9\n";
        match diff(expected, actual) {
            Outcome::Fail {
                first_diff_line,
                expected,
                actual,
            } => {
                assert_eq!(first_diff_line, 5);
                assert!(expected.starts_with("     2| 2\n"));
                assert!(expected.contains("     5| 5\n"));
                assert!(expected.ends_with("     8| 8\n"));
                assert!(actual.contains("     5| X\n"));
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn trailing_newline_difference_fails() {
        assert!(matches!(diff("a\n", "a"), Outcome::Fail { .. }));
    }
}
