// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Byte-for-byte comparison of a writer's output against the oracle's.

use std::fs;
use std::path::Path;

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

fn diff(expected: &str, actual: &str) -> Outcome {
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

fn allowlisted(root: &Path, entry: &Entry) -> Option<String> {
    let list = Allowlist::load(root).ok()?;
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

fn resolve(root: &Path, entry: &Entry, outcome: Outcome) -> Outcome {
    match outcome {
        Outcome::Fail { .. } => match allowlisted(root, entry) {
            Some(why) => Outcome::Allowlisted(why),
            None => outcome,
        },
        other => other,
    }
}

/// Checks a board against the oracle's output for it: the writer must reproduce the oracle's
/// file from itself, and from the input file.
pub fn check_board(entry: &Entry, writer: &dyn Fn(&str) -> Result<String, String>) -> Outcome {
    let root = crate::manifest::workspace_root();
    let input = match fs::read_to_string(root.join(&entry.path)) {
        Ok(t) => t,
        Err(e) => return missing(format!("reading {}: {e}", entry.path)),
    };
    let expected = match oracle::expected_text(&root, input.as_bytes()) {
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
    resolve(&root, entry, outcome)
}

/// The oracle-free gate: the writer must reproduce the board's own bytes.
pub fn check_self_roundtrip(
    entry: &Entry,
    writer: &dyn Fn(&str) -> Result<String, String>,
) -> Outcome {
    let root = crate::manifest::workspace_root();
    let input = match fs::read_to_string(root.join(&entry.path)) {
        Ok(t) => t,
        Err(e) => return missing(format!("reading {}: {e}", entry.path)),
    };
    let outcome = match writer(&input) {
        Ok(actual) => diff(&input, &actual),
        Err(e) => missing(format!("writer failed: {e}")),
    };
    resolve(&root, entry, outcome)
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
