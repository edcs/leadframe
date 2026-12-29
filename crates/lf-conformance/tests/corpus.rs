// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

mod spread;

use lf_conformance::manifest::workspace_root;
use std::collections::BTreeMap;

use lf_conformance::pending::{Kind, Observation, check_pending};
use lf_conformance::{
    Allowlist, Manifest, Outcome, check_oracle_idempotent_with, check_self_roundtrip,
    format_failure, oracle, raw_writer,
};
use spread::spread_expecting;

fn manifest() -> Manifest {
    Manifest::load(&workspace_root()).expect("corpus/manifest.toml (run `cargo xtask corpus`)")
}

/// Fails with a report for every board that isn't a pass or an allowlisted failure.
fn assert_all(results: Vec<(lf_conformance::Entry, Outcome)>) {
    let failures: Vec<String> = results
        .iter()
        .filter(|(_, o)| matches!(o, Outcome::Fail { .. }))
        .map(|(e, o)| format_failure(e, o))
        .collect();
    assert!(
        failures.is_empty(),
        "{} board(s) differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn manifest_has_current_format_boards() {
    assert!(manifest().current_format().count() > 0);
}

#[test]
fn raw_self_roundtrip_current_format() {
    let results = manifest()
        .current_format()
        .map(|e| (e.clone(), check_self_roundtrip(e, &raw_writer)))
        .collect();
    assert_all(results);
}

/// The board reader and a save, as a writer function for the checks: an open and a save, as
/// the oracle's upgrade job does, nets spread and generated tables brought up to date. No
/// board here holds a net that spreading changes, so one that does has lost it on the way.
fn board_writer(text: &str) -> Result<String, String> {
    let mut board = lf_pcb_io::read_board(text).map_err(|e| e.to_string())?;
    spread_expecting(&mut board, 0)?;
    lf_pcb_io::save_board(&board).map_err(|e| e.to_string())
}

/// The board reader, the nets spread as on every load, and the writer: the file format without
/// a save's refresh. A KiCad-saved board may hold a generated table its save didn't rebuild, but
/// its nets are spread already.
fn format_writer(text: &str) -> Result<String, String> {
    let mut board = lf_pcb_io::read_board(text).map_err(|e| e.to_string())?;
    spread_expecting(&mut board, 0)?;
    lf_pcb_io::write_board(&board).map_err(|e| e.to_string())
}

/// Asserted: the board writer reproduces KiCad 11's own output from that output, byte for
/// byte, on every current-format board the oracle has output for. That proves the board
/// framework, the raw fallback and the header stamping on canonical text.
#[test]
fn all_raw_roundtrip() {
    let root = workspace_root();
    let mut gate = Vec::new();
    let mut skipped = 0;
    for entry in manifest().current_format() {
        let input = std::fs::read(root.join(&entry.path)).unwrap();
        if !oracle::expected_path(&root, &input).exists() {
            skipped += 1;
            continue;
        }
        gate.push((
            entry.clone(),
            check_oracle_idempotent_with(entry, &board_writer),
        ));
    }
    oracle::check_skips(skipped, oracle::require_oracle_from_env()).unwrap();
    assert_all(gate);
}

/// Converting the corpus input itself gives KiCad 11's output, byte for byte. KiCad's re-save
/// of an older board can add defaults and reorder or rename fields, and raw children can't do
/// that, so the boards that don't convert yet are listed under `[conversion_pending]` in
/// `corpus/allowlist.toml`, each with its class and the head of its first difference:
///
/// - `raw`: the first difference is inside a family the board still keeps as raw nodes; typing
///   the family removes the entry.
/// - `random-uuid`: the board matches once the UUIDs KiCad made up are left out of its side.
///   KiCad invents a UUID for an item with none or an invalid one, so those can't match byte
///   for byte and the entry stays.
/// - `other`: a gap in a typed family.
///
/// The test fails when a listed board starts to match, when an unlisted board differs, and
/// when a listed board differs anywhere but at its stored head. The per-board report goes to
/// `target/conformance/conversion.txt`.
#[test]
fn input_conversion_matches_kicad() {
    let root = workspace_root();
    let pending = Allowlist::load(&root).unwrap().conversion_pending;
    let mut observed = BTreeMap::new();
    let mut errors = Vec::new();
    let mut skipped = 0;
    for entry in manifest().current_format() {
        let input = std::fs::read(root.join(&entry.path)).unwrap();
        let Some(expected) = oracle::expected_text(&root, &input).unwrap() else {
            skipped += 1;
            continue;
        };
        let text = String::from_utf8_lossy(&input).into_owned();
        let raw_heads = lf_pcb_io::read_board(&text)
            .map(|b| b.raw_node_heads())
            .unwrap_or_default();
        let seen = match board_writer(&text) {
            Ok(ours) => Observation::observe(&expected, &ours, &text, raw_heads),
            Err(e) => {
                errors.push(format!("{}: {e}", entry.path));
                Observation::writer_failed(raw_heads)
            }
        };
        observed.insert(entry.path.clone(), seen);
    }
    // The report comes first, so a failure still leaves it behind.
    report_conversion(&root, &observed, &pending);
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    oracle::check_skips(skipped, oracle::require_oracle_from_env()).unwrap();
    if skipped == 0
        && let Err(e) = check_pending("conversion_pending", &pending, &observed)
    {
        panic!("{e}");
    }
}

fn report_conversion(
    root: &std::path::Path,
    observed: &BTreeMap<String, Observation>,
    pending: &BTreeMap<String, lf_conformance::Pending>,
) {
    let matching = observed.values().filter(|o| o.kind == Kind::Match).count();
    let failures: Vec<String> = observed
        .iter()
        .filter(|(_, o)| o.kind != Kind::Match)
        .map(|(path, o)| {
            let class = pending.get(path).map_or("unlisted", |p| p.class.name());
            format!("[{class}] {path}: {:?} at {}", o.kind, o.head)
        })
        .collect();
    let dir = root.join("target/conformance");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("conversion.txt");
    let mut text = format!(
        "{matching} of {} current-format inputs convert to the oracle's output.\n\n",
        observed.len()
    );
    text.push_str(&failures.join("\n"));
    std::fs::write(&path, text).unwrap();
    println!(
        "input conversion: {matching} of {} current-format inputs match the oracle; failures in {}",
        observed.len(),
        path.display()
    );
}

/// The header the board writer stamps on every file.
fn stamped_header() -> String {
    format!(
        "(kicad_pcb\n\t(version {})\n\t(generator \"{}\")\n\t(generator_version \"{}\")\n",
        lf_pcb_io::SEXPR_BOARD_FILE_VERSION,
        lf_pcb_io::GENERATOR,
        lf_pcb_io::GENERATOR_VERSION
    )
}

/// Swaps a KiCad-saved file's four header lines for the stamped ones, or `None` when the file
/// doesn't start with KiCad's header layout.
fn with_stamped_header(text: &str) -> Option<String> {
    let mut lines = text.splitn(5, '\n');
    let first: Vec<&str> = lines.by_ref().take(4).collect();
    let kicad_layout = first.len() == 4
        && first[0] == "(kicad_pcb"
        && first[1].starts_with("\t(version ")
        && first[2].starts_with("\t(generator ")
        && first[3].starts_with("\t(generator_version ");
    kicad_layout.then(|| format!("{}{}", stamped_header(), lines.next().unwrap_or("")))
}

/// `out` with the four header lines of `input`. The corpus boards were saved by whichever KiCad
/// build the vendored tree was at, so their `generator_version` can differ from the one the
/// writer stamps; the stamped header is checked against the oracle's instead.
fn with_header_of(board: &str, input: &str, out: String) -> String {
    let header: Vec<&str> = input.splitn(5, '\n').take(4).collect();
    assert_eq!(header.len(), 4, "{board}: fewer than four header lines");
    let body = out
        .splitn(5, '\n')
        .nth(4)
        .unwrap_or_else(|| panic!("{board}: the writer's output has no body after its header"));
    format!("{}\n{body}", header.join("\n"))
}

/// The local stand-in for the oracle. A board KiCad saved at the current file version is
/// already its own oracle output, so the board writer must give back its bytes. When the pin
/// has moved past every board in the corpus, the boards at the newest version it holds stand
/// in: the header is checked apart, and the oracle tests catch any other change a newer format
/// makes to them.
#[test]
fn board_writer_keeps_current_version_boards() {
    let root = workspace_root();
    let excused = Allowlist::load(&root).unwrap();
    // Boards KiCad doesn't save back as they are are left out; the oracle conversion check
    // covers them.
    let manifest = manifest();
    let kept_as_saved: Vec<_> = manifest
        .current_format()
        .filter(|e| {
            !excused.non_canonical.contains_key(&e.path)
                && !ITEMS_KICAD_REWRITES.iter().any(|(path, _)| *path == e.path)
        })
        .collect();
    let newest = kept_as_saved
        .iter()
        .map(|e| e.version)
        .filter(|&v| v <= lf_pcb_io::SEXPR_BOARD_FILE_VERSION)
        .max()
        .expect("no current-format board in the corpus");
    let mut results = Vec::new();
    for entry in kept_as_saved {
        if entry.version != newest {
            continue;
        }
        // A board an earlier KiCad saved can have its zones in another order, which KiCad 11
        // changes on its next save: the writer is expected to give the zones in KiCad 11's.
        let sorted_like_kicad_11 = |text: &str| -> Result<String, String> {
            let written = board_writer(text)?;
            assert!(
                written.starts_with(&stamped_header()),
                "{}: the writer's header isn't the stamped one",
                entry.path
            );
            let out = with_header_of(&entry.path, text, written);
            Ok(if out == sort_zones(text) {
                text.to_string()
            } else {
                out
            })
        };
        // A board whose items a hand edit put out of KiCad's order comes back in KiCad's: the
        // writer must give the same lines, moved.
        let out_of_order = excused.non_kicad_order.contains_key(&entry.path);
        let writer = |text: &str| -> Result<String, String> {
            let out = sorted_like_kicad_11(text)?;
            Ok(if out_of_order && same_lines_in_any_order(&out, text) {
                text.to_string()
            } else {
                out
            })
        };
        results.push((entry.clone(), check_self_roundtrip(entry, &writer)));
    }
    assert!(
        !results.is_empty(),
        "no current-version board in the corpus"
    );
    println!(
        "board writer: {} current-version board(s) checked",
        results.len()
    );
    assert_all(results);
}

/// True when `a` and `b` hold the same lines, whatever their order.
fn same_lines_in_any_order(a: &str, b: &str) -> bool {
    let sorted = |text: &str| {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        lines.sort();
        lines
    };
    sorted(a) == sorted(b)
}

/// The top-level sections the board reader turns into board fields. The writer rebuilds
/// them the way KiCad 11 does (defaults added, layers a board can't do without, legacy
/// `net` entries dropped), so they are checked against the oracle's output, not here.
const BOARD_LEVEL_HEADS: [&str; 12] = [
    "version",
    "generator",
    "generator_version",
    "general",
    "paper",
    "title_block",
    "layers",
    "setup",
    "property",
    "variants",
    "net",
    "net_class",
];

/// The lines of a KiCad-formatted board from its first item on: everything after the
/// board-level sections that sit at the top of the file.
fn from_first_item(text: &str) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let first_item = lines.iter().position(|line| {
        line.strip_prefix("\t(").is_some_and(|rest| {
            let head: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            !BOARD_LEVEL_HEADS.contains(&head.as_str())
        })
    });
    lines[first_item.unwrap_or(lines.len())..].to_vec()
}

