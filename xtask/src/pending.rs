// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask pending`: the boards on each pending list of `corpus/allowlist.toml`, grouped
//! by class and reason, as the lists in `docs/porting-backlog.md`.

use std::collections::BTreeMap;
use std::path::Path;

use lf_conformance::{Allowlist, Pending};

/// A board path without the `vendor/kicad/` prefix and the file extension.
fn short(path: &str) -> &str {
    let path = path.strip_prefix("vendor/kicad/").unwrap_or(path);
    path.strip_suffix(".kicad_pcb").unwrap_or(path)
}

fn print_table(name: &str, table: &BTreeMap<String, Pending>) {
    let mut groups: BTreeMap<(&str, &str), Vec<String>> = BTreeMap::new();
    for (path, pending) in table {
        let line = match (pending.lines, &pending.digest) {
            (Some(lines), Some(digest)) => {
                let order = pending
                    .order
                    .as_ref()
                    .map(|order| format!(", order `{order}`"))
                    .unwrap_or_default();
                format!(
                    "`{}` ({lines} lines differ, digest `{digest}`{order})",
                    short(path)
                )
            }
            _ => format!("`{}`", short(path)),
        };
        groups
            .entry((pending.class.name(), pending.reason.as_str()))
            .or_default()
            .push(line);
    }
    println!("## {name}: {} boards\n", table.len());
    for ((class, reason), boards) in groups {
        println!("### class `{class}`, {} boards\n", boards.len());
        println!("Reason: {reason}\n");
        for board in boards {
            println!("- {board}");
        }
        println!();
    }
}

pub fn run(root: &Path) -> Result<(), String> {
    let allowlist = Allowlist::load(root)?;
    print_table("conversion_pending", &allowlist.conversion_pending);
    print_table("resave_pending", &allowlist.resave_pending);
    Ok(())
}
