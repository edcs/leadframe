// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `*_pending` allowlist tables: boards expected to differ from KiCad's output today. A gate
//! built on one fails when a listed board starts to match, when an unlisted board differs, and
//! when a listed board differs anywhere but where its entry says.

use std::collections::{BTreeMap, HashSet};

use crate::compare::head_path;
use crate::manifest::{Class, Pending};

/// How a board's output compares with KiCad's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Identical bytes.
    Match,
    /// Identical once every UUID KiCad made up is left out of its side.
    InventedUuidsOnly,
    /// Differs in some other way.
    Differs,
}

/// What a gate saw for one board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub kind: Kind,
    /// For [`Kind::Differs`], the heads down to the first differing line of KiCad's output with
    /// its invented UUIDs left out. For [`Kind::InventedUuidsOnly`], the heads down to the first
    /// of those UUIDs. Empty for a match.
    pub head: String,
    /// The heads of the raw nodes the board still keeps.
    pub raw_heads: Vec<String>,
}

/// Every word of `input`, quoted or not, which is where a UUID can be.
fn id_words(input: &str) -> HashSet<&str> {
    input
        .split(|c: char| c == '"' || c == '(' || c == ')' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect()
}

fn invented_uuid(line: &str, ids: &HashSet<&str>) -> bool {
    line.trim()
        .strip_prefix("(uuid \"")
        .and_then(|l| l.strip_suffix("\")"))
        .is_some_and(|id| !ids.contains(id))
}

impl Observation {
    /// Compares `ours` with KiCad's `expected` output for the board text `input`. A UUID that
    /// KiCad's side has and `input` doesn't is made up on load, so its line is left out of
    /// `expected` before the comparison.
    pub fn observe(expected: &str, ours: &str, input: &str, raw_heads: Vec<String>) -> Observation {
        if expected == ours {
            return Observation {
                kind: Kind::Match,
                head: String::new(),
                raw_heads,
            };
        }
        let ids = id_words(input);
        let mut first_invented = None;
        let mut masked = String::with_capacity(expected.len());
        for (i, line) in expected.split_inclusive('\n').enumerate() {
            if invented_uuid(line, &ids) {
                first_invented.get_or_insert(i + 1);
            } else {
                masked.push_str(line);
            }
        }
        if masked == ours {
            return Observation {
                kind: Kind::InventedUuidsOnly,
                head: first_invented
                    .map(|n| head_path(expected, n))
                    .unwrap_or_default(),
                raw_heads,
            };
        }
        let (want, got): (Vec<&str>, Vec<&str>) =
            (masked.split('\n').collect(), ours.split('\n').collect());
        let at = (0..want.len().max(got.len()))
            .find(|&i| want.get(i) != got.get(i))
            .unwrap_or(0);
        Observation {
            kind: Kind::Differs,
            head: head_path(&masked, at + 1),
            raw_heads,
        }
    }

    /// A board whose writer failed, so nothing was compared.
    pub fn writer_failed(raw_heads: Vec<String>) -> Observation {
        Observation {
            kind: Kind::Differs,
            head: "writer failed".into(),
            raw_heads,
        }
    }

    fn guessed_class(&self) -> Class {
        match self.kind {
            Kind::InventedUuidsOnly => Class::RandomUuid,
            _ if self.raw_head_in_path().is_some() => Class::Raw,
            _ => Class::Other,
        }
    }

    /// A head of the path that the board still keeps as a raw node.
    fn raw_head_in_path(&self) -> Option<&str> {
        self.head
            .split(" > ")
            .find(|h| self.raw_heads.iter().any(|r| r == h))
    }

    /// A line to paste into the allowlist for this board.
    pub fn suggestion(&self, path: &str) -> String {
        format!(
            "\"{path}\" = {{ class = \"{}\", head = \"{}\", reason = \"TODO\" }}",
            self.guessed_class().name(),
            self.head
        )
    }
}

/// Checks `observed` (every checked board) against the `pending` table. Returns every way they
/// disagree, one per line. Each entry must describe the board exactly: its class, and the head
/// where it first differs.
pub fn check_pending(
    table: &str,
    pending: &BTreeMap<String, Pending>,
    observed: &BTreeMap<String, Observation>,
) -> Result<(), String> {
    let mut problems = Vec::new();
    for (path, seen) in observed {
        let Some(entry) = pending.get(path) else {
            if seen.kind != Kind::Match {
                problems.push(format!(
                    "{path} differs and isn't in [{table}] (at {}); add:\n  {}",
                    seen.head,
                    seen.suggestion(path)
                ));
            }
            continue;
        };
        if seen.kind == Kind::Match {
            problems.push(format!(
                "{path} now matches KiCad: remove it from [{table}]"
            ));
            continue;
        }
        let class_fits = match entry.class {
            Class::RandomUuid => seen.kind == Kind::InventedUuidsOnly,
            Class::Raw => seen.kind == Kind::Differs && seen.raw_head_in_path().is_some(),
            Class::Other => seen.kind == Kind::Differs && seen.raw_head_in_path().is_none(),
        };
        if !class_fits {
            problems.push(format!(
                "{path} is listed as {} but is {:?} at {}; expected:\n  {}",
                entry.class.name(),
                seen.kind,
                seen.head,
                seen.suggestion(path)
            ));
        } else if entry.head != seen.head {
            problems.push(format!(
                "{path} is listed at `{}` but now differs at `{}`",
                entry.head, seen.head
            ));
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

    fn entry(class: Class, head: &str) -> Pending {
        Pending {
            class,
            head: head.into(),
            reason: "r".into(),
        }
    }

    fn seen(kind: Kind, head: &str, raw: &[&str]) -> Observation {
        Observation {
            kind,
            head: head.into(),
            raw_heads: raw.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn table(e: Pending) -> BTreeMap<String, Pending> {
        BTreeMap::from([("a".to_string(), e)])
    }

    fn one(o: Observation) -> BTreeMap<String, Observation> {
        BTreeMap::from([("a".to_string(), o)])
    }

    #[test]
    fn a_listed_board_that_differs_where_it_says_passes() {
        let p = table(entry(Class::Raw, "kicad_pcb > point"));
        let o = one(seen(Kind::Differs, "kicad_pcb > point", &["point"]));
        assert!(check_pending("t", &p, &o).is_ok());
    }

    #[test]
    fn a_listed_board_that_moves_its_difference_fails() {
        let p = table(entry(Class::Other, "kicad_pcb > layers > 9"));
        let o = one(seen(Kind::Differs, "kicad_pcb > setup", &[]));
        let err = check_pending("t", &p, &o).unwrap_err();
        assert!(err.contains("now differs at"), "{err}");
    }

    #[test]
    fn a_listed_board_that_now_matches_fails() {
        let p = table(entry(Class::Raw, "x"));
        let o = one(seen(Kind::Match, "", &[]));
        assert!(
            check_pending("t", &p, &o)
                .unwrap_err()
                .contains("now matches")
        );
    }

    #[test]
    fn an_unlisted_difference_fails_with_a_suggestion() {
        let o = one(seen(Kind::Differs, "kicad_pcb > image > scale", &["image"]));
        let err = check_pending("t", &BTreeMap::new(), &o).unwrap_err();
        assert!(err.contains("class = \"raw\""), "{err}");
        let o = one(seen(
            Kind::InventedUuidsOnly,
            "kicad_pcb > gr_line > uuid",
            &[],
        ));
        let err = check_pending("t", &BTreeMap::new(), &o).unwrap_err();
        assert!(err.contains("class = \"random-uuid\""), "{err}");
    }

    #[test]
    fn classes_must_fit_what_was_seen() {
        let uuid = table(entry(Class::RandomUuid, "h"));
        // A random-uuid board with another difference hides real ones.
        assert!(check_pending("t", &uuid, &one(seen(Kind::Differs, "h", &[]))).is_err());
        // A raw board needs a raw head on its path.
        let raw = table(entry(Class::Raw, "kicad_pcb > layers"));
        assert!(
            check_pending(
                "t",
                &raw,
                &one(seen(Kind::Differs, "kicad_pcb > layers", &[]))
            )
            .is_err()
        );
        // An other board must not sit on a raw head.
        let other = table(entry(Class::Other, "kicad_pcb > point"));
        assert!(
            check_pending(
                "t",
                &other,
                &one(seen(Kind::Differs, "kicad_pcb > point", &["point"]))
            )
            .is_err()
        );
    }

    #[test]
    fn a_board_nobody_checked_fails() {
        let p = table(entry(Class::Raw, "x"));
        assert!(check_pending("t", &p, &BTreeMap::new()).is_err());
    }

    #[test]
    fn invented_uuids_are_left_out_of_the_comparison() {
        let input = "(a (uuid \"keep\"))";
        let expected = "(a\n\t(uuid \"keep\")\n\t(b\n\t\t(uuid \"made-up\")\n\t)\n)\n";
        let ours = "(a\n\t(uuid \"keep\")\n\t(b\n\t)\n)\n";
        let o = Observation::observe(expected, ours, input, vec![]);
        assert_eq!(o.kind, Kind::InventedUuidsOnly);
        assert_eq!(o.head, "a > b > uuid");
        // A later real difference is not hidden by it.
        let other = "(a\n\t(uuid \"keep\")\n\t(b\n\t\t(x)\n\t)\n)\n";
        let o = Observation::observe(expected, other, input, vec![]);
        assert_eq!(o.kind, Kind::Differs);
        assert_eq!(o.head, "a");
        let o = Observation::observe(expected, expected, input, vec![]);
        assert_eq!(o.kind, Kind::Match);
    }

    #[test]
    fn an_unknown_class_does_not_parse() {
        let text = "[x]\nclass = \"rwa\"\nhead = \"h\"\nreason = \"r\"\n";
        assert!(toml::from_str::<BTreeMap<String, Pending>>(text).is_err());
    }
}
