// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `*_pending` allowlist tables: boards expected to differ from KiCad's output today. A gate
//! built on one fails when a listed board starts to match, so the list shrinks, and when an
//! unlisted board differs.

use std::collections::BTreeMap;

use crate::compare::{head_path, is_invented_uuid};
use crate::manifest::Pending;

/// Heads of families the board model still keeps as raw nodes.
const RAW_HEADS: [&str; 13] = [
    "generated",
    "embedded_fonts",
    "dimension",
    "constraint",
    "group",
    "point",
    "embedded_files",
    "image",
    "table",
    "barcode",
    "drill_map",
    "drill_chart",
    "target",
];

/// The first difference of a board that doesn't match KiCad's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    /// The heads from the board down to the first differing line of KiCad's output.
    pub head: String,
    /// True when that line is a UUID that KiCad made up.
    pub invented_uuid: bool,
}

impl Difference {
    /// The first difference at 1-based `line` of KiCad's `expected` output for `input`.
    pub fn at(expected: &str, line: usize, input: &str) -> Difference {
        Difference {
            head: head_path(expected, line),
            invented_uuid: is_invented_uuid(expected, line, input),
        }
    }

    /// The class this difference most likely belongs to; a person writes the reason.
    pub fn guessed_class(&self) -> &'static str {
        if self.invented_uuid {
            "random-uuid"
        } else if self.head.split(" > ").any(|h| RAW_HEADS.contains(&h)) {
            "raw"
        } else {
            "other"
        }
    }

    /// A line to paste into the allowlist for this board.
    pub fn suggestion(&self, path: &str) -> String {
        format!(
            "\"{path}\" = {{ class = \"{}\", head = \"{}\", reason = \"TODO\" }}",
            self.guessed_class(),
            self.head
        )
    }
}

/// Checks `observed` (each checked board, with its first difference or `None` when it matches)
/// against the `pending` table. Returns every way they disagree, one per line.
pub fn check_pending(
    table: &str,
    pending: &BTreeMap<String, Pending>,
    observed: &BTreeMap<String, Option<Difference>>,
) -> Result<(), String> {
    let mut problems = Vec::new();
    for (path, diff) in observed {
        match (diff, pending.get(path)) {
            (None, Some(_)) => problems.push(format!(
                "{path} now matches KiCad: remove it from [{table}]"
            )),
            (Some(d), None) => problems.push(format!(
                "{path} differs and isn't in [{table}] (first at {}); add:\n  {}",
                d.head,
                d.suggestion(path)
            )),
            (Some(d), Some(p)) if p.class == "random-uuid" && !d.invented_uuid => {
                problems.push(format!(
                    "{path} is listed as random-uuid but differs at {}, not at a UUID KiCad made up",
                    d.head
                ));
            }
            (Some(d), Some(p)) if p.class == "raw" && d.guessed_class() == "random-uuid" => {
                problems.push(format!(
                    "{path} is listed as raw but its first difference is now a UUID KiCad made up ({})",
                    d.head
                ));
            }
            _ => {}
        }
    }
    for path in pending.keys() {
        if !observed.contains_key(path) {
            problems.push(format!("{path} is in [{table}] but was not checked"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} problem(s) with [{table}]:\n{}",
            problems.len(),
            problems.join("\n")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(class: &str) -> Pending {
        Pending {
            class: class.into(),
            head: "x".into(),
            reason: "r".into(),
        }
    }

    fn diff(head: &str, invented: bool) -> Difference {
        Difference {
            head: head.into(),
            invented_uuid: invented,
        }
    }

    #[test]
    fn listed_differing_boards_pass() {
        let pending = BTreeMap::from([("a".to_string(), entry("raw"))]);
        let seen = BTreeMap::from([("a".to_string(), Some(diff("kicad_pcb > point", false)))]);
        assert!(check_pending("t", &pending, &seen).is_ok());
    }

    #[test]
    fn a_listed_board_that_now_matches_fails() {
        let pending = BTreeMap::from([("a".to_string(), entry("raw"))]);
        let seen = BTreeMap::from([("a".to_string(), None)]);
        let err = check_pending("t", &pending, &seen).unwrap_err();
        assert!(err.contains("now matches"), "{err}");
    }

    #[test]
    fn an_unlisted_difference_fails_with_a_suggestion() {
        let seen = BTreeMap::from([(
            "a".to_string(),
            Some(diff("kicad_pcb > image > scale", false)),
        )]);
        let err = check_pending("t", &BTreeMap::new(), &seen).unwrap_err();
        assert!(err.contains("class = \"raw\""), "{err}");
    }

    #[test]
    fn a_random_uuid_entry_must_differ_at_an_invented_uuid() {
        let pending = BTreeMap::from([("a".to_string(), entry("random-uuid"))]);
        let seen = BTreeMap::from([("a".to_string(), Some(diff("kicad_pcb > gr_line", false)))]);
        assert!(check_pending("t", &pending, &seen).is_err());
        let seen = BTreeMap::from([(
            "a".to_string(),
            Some(diff("kicad_pcb > gr_line > uuid", true)),
        )]);
        assert!(check_pending("t", &pending, &seen).is_ok());
    }

    #[test]
    fn a_listed_board_nobody_checked_fails() {
        let pending = BTreeMap::from([("a".to_string(), entry("raw"))]);
        assert!(check_pending("t", &pending, &BTreeMap::new()).is_err());
    }
}
