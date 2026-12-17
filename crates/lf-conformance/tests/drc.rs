// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The comparison of missing connections and dangling ends with KiCad's DRC report, on small
//! boards and reports, and the runner that asks kicad-cli for one.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use lf_board::{Board, ItemId, Kiid};
use lf_conformance::drc::{
    Comparison, DrcReport, Verdict, compare, compare_by_net, drc_report, parse_report, prune,
};
use lf_conformance::scratch::{Scratch, scratch_dir};
use lf_connectivity::Connectivity;

type Mm = (f64, f64);

/// The ID of the item numbered `n`.
fn id(n: u32) -> ItemId {
    Kiid::parse(&uuid(n)).expect("a UUID")
}

fn uuid(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

fn board(items: &[String]) -> Board {
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")
         (general (thickness 1.6)) (paper \"A4\")
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user)) {})",
        items.join("\n")
    );
    lf_pcb_io::read_board(&text).expect("the board reads")
}

/// A 1 mm pad numbered `n`, in a footprint of its own.
fn pad(n: u32, at: Mm, net: &str) -> String {
    format!(
        "(footprint \"lib:part\" (layer \"F.Cu\") (uuid \"{}\") (at 0 0)
           (pad \"1\" smd rect (at {} {}) (size 1 1) (layers \"F.Cu\") (net \"{net}\") (uuid \"{}\")))",
        uuid(100_000 + n),
        at.0,
        at.1,
        uuid(n)
    )
}

fn track(n: u32, from: Mm, to: Mm, net: &str) -> String {
    format!(
        "(segment (start {} {}) (end {} {}) (width 0.2) (layer \"F.Cu\") (net \"{net}\") (uuid \"{}\"))",
        from.0,
        from.1,
        to.0,
        to.1,
        uuid(n)
    )
}

fn via(n: u32, at: Mm, net: &str) -> String {
    format!(
        "(via (at {} {}) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net \"{net}\") (uuid \"{}\"))",
        at.0,
        at.1,
        uuid(n)
    )
}

/// A zone filled with a 2 mm square round `at`.
fn zone(n: u32, at: Mm, net: &str) -> String {
    let (x, y) = at;
    let square = format!(
        "(pts (xy {} {}) (xy {} {}) (xy {} {}) (xy {} {}))",
        x - 1.0,
        y - 1.0,
        x + 1.0,
        y - 1.0,
        x + 1.0,
        y + 1.0,
        x - 1.0,
        y + 1.0
    );
    format!(
        "(zone (net \"{net}\") (layer \"F.Cu\") (uuid \"{}\") (hatch edge 0.5)
           (connect_pads (clearance 0.5)) (min_thickness 0.25)
           (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
           (polygon {square}) (filled_polygon (layer \"F.Cu\") {square}))",
        uuid(n)
    )
}

/// An item as the report gives it: its UUID, its description and its position.
#[derive(Clone)]
struct Item(String, String, Mm);

fn item(n: u32, what: &str, at: Mm) -> Item {
    Item(uuid(n), what.into(), at)
}

fn pad_item(n: u32, at: Mm, net: &str) -> Item {
    item(n, &format!("Pad 1 [{net}] of R1 on F.Cu"), at)
}

fn pos_json(at: Mm) -> String {
    format!("{{\"x\": {:?}, \"y\": {:?}}}", at.0, at.1)
}

fn violation(kind: &str, pos: Option<Mm>, items: &[&Item]) -> String {
    let items: Vec<String> = items
        .iter()
        .map(|Item(uuid, what, at)| {
            let pos = pos_json(*at);
            format!("{{\"description\": \"{what}\", \"pos\": {pos}, \"uuid\": \"{uuid}\"}}")
        })
        .collect();
    let pos = pos.map_or(String::new(), |p| format!("\"pos\": {},", pos_json(p)));
    format!(
        "{{\"description\": \"\", \"items\": [{}], {pos} \"severity\": \"error\", \
         \"type\": \"{kind}\"}}",
        items.join(",")
    )
}

/// A line from `a` to `b`, which starts where `a` is.
fn line(a: &Item, b: &Item) -> String {
    violation("unconnected_items", Some(a.2), &[a, b])
}

fn report_json(violations: &[String], lines: &[String]) -> String {
    format!(
        "{{\"coordinate_units\": \"mm\", \"ignored_checks\": [{{\"key\": \"clearance\", \
         \"description\": \"\"}}], \"violations\": [{}], \"unconnected_items\": [{}], \
         \"schematic_parity\": []}}",
        violations.join(","),
        lines.join(",")
    )
}

fn report(violations: &[String], lines: &[String]) -> DrcReport {
    parse_report(&report_json(violations, lines)).expect("the report parses")
}

fn compared(items: &[String], report: &DrcReport) -> Comparison {
    let mut b = board(items);
    let (c, _) = Connectivity::load(&mut b);
    compare_by_net(&b, &c, report)
}

fn verdict(items: &[String], lines: &[String]) -> Verdict {
    verdict_of(items, &report(&[], lines))
}

fn verdict_of(items: &[String], report: &DrcReport) -> Verdict {
    let mut b = board(items);
    let (c, _) = Connectivity::load(&mut b);
    compare(&b, &c, report)
}

/// What differs, which must be something, with `word` in it.
#[track_caller]
fn assert_differs(verdict: Verdict, word: &str) {
    match verdict {
        Verdict::Differs(why) => {
            assert!(why.iter().any(|w| w.contains(word)), "{word:?} in {why:?}");
        }
        other => panic!("{other:?}"),
    }
}

const SQUARE: [Mm; 4] = [(1.0, 1.0), (5.0, 1.0), (5.0, 5.0), (1.0, 5.0)];

/// Pads at the corners of a square, numbered from 1 round it.
fn square_pads() -> Vec<String> {
    (1..).zip(SQUARE).map(|(n, p)| pad(n, p, "A")).collect()
}

fn corner(n: u32) -> Item {
    pad_item(n, SQUARE[n as usize - 1], "A")
}

/// The sides of the square that Leadframe's lines are, and the one left out.
fn sides() -> (Vec<(u32, u32)>, (u32, u32)) {
    let c = Connectivity::build(&board(&square_pads()));
    let mut all = vec![(1, 2), (2, 3), (3, 4), (4, 1)];
    let drawn = |(a, b): &(u32, u32)| {
        c.unconnected()
            .any(|l| [(id(*a), id(*b)), (id(*b), id(*a))].contains(&(l.from.id, l.to.id)))
    };
    let left_out = all.iter().position(|s| !drawn(s)).expect("three lines");
    let left_out = all.remove(left_out);
    assert_eq!(c.unconnected_count(), 3);
    (all, left_out)
}

fn lines_of(pairs: &[(u32, u32)]) -> Vec<String> {
    pairs
        .iter()
        .map(|(a, b)| line(&corner(*a), &corner(*b)))
        .collect()
}

#[test]
fn the_same_pairs_either_way_round_are_the_same() {
    let (sides, _) = sides();
    let back: Vec<(u32, u32)> = sides.iter().rev().map(|(a, b)| (*b, *a)).collect();
    assert_eq!(verdict(&square_pads(), &lines_of(&sides)), Verdict::Same);
    assert_eq!(verdict(&square_pads(), &lines_of(&back)), Verdict::Same);
}

#[test]
fn a_swapped_pair_of_equal_length_is_a_tie() {
    let (mut sides, left_out) = sides();
    sides[0] = left_out;
    let nets = vec!["A".to_string()];
    assert_eq!(
        verdict(&square_pads(), &lines_of(&sides)),
        Verdict::Tied { nets }
    );
}

#[test]
fn a_longer_pair_differs() {
    // The corner opposite the gap is joined to the one across from it.
    let (mut sides, (a, _)) = sides();
    let across = (a + 1) % 4 + 1;
    let side = sides.iter().position(|(x, y)| *x == a || *y == a);
    sides[side.expect("a side")] = (a, across);
    assert_differs(verdict(&square_pads(), &lines_of(&sides)), "long");
}

#[test]
fn a_missing_pair_differs() {
    let (sides, _) = sides();
    assert_differs(
        verdict(&square_pads(), &lines_of(&sides[1..])),
        "2 missing connections, Leadframe 3",
    );
    assert_differs(
        verdict(&square_pads(), &[]),
        "0 missing connections, Leadframe 3",
    );
    // And one too many.
    let mut more = sides.clone();
    more.push(sides[0]);
    assert_differs(
        verdict(&square_pads(), &lines_of(&more)),
        "4 missing connections, Leadframe 3",
    );
}

#[test]
fn pairs_that_leave_a_cluster_out_differ() {
    // As many lines and as long, but two of them are the same.
    let (mut sides, _) = sides();
    let ends = |s: &(u32, u32)| [s.0, s.1];
    let used = |n: u32, s: &[(u32, u32)]| s.iter().flat_map(ends).filter(|m| *m == n).count();
    let last = (0..3)
        .find(|i| ends(&sides[*i]).iter().any(|n| used(*n, &sides) == 1))
        .expect("an end of the path");
    sides[last] = sides[(last + 1) % 3];
    assert_differs(verdict(&square_pads(), &lines_of(&sides)), "join");
}

#[test]
fn a_line_that_starts_elsewhere_differs() {
    // A track with an end at each of two places: the line must start at the near one.
    let items = [
        track(1, (2.0, 2.0), (9.0, 2.0), "A"),
        pad(2, (12.0, 2.0), "A"),
    ];
    let t = item(1, "Track [A] on F.Cu, length 7.0000 mm", (2.0, 2.0));
    let p = pad_item(2, (12.0, 2.0), "A");
    let dangling = violation("track_dangling", Some((2.0, 2.0)), &[&t]);
    let verdict = |line: String| {
        let report = report(std::slice::from_ref(&dangling), &[line]);
        verdict_of(&items, &report)
    };
    let from = |at: Mm| violation("unconnected_items", Some(at), &[&t, &p]);
    assert_eq!(verdict(from((9.0, 2.0))), Verdict::Same);
    assert_eq!(verdict(line(&p, &t)), Verdict::Same);
    assert_differs(verdict(from((2.0, 2.0))), "long");
    assert_differs(verdict(from((9.0, 2.000001))), "no anchor");
}

#[test]
fn a_net_with_a_zone_skips_only_the_length_test() {
    let items = [
        zone(1, (2.0, 2.0), "A"),
        pad(2, (2.0, 2.0), "A"),
        pad(3, (8.0, 2.0), "A"),
        pad(4, (12.0, 2.0), "A"),
    ];
    let z = item(1, "Zone [A] on F.Cu, priority 0", (1.0, 1.0));
    let (near, far) = (pad_item(3, (8.0, 2.0), "A"), pad_item(4, (12.0, 2.0), "A"));
    let right = [line(&near, &z), line(&near, &far)];
    assert_eq!(verdict(&items, &right), Verdict::Same);
    // Longer, but the report doesn't say where a line ends on a zone.
    let longer = [line(&near, &z), line(&far, &z)];
    let nets = vec!["A".to_string()];
    assert_eq!(verdict(&items, &longer), Verdict::Tied { nets });
    let twice = [line(&near, &z), line(&near, &z)];
    assert_differs(verdict(&items, &twice), "join");
    assert_differs(verdict(&items, &right[..1]), "1 missing connection");
    // With the same pairs, a line from another place isn't a tie.
    let moved = violation("unconnected_items", Some((3.0, 2.5)), &[&z, &near]);
    assert_differs(
        verdict(&items, &[moved, line(&near, &far)]),
        "another place",
    );
}

#[test]
fn a_full_report_checks_only_what_it_lists() {
    let at = |n: u32| (f64::from(n % 40) * 3.0, f64::from(n / 40) * 3.0);
    let mut items: Vec<String> = (1..=600).map(|n| pad(n, at(n), "A")).collect();
    items.push(track(700, at(1), at(2), "A"));
    let pair = |a: u32, b: u32| line(&pad_item(a, at(a), "A"), &pad_item(b, at(b), "A"));
    // Not Leadframe's lines, but each joins two clusters.
    let mut lines: Vec<String> = (3..502).map(|n| pair(n, n + 50)).collect();
    assert_eq!(lines.len(), 499);
    assert!(report(&[], &lines).is_full());
    assert_eq!(verdict(&items, &lines), Verdict::Same);
    // The track joins these two.
    lines[7] = pair(1, 2);
    assert_differs(verdict(&items, &lines), "joined");
    // One fewer isn't full.
    assert!(!report(&[], &lines[1..]).is_full());
    assert_differs(verdict(&items, &lines[1..]), "Leadframe 598");
}

#[test]
fn a_full_list_of_dangling_ends_checks_only_what_it_lists() {
    let at = |n: u32| (f64::from(n % 40) * 3.0, f64::from(n / 40) * 3.0);
    let items: Vec<String> = (1..=250)
        .map(|n| via(n, at(n), "A"))
        .chain([track(700, (0.0, 90.0), (5.0, 90.0), "B")])
        .collect();
    let mut b = board(&items);
    let (c, _) = Connectivity::load(&mut b);
    let dangling = |n: u32, at: Mm| {
        let i = item(n, "Via [A] on F.Cu - B.Cu", at);
        violation("via_dangling", Some(at), &[&i])
    };
    let t = item(700, "Track [B] on F.Cu, length 5.0000 mm", (0.0, 90.0));
    let mut ends: Vec<String> = (30..229).map(|n| dangling(n, at(n))).collect();
    ends.push(violation("track_dangling", Some((0.0, 90.0)), &[&t]));
    let check = |ends: &[String]| {
        let mut full = report(ends, &[]);
        // Only the ends matter here.
        full.unconnected.clear();
        let comparison = compare_by_net(&b, &c, &full);
        let whats = comparison.differences.into_iter().map(|d| d.what);
        whats.filter(|w| w.contains("dangling")).collect::<Vec<_>>()
    };
    assert_eq!(check(&ends), [] as [&str; 0]);
    // The other kind isn't full, so it is compared in full.
    assert_eq!(check(&ends[..199]).len(), 1);
    assert_eq!(check(&ends[1..]).len(), 52);
    ends[0] = dangling(30, at(31));
    assert_eq!(check(&ends).len(), 1);
}

#[test]
fn dangling_ends_must_be_the_same_items_at_the_same_places() {
    let items = [
        pad(1, (2.0, 2.0), "A"),
        track(2, (2.0, 2.0), (6.0, 2.0), "A"),
        via(3, (20.0, 2.0), "B"),
    ];
    let t = item(2, "Track [A] on F.Cu, length 4.0000 mm", (2.0, 2.0));
    let v = item(3, "Via [B] on F.Cu - B.Cu", (20.0, 2.0));
    let end = |at: Mm| violation("track_dangling", Some(at), &[&t]);
    let alone = violation("via_dangling", Some((20.0, 2.0)), &[&v]);
    let verdict = |violations: &[String]| verdict_of(&items, &report(violations, &[]));
    assert_eq!(verdict(&[end((6.0, 2.0)), alone.clone()]), Verdict::Same);
    assert_differs(verdict(&[end((2.0, 2.0)), alone.clone()]), "dangling track");
    assert_differs(verdict(std::slice::from_ref(&alone)), "dangling track");
    assert_differs(verdict(&[end((6.0, 2.0))]), "dangling via");
    let twice = [end((6.0, 2.0)), alone.clone(), alone];
    assert_differs(verdict(&twice), "dangling via");
}

#[test]
fn an_item_with_an_invented_id_goes_by_kind_place_and_net() {
    let items = [
        pad(1, (2.0, 2.0), "A/b"),
        pad(2, (8.0, 2.0), "A/b"),
        via(3, (20.0, 2.0), "C"),
    ];
    let known = pad_item(1, (2.0, 2.0), "A/b");
    let new = |what: &str, at: Mm| item(555, what, at);
    let alone = new("Via [C] on F.Cu - B.Cu", (20.0, 2.0));
    let verdict = |other: Item| {
        let alone = violation("via_dangling", Some((20.0, 2.0)), &[&alone]);
        verdict_of(&items, &report(&[alone], &[line(&known, &other)]))
    };
    assert_eq!(
        verdict(new("Pad 1 [A/b] of R on F.Cu", (8.0, 2.0))),
        Verdict::Same
    );
    for (what, at) in [
        ("Pad 1 [A/b] of R on F.Cu", (8.0, 2.5)),
        ("Pad 1 [A] of R on F.Cu", (8.0, 2.0)),
        ("Via [A/b] on F.Cu - B.Cu", (8.0, 2.0)),
    ] {
        assert_differs(verdict(new(what, at)), "the board doesn't hold");
    }
}

#[test]
fn a_line_with_no_place_starts_at_the_origin() {
    let items = [pad(1, (0.0, 0.0), "A"), pad(2, (3.0, 4.0), "A")];
    let (a, b) = (pad_item(1, (0.0, 0.0), "A"), pad_item(2, (3.0, 4.0), "A"));
    let from_origin = violation("unconnected_items", None, &[&a, &b]);
    assert_eq!(verdict(&items, &[from_origin]), Verdict::Same);
}

fn exceptions(of: &[(&str, &str)]) -> BTreeMap<String, String> {
    of.iter()
        .map(|(net, why)| (net.to_string(), why.to_string()))
        .collect()
}

#[test]
fn an_exception_lets_its_net_differ() {
    let items = [
        pad(1, (2.0, 2.0), "A"),
        pad(2, (8.0, 2.0), "A"),
        via(3, (20.0, 2.0), "B"),
    ];
    let comparison = compared(&items, &report(&[], &[]));
    let b = board(&items);
    assert_eq!(comparison.differences.len(), 2);
    let all = comparison.judge(&b, Some(&exceptions(&[("A", "why"), ("B", "why")])));
    assert_eq!((all.excepted, all.failures), (2, vec![]));
    let one = comparison.judge(&b, Some(&exceptions(&[("A", "why")])));
    assert_eq!((one.excepted, one.failures.len()), (1, 1));
    assert!(one.failures[0].contains("\"B\""), "{:?}", one.failures);
    assert_eq!(comparison.judge(&b, None).failures.len(), 2);
}

#[test]
fn an_unused_exception_fails() {
    let (sides, _) = sides();
    let b = board(&square_pads());
    let comparison = compared(&square_pads(), &report(&[], &lines_of(&sides)));
    let failures = |net: &str, why: &str| comparison.judge(&b, Some(&exceptions(&[(net, why)])));
    let unused = failures("A", "why");
    assert_eq!(unused.excepted, 0);
    assert!(unused.failures[0].contains("should go"), "{unused:?}");
    let unknown = failures("Z", "why");
    assert!(unknown.failures[0].contains("no net"), "{unknown:?}");
    // One without a reason doesn't count, even for a net that differs.
    let differs = compared(&square_pads(), &report(&[], &[]));
    let blank = differs.judge(&b, Some(&exceptions(&[("A", " ")])));
    assert_eq!((blank.excepted, blank.failures.len()), (0, 2));
    assert!(blank.failures[1].contains("reason"), "{blank:?}");
}

#[test]
fn a_report_that_cannot_be_trusted_is_refused() {
    let good = report_json(&[], &[]);
    assert!(parse_report(&good).is_ok());
    for (from, to, why) in [
        ("\"mm\"", "\"in\"", "in"),
        ("\"clearance\"", "\"via_dangling\"", "via_dangling"),
        (
            "\"unconnected_items\": []",
            "\"other\": []",
            "unconnected_items",
        ),
        ("\"violations\": []", "\"other\": []", "violations"),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good);
        let error = parse_report(&bad).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
    assert!(parse_report(&good[..good.len() / 2]).is_err());
    assert!(parse_report("").is_err());
    // An excluded line would come last, and a check can be excluded by its place.
    let (a, b) = (corner(1), corner(2));
    let excluded = line(&a, &b).replace("\"severity\"", "\"excluded\": true, \"severity\"");
    let error = parse_report(&report_json(&[], &[excluded])).unwrap_err();
    assert!(error.contains("excluded"), "{error}");
    let one_item = violation("unconnected_items", Some((0.0, 0.0)), &[&a]);
    assert!(parse_report(&report_json(&[], &[one_item])).is_err());
}

/// A root with a board in it, and a fake kicad-cli (`fixtures/fake-kicad-drc.sh`).
struct Fake {
    root: Scratch,
    board: PathBuf,
}

impl Fake {
    fn new(name: &str) -> Fake {
        let root = scratch_dir(name);
        let board = root.join("a board.kicad_pcb");
        fs::write(&board, "(kicad_pcb)").unwrap();
        fs::write(root.join("a board.kicad_pro"), "{\"its\": \"own\"}").unwrap();
        fs::write(root.join("a board.kicad_dru"), "(version 1)").unwrap();
        Fake { root, board }
    }

    /// A kicad-cli that answers `version` and ends with `status`.
    fn cli(&self, name: &str, version: &str, status: u8, report: Option<&str>) -> PathBuf {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-kicad-drc.sh");
        let cli = dir.join("kicad-cli");
        if !cli.exists() {
            symlink(script, &cli).unwrap();
        }
        fs::write(dir.join("version"), version).unwrap();
        fs::write(dir.join("status"), status.to_string()).unwrap();
        fs::remove_file(dir.join("report.json")).ok();
        if let Some(report) = report {
            fs::write(dir.join("report.json"), report).unwrap();
        }
        cli
    }

    fn run(&self, cli: &Path) -> Result<DrcReport, String> {
        drc_report(&self.root, &self.board, cli)
    }

    /// How often the kicad-cli named `name` ran a check.
    fn calls(&self, name: &str) -> usize {
        let calls = fs::read_to_string(self.root.join(name).join("calls"));
        calls.map_or(0, |c| c.lines().count())
    }

    fn cached(&self) -> Vec<PathBuf> {
        fn files(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    files(&entry.path(), out);
                } else {
                    out.push(entry.path());
                }
            }
        }
        let mut out = Vec::new();
        files(&self.root.join("target/oracle/drc"), &mut out);
        out
    }
}

#[test]
fn the_runner_checks_a_copy_with_settings_of_its_own() {
    let fake = Fake::new("drc-runner");
    let cli = fake.cli("k", "Version: 1", 0, Some(&report_json(&[], &[])));
    fake.run(&cli).unwrap();
    let k = fake.root.join("k");
    let calls = fs::read_to_string(k.join("calls")).unwrap();
    assert!(calls.contains("--format json --severity-all"), "{calls}");
    assert!(!calls.contains("--refill-zones"), "{calls}");
    let mut seen: Vec<String> = fs::read_dir(k.join("seen"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    seen.sort();
    assert_eq!(seen, ["board.kicad_pcb", "board.kicad_pro"]);
    let read = |name: &str| fs::read_to_string(k.join("seen").join(name)).unwrap();
    assert_eq!(read("board.kicad_pcb"), "(kicad_pcb)");
    let project = read("board.kicad_pro");
    for on in ["unconnected_items", "track_dangling", "via_dangling"] {
        assert!(
            project.contains(&format!("\"{on}\":\"error\"")),
            "{project}"
        );
    }
    assert_eq!(project.matches(":\"error\"").count(), 3);
    assert!(project.contains("\"clearance\":\"ignore\""), "{project}");
    // The copy is gone, and nothing was left beside the board.
    let copy = fs::read_to_string(k.join("board")).unwrap();
    assert!(copy.contains("target/tmp/"), "{copy}");
    assert!(!Path::new(copy.trim()).parent().unwrap().exists());
    assert_eq!(fs::read_dir(&fake.root).unwrap().count(), 5);
}

#[test]
fn a_report_is_kept_for_the_same_board_and_kicad() {
    let fake = Fake::new("drc-cache");
    let good = report_json(&[], &[]);
    let a = fake.cli("a", "Version: 1", 0, Some(&good));
    fake.run(&a).unwrap();
    fake.run(&a).unwrap();
    assert_eq!((fake.calls("a"), fake.cached().len()), (1, 1));
    // Another KiCad, or other bytes, has its own.
    let b = fake.cli("b", "Version: 2", 0, Some(&good));
    fake.run(&b).unwrap();
    assert_eq!((fake.calls("b"), fake.cached().len()), (1, 2));
    fs::write(&fake.board, "(kicad_pcb )").unwrap();
    fake.run(&a).unwrap();
    assert_eq!((fake.calls("a"), fake.cached().len()), (2, 3));
    // What another KiCad made goes when asked.
    assert_eq!(prune(&fake.root, &a).unwrap(), 1);
    assert_eq!(fake.cached().len(), 2);
    fake.run(&a).unwrap();
    assert_eq!(fake.calls("a"), 2);
}

#[test]
fn a_failed_or_half_written_report_is_not_kept() {
    let fake = Fake::new("drc-failed");
    let good = report_json(&[], &[]);
    let fails = |status: u8, report: Option<&str>, why: &str| {
        let cli = fake.cli("k", "Version: 1", status, report);
        let error = fake.run(&cli).unwrap_err();
        assert!(error.contains(why), "{error}");
        assert_eq!(fake.cached().len(), 0);
        let copy = fs::read_to_string(fake.root.join("k/board")).unwrap();
        assert!(!Path::new(copy.trim()).parent().unwrap().exists());
    };
    fails(3, Some(&good), "failed");
    fails(0, None, "no report");
    fails(0, Some(&good[..40]), "report");
    // A stored one that was cut short is made again.
    let cli = fake.cli("k", "Version: 1", 0, Some(&good));
    fake.run(&cli).unwrap();
    let stored = fake.cached().remove(0);
    fs::write(&stored, &good[..40]).unwrap();
    let before = fake.calls("k");
    fake.run(&cli).unwrap();
    assert_eq!(fake.calls("k"), before + 1);
    assert_eq!(fs::read_to_string(&stored).unwrap(), good);
}