/// Boards KiCad 11 does not save back as they are, though a current KiCad wrote them: it
/// changes their drawings on load. The oracle conversion check covers each one.
const ITEMS_KICAD_REWRITES: [(&str, &str); 37] = [
    (
        "vendor/kicad/qa/data/pcbnew/issue24772/fw16_MCIO8i.kicad_pcb",
        "dimension texts with a comma for the decimal point, which KiCad writes with a point as it works the text out again",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/connect/connect.kicad_pcb",
        "an embedded file's checksum from before the hash was corrected, which KiCad writes as the current hash of the same data",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24312/issue24312.kicad_pcb",
        "an embedded file's checksum from before the hash was corrected, which KiCad writes as the current hash of the same data",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb",
        "a footprint's units after its attributes, which KiCad writes before them",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue23467/issue23467.kicad_pcb",
        "a rectangle with no fill token, which KiCad writes as (fill no)",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24241/issue24241.kicad_pcb",
        "a degenerate arc, and drawings that KiCad sorts into another order",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24442.kicad_pcb",
        "a text box stroke of negative width, which KiCad writes as 0",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24474/issue24474.kicad_pcb",
        "text at -90 degrees, which KiCad writes as 270 and sorts as 270",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24951/issue24951.kicad_pcb",
        "text at -45 degrees, which KiCad writes as 315",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue25265.kicad_pcb",
        "footprint embedded files whose data the board doesn't hold, which KiCad leaves out",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue25303.kicad_pcb",
        "footprint embedded files whose data the board doesn't hold, which KiCad leaves out",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue25065/issue25065.kicad_pcb",
        "terminal_pad entries, which KiCad leaves out: BuildListOfNets runs after every load (board_loader.cpp, files.cpp:918), NETINFO_ITEM::Clear nulls the pad pointers (netinfo_item.cpp:72-81), only the parser resolves them (pcb_io_kicad_sexpr_parser.cpp:1789), and the writer tests GetTerminalPad (pcb_io_kicad_sexpr.cpp:1005-1018)",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/net_chain_bridging_tuning_profiles.kicad_pcb",
        "terminal_pad entries, which KiCad leaves out: BuildListOfNets runs after every load (board_loader.cpp, files.cpp:918), NETINFO_ITEM::Clear nulls the pad pointers (netinfo_item.cpp:72-81), only the parser resolves them (pcb_io_kicad_sexpr_parser.cpp:1789), and the writer tests GetTerminalPad (pcb_io_kicad_sexpr.cpp:1005-1018)",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue25650/issue25650.kicad_pcb",
        "an arc whose three points are in a line, which KiCad writes as a line",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue25955/issue25955.kicad_pcb",
        "an image scale, which KiCad corrects for the pixel density the PNG declares because the file is older than 20260623",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/teardrop_multi_inside_via.kicad_pcb",
        "a net written as a number, which KiCad reads and writes as the net's name",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/drc_net_chain_tuning_profiles/test_drc_net_chain_tuning_profiles.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue23053/issue23053.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue23790/issue23790.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24177/silk_rule_area.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24192/issue24192.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24758/issue24758.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24835/issue24835-min.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue24853/issue24853.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/issue25889/issue25889.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/keepout_no_clearance/keepout_no_clearance.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/multichannel_nested.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/odbpp/layer_name_collisions.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/odbpp/net_name_collision.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/odbpp/pad_backdrill.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/odbpp/pad_roles.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/odbpp/reverse_backdrill.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/odbpp/slot_machining.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/odbpp/via_in_pad.kicad_pcb",
        "a polygon whose last point repeats the first, which KiCad merges on load",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/pns_regressions/boards/ultrasound.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/stitch_fp_rulearea.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
    (
        "vendor/kicad/qa/data/pcbnew/via_stack_uvia_rule.kicad_pcb",
        "a rule area with a copper zone's settings, which KiCad no longer writes for one",
    ),
];

/// Footprints in a board older than this version have their children in the board frame;
/// KiCad 11 moves them into the library frame and writes a `transform`, so it rewrites every
/// footprint. The oracle conversion check covers them.
const FIRST_FP_AFFINE_TRANSFORM: u32 = 20260616;

/// The angle KiCad 11 writes for a footprint's text or pad that an older save wrote as it was
/// given: the library angle it stores is in `[0, 360)`, so the board angle it writes back is
/// normalized too, and a pad leaves out an angle of zero. Applied to the expected side.
fn normalize_footprint_angles(text: &str) -> String {
    let mut out = Vec::new();
    let mut in_footprint = false;
    let mut child = String::new();
    for line in text.lines() {
        if line.starts_with("\t(") && !line.starts_with("\t\t") {
            in_footprint = line.starts_with("\t(footprint");
        } else if in_footprint && line.starts_with("\t\t(") && !line.starts_with("\t\t\t") {
            child = line.trim_start().to_string();
        } else if in_footprint && line.starts_with("\t\t\t(at ") && !line.starts_with("\t\t\t\t") {
            let is_pad = child.starts_with("(pad ");
            let is_text = child.starts_with("(property ") || child.starts_with("(fp_text ");
            let parts: Vec<&str> = line
                .trim()
                .trim_start_matches("(at ")
                .trim_end_matches(')')
                .split(' ')
                .collect();
            if (is_pad || is_text) && parts.len() == 3 {
                let a: f64 = parts[2].parse().unwrap();
                let n = lf_geom::EdaAngle(a).normalized().0;
                let angle = if is_pad && n == 0.0 {
                    String::new()
                } else {
                    format!(" {}", lf_geom::format_angle(n))
                };
                out.push(format!("\t\t\t(at {} {}{angle})", parts[0], parts[1]));
                continue;
            }
        }
        out.push(line.to_string());
    }
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// The lines without the top-level footprint blocks.
fn without_footprints<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut in_footprint = false;
    for line in lines {
        if line.starts_with("\t(footprint") {
            in_footprint = true;
        } else if in_footprint && *line == "\t)" {
            in_footprint = false;
        } else if !in_footprint {
            out.push(*line);
        }
    }
    out
}

/// Bold text in a board older than this version has its stroke width divided by 1.6 on load.
const BOLD_WIDTH_MIGRATION_VERSION: u32 = 20260826;

/// What KiCad's `MigrateLegacyBoldStrokeWidth` does to the `(thickness ...)` of a bold,
/// stroke-font `(font ...)` inside a top-level `gr_text` or `gr_text_box`, or a footprint's
/// `fp_text`, `fp_text_box` or `property`. Applied to the expected side so the rest of the
/// board is still compared.
fn migrate_bold_widths(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let mut in_text_item = false;
    let mut in_footprint = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.starts_with("\t(") && !line.starts_with("\t\t") {
            in_text_item = line.starts_with("\t(gr_text");
            in_footprint = line.starts_with("\t(footprint");
        } else if in_footprint && line.starts_with("\t\t(") && !line.starts_with("\t\t\t") {
            in_text_item = line.starts_with("\t\t(fp_text") || line.starts_with("\t\t(property");
        }
        if in_text_item && line.trim() == "(font" {
            let depth = line.len() - line.trim_start().len();
            let end = (i + 1..lines.len())
                .find(|&j| {
                    lines[j].trim() == ")" && lines[j].len() - lines[j].trim_start().len() == depth
                })
                .unwrap_or(lines.len());
            let block = &lines[i..end];
            let bold = block.iter().any(|l| l.trim() == "(bold yes)");
            let named = block.iter().any(|l| l.trim_start().starts_with("(face"));
            if bold && !named {
                for (j, l) in block.iter().enumerate() {
                    let t = l.trim();
                    if let Some(v) = t
                        .strip_prefix("(thickness ")
                        .and_then(|r| r.strip_suffix(')'))
                    {
                        let iu = (v.parse::<f64>().unwrap() * 1e6).round() as i32;
                        if iu > 1 {
                            let new = std::cmp::max(2, (f64::from(iu) / 1.6).round() as i32);
                            let indent = &l[..l.len() - l.trim_start().len()];
                            out[i + j] = format!("{indent}(thickness {})", lf_geom::format_iu(new));
                        }
                    }
                }
            }
            i = end;
        }
        i += 1;
    }
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// The sort `ZONE::cmp_zones` gives the zones of a KiCad-formatted board, from the model's own
/// comparator: each zone block is read into a zone and the blocks are ordered by `cmp_zones`
/// (with `StrNumCmp` for names), then by UUID. A board saved by an older KiCad has them in
/// another order (nets compared by code, where KiCad 11 compares names), which KiCad 11
/// changes on its next save, so the expected side is sorted the same way. Each block keeps its
/// own text; nothing inside a block changes.
fn sort_zones(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut run: Vec<(lf_board::Zone, Vec<&str>)> = Vec::new();
    let flush = |run: &mut Vec<(lf_board::Zone, Vec<&str>)>, out: &mut Vec<String>| {
        // The sort is stable, so zones that compare equal keep their order.
        run.sort_by(|a, b| {
            lf_board::cmp_zones(&a.0, &b.0, &lf_pcb_io::str_num_cmp_strict)
                .then(a.0.uuid.cmp(&b.0.uuid))
        });
        for (_, block) in run.drain(..) {
            out.extend(block.into_iter().map(str::to_string));
        }
    };
    let mut i = 0;
    while i < lines.len() {
        if lines[i] == "\t(zone" {
            let end = (i..lines.len())
                .find(|&j| lines[j] == "\t)")
                .unwrap_or(lines.len() - 1);
            let block = &lines[i..=end];
            let zone = match lf_pcb_io::item_from_sexpr(&block.join("\n")) {
                Ok(lf_board::BoardItem::Zone(zone)) => *zone,
                other => panic!("a zone block did not read as a zone: {other:?}"),
            };
            run.push((zone, block.to_vec()));
            i = end + 1;
        } else {
            flush(&mut run, &mut out);
            out.push(lines[i].to_string());
            i += 1;
        }
    }
    flush(&mut run, &mut out);
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// The string atoms of one S-expression form, such as `(net "a")`, with their escapes undone.
/// A form that doesn't parse has none.
fn string_atoms(form: &str) -> Vec<String> {
    match lf_sexpr::parse(form) {
        Ok(lf_sexpr::Node::List(items)) => items
            .into_iter()
            .filter_map(|n| match n {
                lf_sexpr::Node::Str(s) => Some(s),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The sort `PCB_TRACK::cmp_tracks` gives a run of tracks, arcs and vias in a KiCad-formatted
/// board: by net name, layer, type, then UUID. A board saved by an older KiCad has them in
/// another order, which KiCad 11 changes on its next save, so the expected side is sorted the
/// same way. Each block is compared by its own text; nothing inside a block changes.
fn sort_tracks(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut run: Vec<Vec<&str>> = Vec::new();
    let head_of = |line: &str| -> Option<String> {
        line.strip_prefix("\t(").map(|rest| {
            rest.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        })
    };
    let is_track = |head: &str| matches!(head, "segment" | "arc" | "via");
    let flush = |run: &mut Vec<Vec<&str>>, out: &mut Vec<String>| {
        let key = |block: &Vec<&str>| {
            let find = |prefix: &str| -> Option<String> {
                // Only the block's own children, not what a padstack nests.
                block.iter().find_map(|l| {
                    l.strip_prefix("\t\t")
                        .filter(|rest| !rest.starts_with('\t') && rest.starts_with(prefix))
                        .map(str::to_string)
                })
            };
            let quoted = |form: String| string_atoms(&form);
            let net = find("(net ").map(quoted).unwrap_or_default();
            let layer_name = find("(layer ")
                .or_else(|| find("(layers "))
                .map(quoted)
                .and_then(|v| v.into_iter().next())
                .unwrap_or_default();
            let layer = lf_board::PcbLayerId::from_name(&layer_name).map_or(-1, |l| l.0);
            let kind = match head_of(block[0]).as_deref() {
                Some("segment") => 0,
                Some("via") => 1,
                _ => 2,
            };
            let uuid = find("(uuid ").map(quoted).unwrap_or_default();
            (net, layer, kind, uuid)
        };
        run.sort_by_key(key);
        for block in run.drain(..) {
            out.extend(block.iter().map(|l| l.to_string()));
        }
    };
    for line in lines {
        match head_of(line) {
            Some(head) if is_track(&head) && !line.starts_with("\t\t") => {
                run.push(vec![line]);
            }
            _ if !run.is_empty() && (line.starts_with("\t\t") || line == "\t)") => {
                run.last_mut().unwrap().push(line);
            }
            _ => {
                flush(&mut run, &mut out);
                out.push(line.to_string());
            }
        }
    }
    flush(&mut run, &mut out);
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// The wider local stand-in: from the first item on, every KiCad-saved current-format board
/// must come back unchanged. The board-level sections before it are typed and rebuilt, so
/// the oracle conversion check covers them. Raw item children make the writer a parse and
/// print plus KiCad's section order, so this holds until item families start to change
/// content. Footprints are left out of boards saved before footprints had a `transform`.
#[test]
fn board_writer_keeps_kicad_saved_boards_apart_from_the_header() {
    let root = workspace_root();
    let excused = Allowlist::load(&root).unwrap();
    let mut checked = 0;
    let mut failures = Vec::new();
    for entry in manifest().current_format() {
        if excused.non_canonical.contains_key(&entry.path) {
            continue;
        }
        let input = std::fs::read_to_string(root.join(&entry.path)).unwrap();
        if with_stamped_header(&input).is_none() {
            continue;
        }
        if ITEMS_KICAD_REWRITES
            .iter()
            .any(|(path, _)| *path == entry.path)
        {
            continue;
        }
        let kept = if entry.version < BOLD_WIDTH_MIGRATION_VERSION {
            migrate_bold_widths(&input)
        } else {
            input.clone()
        };
        let kept = normalize_footprint_angles(&sort_zones(&sort_tracks(&kept)));
        checked += 1;
        match format_writer(&input) {
            Ok(out) => {
                let mut expected = from_first_item(&kept);
                let mut actual = from_first_item(&out);
                if entry.version < FIRST_FP_AFFINE_TRANSFORM {
                    expected = without_footprints(&expected);
                    actual = without_footprints(&actual);
                }
                if excused.non_kicad_order.contains_key(&entry.path) {
                    // Out of KiCad's item order by hand: the writer sorts them, so the lines
                    // must match whatever their order.
                    expected.sort_unstable();
                    actual.sort_unstable();
                }
                if expected != actual {
                    let line = expected
                        .iter()
                        .zip(actual.iter())
                        .position(|(a, b)| a != b)
                        .unwrap_or(expected.len().min(actual.len()));
                    failures.push(format!(
                        "{}: first difference {} line(s) after the first item: expected {:?}, got {:?}",
                        entry.path,
                        line + 1,
                        expected.get(line),
                        actual.get(line)
                    ));
                }
            }
            Err(e) => failures.push(format!("{}: {e}", entry.path)),
        }
    }
    println!("board writer: {checked} KiCad-saved current-format board(s) checked");
    assert!(
        checked > 0,
        "no KiCad-saved current-format board was checked"
    );
    assert!(
        failures.is_empty(),
        "{} board(s) differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn string_atoms_undo_escapes_in_a_net_name() {
    assert_eq!(string_atoms(r#"(net "a\"b")"#), ["a\"b"]);
    assert_eq!(string_atoms(r#"(net "a\\")"#), ["a\\"]);
    assert_eq!(string_atoms(r#"(layers "F.Cu" "B.Cu")"#), ["F.Cu", "B.Cu"]);
    assert!(string_atoms("(net 3)").is_empty());
}

#[test]
fn tracks_sort_by_net_names_that_contain_a_quote() {
    let track = |net: &str, uuid: &str| {
        format!(
            "\t(segment\n\t\t(net \"{net}\")\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{uuid}\")\n\t)\n"
        )
    };
    // `a"` sorts before `a"b`, though a split on the quote sees the same first atom for both.
    let text = format!(
        "(kicad_pcb\n{}{})\n",
        track("a\\\"b", "2"),
        track("a\\\"", "1")
    );
    let sorted = sort_tracks(&text);
    assert!(
        sorted.find("\"1\"").unwrap() < sorted.find("\"2\"").unwrap(),
        "{sorted}"
    );
}
