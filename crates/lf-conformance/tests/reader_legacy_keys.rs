// Ported from KiCad: none (checks what the reader makes of legacy and malformed keys against kicad-cli's output)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Small boards whose keys KiCad's reader treats in ways that are easy to get wrong: a tuning
//! pattern's legacy `side`, group cycles, and numbers out of a double's range. Each is read and
//! written here and upgraded by kicad-cli, and the parts that matter are compared. Skips when
//! kicad-cli isn't installed, unless `LEADFRAME_REQUIRE_ORACLE` is set.

use std::path::PathBuf;

use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{find_cli_from_env, require_oracle_from_env, upgrade_bytes};

fn cli(test: &str) -> Option<PathBuf> {
    let cli = find_cli_from_env();
    if cli.is_none() {
        assert!(
            !require_oracle_from_env(),
            "kicad-cli not found and LEADFRAME_REQUIRE_ORACLE is set"
        );
        println!("skipped {test}: kicad-cli not found");
    }
    cli
}

/// Ours and the oracle's output for `text`.
fn both(text: &str, cli: &std::path::Path) -> (String, String) {
    let ours = lf_pcb_io::write_board(&lf_pcb_io::read_board(text).unwrap()).unwrap();
    let theirs = upgrade_bytes(&workspace_root(), text.as_bytes(), cli).unwrap();
    (ours, theirs)
}

/// The lines of `text` from each line that `starts` matches to the closing parenthesis at
/// its depth.
fn blocks(text: &str, starts: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in text.lines() {
        if let Some((close, block)) = &mut current {
            block.push_str(line);
            block.push('\n');
            if line == close {
                out.push(std::mem::take(block));
                current = None;
            }
        } else if line == starts {
            let indent = &line[..line.len() - line.trim_start().len()];
            current = Some((format!("{indent})"), format!("{line}\n")));
        }
    }
    out
}

const HEADER: &str =
    "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")\n";

#[test]
fn a_numeric_side_matches_the_oracle() {
    let Some(cli) = cli("a_numeric_side_matches_the_oracle") else {
        return;
    };
    let mut text = String::from(HEADER);
    for (n, props) in [
        (1, "(side 1) (initial_side \"left\")"),
        (2, "(side -1)"),
        (3, "(initial_side \"right\") (side 0)"),
        (4, "(side 1)"),
    ] {
        text.push_str(&format!(
            "(segment (start 0 {n}) (end 10 {n}) (width 0.2) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-00000000000{n}\"))\n\
             (generated (uuid \"00000000-0000-0000-0000-0000000000d{n}\") (type tuning_pattern) (name \"Tuning Pattern\") (layer \"F.Cu\") {props} (members \"00000000-0000-0000-0000-00000000000{n}\"))\n"
        ));
    }
    text.push_str(")\n");
    let (ours, theirs) = both(&text, &cli);
    let generated = |t: &str| blocks(t, "\t(generated");
    assert_eq!(generated(&ours).len(), 4);
    assert_eq!(generated(&ours), generated(&theirs));
}

#[test]
fn group_cycles_match_the_oracle() {
    let Some(cli) = cli("group_cycles_match_the_oracle") else {
        return;
    };
    let text_uuid = |n: usize| format!("00000000-0000-0000-0000-0000000001{n:02}");
    let group_uuid = |n: usize| format!("00000000-0000-0000-0000-0000000002{n:02}");
    let mut text = String::from(HEADER);
    for n in 0..4 {
        text.push_str(&format!(
            "(gr_text \"t{n}\" (at 0 0) (layer \"F.SilkS\") (uuid \"{}\") (effects (font (size 1 1) (thickness 0.15))))\n",
            text_uuid(n)
        ));
    }
    // A loop of three, then a group that lists itself.
    for (n, other) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
        text.push_str(&format!(
            "(group \"\" (uuid \"{}\") (members \"{}\" \"{}\"))\n",
            group_uuid(n),
            text_uuid(n),
            group_uuid(other)
        ));
    }
    text.push_str(")\n");
    let (ours, theirs) = both(&text, &cli);
    let groups = |t: &str| blocks(t, "\t(group \"\"");
    assert_eq!(groups(&ours).len(), 4);
    assert_eq!(groups(&ours), groups(&theirs));
}

/// KiCad refuses a number too large for a double, or one that rounds to zero; it keeps a tiny
/// one a double still holds.
#[test]
fn numbers_out_of_range_match_the_oracle() {
    let Some(cli) = cli("numbers_out_of_range_match_the_oracle") else {
        return;
    };
    for (value, readable) in [("1e999", false), ("1e-999", false), ("1e-310", true)] {
        let text = format!(
            "{HEADER}(gr_line (start {value} 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n)\n"
        );
        let ours = lf_pcb_io::read_board(&text);
        let theirs = upgrade_bytes(&workspace_root(), text.as_bytes(), &cli);
        assert_eq!(ours.is_ok(), readable, "{value}: {:?}", ours.err());
        assert_eq!(theirs.is_ok(), readable, "{value}: {:?}", theirs.err());
        if let (Ok(board), Ok(theirs)) = (ours, theirs) {
            let ours = lf_pcb_io::write_board(&board).unwrap();
            let line = |t: &str| blocks(t, "\t(gr_line");
            assert_eq!(line(&ours), line(&theirs));
        }
    }
}
