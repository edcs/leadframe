// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Missing connections and dangling ends against KiCad's: runs `kicad-cli pcb drc`, reads its
//! report and compares [`Connectivity`] with it.
//!
//! - KiCad checks a copy of the board, with a project of its own that turns on the three checks
//!   compared and no others. The board's own project and rules file stay behind, as either can
//!   switch a check off.
//! - A report names the two items of a missing connection and the place it starts. It doesn't say
//!   where the line ends, how long it is, or which of a zone's islands it means.
//! - KiCad stops at a limit, but its lines go net by net and its dangling ends in the order of the
//!   file, so a full list is still compared up to where it stops.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use lf_board::text_vars::unescape_string;
use lf_board::{Board, BoardChild, BoardItem, ItemId, Kiid, PadAttrib, ShapeKind};
use lf_connectivity::{Connectivity, NetCode, Unconnected};
use lf_geom::arc::calc_arc_center;
use lf_geom::units::rounded_hypot;
use lf_geom::{Vector2I, ki_round};

use crate::oracle::{oracle_dir, sha256_hex};
use crate::scratch::scratch_dir;

/// `EXTENDED_ERROR_LIMIT`: the most missing connections a report lists.
pub const LINE_LIMIT: usize = 499;
/// `ERROR_LIMIT`: the most dangling tracks it lists, and the most dangling vias.
pub const DANGLING_LIMIT: usize = 199;

const LINES: &str = "unconnected_items";
const TRACKS: &str = "track_dangling";
const VIAS: &str = "via_dangling";

/// KiCad's other checks (`DRC_ITEM`'s settings keys), which the project turns off.
const IGNORED: [&str; 75] = [
    "shorting_items",
    "items_not_allowed",
    "text_on_edge_cuts",
    "clearance",
    "creepage",
    "tracks_crossing",
    "copper_edge_clearance",
    "copper_outside_board",
    "isolated_copper",
    "starved_thermal",
    "hole_clearance",
    "hole_to_hole",
    "holes_co_located",
    "connection_width",
    "track_width",
    "track_angle",
    "track_segment_length",
    "annular_width",
    "drill_out_of_range",
    "via_diameter",
    "padstack",
    "padstack_invalid",
    "microvia_drill_out_of_range",
    "malformed_microvia_stack_span",
    "microvia_stack_not_filled",
    "microvia_stack_depth",
    "hole_aspect_ratio",
    "microvia_crosses_core",
    "microvia_spans_dielectrics",
    "courtyards_overlap",
    "missing_courtyard",
    "malformed_courtyard",
    "pth_inside_courtyard",
    "npth_inside_courtyard",
    "item_on_disabled_layer",
    "invalid_outline",
    "duplicate_footprints",
    "missing_footprint",
    "extra_footprint",
    "net_conflict",
    "footprint_symbol_mismatch",
    "footprint_filters_mismatch",
    "footprint_symbol_field_mismatch",
    "via_stitch_overlap",
    "lib_footprint_issues",
    "lib_footprint_mismatch",
    "unresolved_variable",
    "assertion_failure",
    "generic_warning",
    "generic_error",
    "copper_sliver",
    "solder_mask_bridge",
    "silk_over_copper",
    "silk_edge_clearance",
    "silk_overlap",
    "line_width",
    "text_height",
    "length_out_of_range",
    "net_chain_stub_length",
    "net_chain_return_path",
    "net_chain_tuning_profiles",
    "skew_out_of_range",
    "too_many_vias",
    "diff_pair_gap_out_of_range",
    "diff_pair_uncoupled_length_too_long",
    "footprint",
    "footprint_type_mismatch",
    "through_hole_pad_without_hole",
    "footprint_scaled_with_pads",
    "mirrored_text_on_front_layer",
    "nonmirrored_text_on_back_layer",
    "missing_tuning_profile",
    "tuning_profile_track_geometries",
    "track_on_post_machined_layer",
    "track_not_centered_on_via",
];

const NO_ANCHOR: &str = "a line starts where its item has no anchor";

const ARGS: [&str; 5] = ["pcb", "drc", "--format", "json", "--severity-all"];

/// An item in a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrcEnd {
    pub uuid: Kiid,
    /// Where the item is (`GetPosition`), or for a dangling track the end that dangles.
    pub pos: Vector2I,
    pub description: String,
}

/// What `kicad-cli pcb drc` found, in its order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrcReport {
    /// The two items of each missing connection, and where it starts: a place on the first.
    pub unconnected: Vec<(DrcEnd, DrcEnd, Vector2I)>,
    pub dangling_tracks: Vec<DrcEnd>,
    pub dangling_vias: Vec<DrcEnd>,
}

impl DrcReport {
    /// Whether KiCad stopped at a limit, so that the end of a list may be missing.
    pub fn is_full(&self) -> bool {
        self.unconnected.len() >= LINE_LIMIT
            || self.dangling_tracks.len() >= DANGLING_LIMIT
            || self.dangling_vias.len() >= DANGLING_LIMIT
    }
}

/// The project the copy is checked with.
fn project() -> String {
    let on = [LINES, TRACKS, VIAS].map(|key| (key, "error"));
    let off = IGNORED.map(|key| (key, "ignore"));
    let severities: BTreeMap<&str, &str> = on.into_iter().chain(off).collect();
    serde_json::json!({
        "board": { "design_settings": { "drc_exclusions": [], "rule_severities": severities } },
        "meta": { "filename": "board.kicad_pro", "version": 3 },
    })
    .to_string()
}

/// The file that running `cli` runs: a name alone is looked up in `PATH`.
fn program(cli: &Path) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = std::env::split_paths(&path).filter(|_| cli.components().count() == 1);
    let found = dirs.find_map(|dir| Some(dir.join(cli)).filter(|p| p.is_file()));
    found.unwrap_or_else(|| cli.to_path_buf())
}

/// Which KiCad `cli` is: its version with the build's, as `kicad-cli version` alone gives every
/// nightly the same one, and the hash of the program, as a script round kicad-cli can change what
/// it reports. Asked once a run.
fn identity(cli: &Path) -> Result<String, String> {
    static KNOWN: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(identity) = known.get(cli) {
        return Ok(identity.clone());
    }
    let out = Command::new(cli)
        .args(["version", "--format", "about"])
        .output()
        .map_err(|e| format!("running {cli:?} version: {e}"))?;
    if !out.status.success() {
        return Err(format!("{cli:?} version exited with {}", out.status));
    }
    let about = String::from_utf8_lossy(&out.stdout);
    let build: Vec<&str> = about
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("Version:") || l.starts_with("Date:"))
        .collect();
    if build.is_empty() {
        return Err(format!("{cli:?} version gives no version: {about:?}"));
    }
    let program = program(cli);
    let program = fs::read(&program).map_err(|e| format!("reading {program:?}: {e}"))?;
    let identity = format!("{}\n{}", build.join("\n"), sha256_hex(&program));
    known.insert(cli.to_path_buf(), identity.clone());
    Ok(identity)
}

fn reports_dir(root: &Path) -> PathBuf {
    oracle_dir(root).join("drc")
}

/// The directory of the reports made by this KiCad with these settings. Each is named by the hash
/// of its board.
fn setup_dir(root: &Path, cli: &Path) -> Result<PathBuf, String> {
    let setup = [identity(cli)?, project(), ARGS.join(" ")].join("\0");
    Ok(reports_dir(root).join(&sha256_hex(setup.as_bytes())[..16]))
}

/// Removes the reports that another KiCad made, or other settings. Gives how many sets of them
/// went.
pub fn prune(root: &Path, cli: &Path) -> Result<usize, String> {
    let keep = setup_dir(root, cli)?;
    let Ok(sets) = fs::read_dir(reports_dir(root)) else {
        return Ok(0);
    };
    let mut pruned = 0;
    for dir in sets.filter_map(Result::ok).map(|e| e.path()) {
        if dir != keep {
            fs::remove_dir_all(&dir).map_err(|e| format!("removing {dir:?}: {e}"))?;
            pruned += 1;
        }
    }
    Ok(pruned)
}

/// KiCad's report on the board at `input`: the stored one, or that of a new run on a copy, which
/// is then stored under `target/oracle/drc/`. Only a report that reads is stored, in one move.
pub fn drc_report(root: &Path, input: &Path, cli: &Path) -> Result<DrcReport, String> {
    let board = fs::read(input).map_err(|e| format!("reading {input:?}: {e}"))?;
    let dir = setup_dir(root, cli)?;
    let stored = dir.join(format!("{}.json", sha256_hex(&board)));
    if let Ok(text) = fs::read_to_string(&stored)
        && let Ok(report) = parse_report(&text)
    {
        return Ok(report);
    }
    // The directory is this call's alone, and goes when it returns.
    let work = scratch_dir("connectivity-check");
    let write = |name: &str, bytes: &[u8]| {
        let path = work.join(name);
        fs::write(&path, bytes).map_err(|e| format!("writing {path:?}: {e}"))?;
        Ok::<PathBuf, String>(path)
    };
    let copy = write("board.kicad_pcb", &board)?;
    write("board.kicad_pro", project().as_bytes())?;
    let made = work.join("report.json");
    let out = Command::new(cli)
        .args(ARGS)
        .arg("--output")
        .arg(&made)
        .arg(&copy)
        // The kinds of items are read from their descriptions, which KiCad translates.
        .env("LC_ALL", "C.UTF-8")
        .env_remove("LANGUAGE")
        .output()
        .map_err(|e| format!("running {cli:?}: {e}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(format!(
            "kicad-cli pcb drc failed ({}): {}",
            out.status,
            stderr.trim()
        ));
    }
    let text = fs::read_to_string(&made)
        .map_err(|e| format!("kicad-cli pcb drc gave no report ({e}): {}", stderr.trim()))?;
    let report = parse_report(&text)?;
    fs::create_dir_all(&dir).map_err(|e| format!("creating {dir:?}: {e}"))?;
    fs::rename(&made, &stored).map_err(|e| format!("storing {stored:?}: {e}"))?;
    Ok(report)
}

#[derive(serde::Deserialize)]
struct Json {
    coordinate_units: String,
    violations: Vec<JsonViolation>,
    unconnected_items: Vec<JsonViolation>,
    ignored_checks: Vec<JsonCheck>,
}

#[derive(serde::Deserialize)]
struct JsonViolation {
    #[serde(rename = "type")]
    kind: String,
    /// Left out for a line that starts at the origin.
    pos: Option<JsonPos>,
    items: Vec<JsonItem>,
    #[serde(default)]
    excluded: bool,
}

#[derive(serde::Deserialize)]
struct JsonItem {
    uuid: String,
    description: String,
    pos: JsonPos,
}

#[derive(Clone, Copy, Default, serde::Deserialize)]
struct JsonPos {
    x: f64,
    y: f64,
}

#[derive(serde::Deserialize)]
struct JsonCheck {
    key: String,
}

impl JsonPos {
    fn iu(self) -> Vector2I {
        Vector2I::new(ki_round(self.x * 1e6), ki_round(self.y * 1e6))
    }
}

/// Reads the JSON report of `kicad-cli pcb drc`. One with a check turned off or an exclusion in
/// it is refused, as what it leaves out can't be told.
pub fn parse_report(text: &str) -> Result<DrcReport, String> {
    let json: Json = serde_json::from_str(text).map_err(|e| format!("the DRC report: {e}"))?;
    if json.coordinate_units != "mm" {
        let units = json.coordinate_units;
        return Err(format!("the DRC report is in {units:?}, not mm"));
    }
    for check in &json.ignored_checks {
        if [LINES, TRACKS, VIAS].contains(&check.key.as_str()) {
            return Err(format!("the DRC report leaves {} out", check.key));
        }
    }
    let end = |item: &JsonItem, pos: JsonPos| {
        Ok::<DrcEnd, String>(DrcEnd {
            uuid: Kiid::parse(&item.uuid)
                .ok_or_else(|| format!("the DRC report has the UUID {:?}", item.uuid))?,
            pos: pos.iu(),
            description: item.description.clone(),
        })
    };
    let mut report = DrcReport::default();
    for v in json.violations.iter().chain(&json.unconnected_items) {
        let pos = v.pos.unwrap_or_default();
        let dangling = match v.kind.as_str() {
            LINES => None,
            TRACKS => Some(&mut report.dangling_tracks),
            VIAS => Some(&mut report.dangling_vias),
            // An old board's own settings can leave other checks on.
            _ => continue,
        };
        if v.excluded {
            return Err(format!("the DRC report has an excluded {}", v.kind));
        }
        match (dangling, &v.items[..]) {
            (None, [a, b]) => {
                let ends = (end(a, a.pos)?, end(b, b.pos)?, pos.iu());
                report.unconnected.push(ends);
            }
            (Some(list), [item]) => list.push(end(item, pos)?),
            (_, items) => {
                let (kind, count) = (&v.kind, items.len());
                return Err(format!("the DRC report has a {kind} with {count} item(s)"));
            }
        }
    }
    Ok(report)
}

/// How a board compares with its report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Same,
    /// The lines on these nets differ, but are as good as KiCad's.
    Tied {
        nets: Vec<String>,
    },
    Differs(Vec<String>),
}

/// Something that differs on a net. The net is empty for an item without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub net: String,
    pub what: String,
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "net {:?}: {}", self.net, self.what)
    }
}

/// How a board compares with its report, by net.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    pub differences: Vec<Difference>,
    /// The nets that pass only as ties.
    pub tied: Vec<String>,
}

/// What the exceptions for a board leave of its differences.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judged {
    pub failures: Vec<String>,
    /// The differences that an exception allows.
    pub excepted: usize,
}

impl Comparison {
    pub fn verdict(self) -> Verdict {
        if !self.differences.is_empty() {
            Verdict::Differs(self.differences.iter().map(Difference::to_string).collect())
        } else if !self.tied.is_empty() {
            Verdict::Tied { nets: self.tied }
        } else {
            Verdict::Same
        }
    }

    /// Takes out the differences on the nets that `exceptions` names, each with why. An exception
    /// that isn't needed is a failure.
    pub fn judge(&self, board: &Board, exceptions: Option<&BTreeMap<String, String>>) -> Judged {
        let mut judged = Judged::default();
        let reason = |net: &str| exceptions.and_then(|e| e.get(net));
        for d in &self.differences {
            if reason(&d.net).is_some_and(|why| !why.trim().is_empty()) {
                judged.excepted += 1;
            } else {
                judged.failures.push(d.to_string());
            }
        }
        for (net, why) in exceptions.into_iter().flatten() {
            let fault = if !net.is_empty() && board.find_net(net).is_none() {
                "is for no net of the board"
            } else if !self.differences.iter().any(|d| d.net == *net) {
                "isn't needed, so it should go"
            } else if why.trim().is_empty() {
                "gives no reason"
            } else {
                continue;
            };
            judged.failures.push(format!(
                "net {net:?}: its [connectivity_exceptions] entry {fault}"
            ));
        }
        judged
    }
}

/// Compares what the engine found on `board` with KiCad's report on it. `c` must come from
/// [`Connectivity::load`], as KiCad spreads nets before it checks.
pub fn compare(board: &Board, c: &Connectivity, report: &DrcReport) -> Verdict {
    compare_by_net(board, c, report).verdict()
}

/// [`compare`], with the net of each difference.
pub fn compare_by_net(board: &Board, c: &Connectivity, report: &DrcReport) -> Comparison {
    let mut check = Check {
        board,
        c,
        places: OnceCell::new(),
        clusters: OnceCell::new(),
        found: Comparison::default(),
    };
    check.lines(&report.unconnected);
    check.dangling(&report.dangling_tracks, "track", DANGLING_LIMIT);
    check.dangling(&report.dangling_vias, "via", DANGLING_LIMIT);
    check.found
}

/// The kinds of items that copper joins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Pad,
    Track,
    Arc,
    Via,
    Zone,
    Shape,
}

impl Kind {
    /// From how a description starts (`GetItemDescription`).
    fn described(description: &str) -> Kind {
        let starts = |with: &[&str]| with.iter().any(|w| description.starts_with(w));
        if starts(&["Track (arc) "]) {
            Kind::Arc
        } else if starts(&["Track "]) {
            Kind::Track
        } else if starts(&["Via ", "Blind via ", "Buried via ", "Micro via "]) {
            Kind::Via
        } else if starts(&["Pad ", "PTH pad", "NPTH pad"]) {
            Kind::Pad
        } else if starts(&["Zone ", "Teardrop "]) {
            Kind::Zone
        } else {
            Kind::Shape
        }
    }
}

/// Whether a description names `net` (`GetNetnameMsg`).
fn names_net(description: &str, net: &str) -> bool {
    let net = if net.is_empty() { "<no net>" } else { net };
    description.contains(&format!("[{}]", unescape_string(net)))
}

/// The net a description names, as far as it can be told.
fn described_net(board: &Board, description: &str) -> String {
    let named = board.nets.iter().map(|net| &net.name);
    named
        .filter(|net| !net.is_empty() && names_net(description, net))
        .max_by_key(|net| net.len())
        .cloned()
        .unwrap_or_default()
}

/// The clusters of the board that a line can end on: those with an anchor. The fill of a zone that
/// touches nothing has none.
struct Clusters {
    /// The clusters each item is in, by number. A zone can be in several.
    of: HashMap<ItemId, Vec<usize>>,
    /// Those of each net.
    on: HashMap<String, HashSet<usize>>,
}

type Line = (DrcEnd, DrcEnd, Vector2I);

/// A line of the report, and the items of the board that each end can be: one, or for an item
/// whose UUID the file doesn't hold, those of its kind, place and net.
struct Found<'a> {
    line: &'a Line,
    from: Vec<ItemId>,
    to: Vec<ItemId>,
}

impl Found<'_> {
    fn start(&self) -> Vector2I {
        self.line.2
    }

    /// Whether this is `other`, with its ends in either order. A report gives the start only, and
    /// that is compared when `with_start` is set.
    fn is(&self, other: &Unconnected, with_start: bool) -> bool {
        [(other.from, other.to), (other.to, other.from)]
            .iter()
            .any(|(from, to)| {
                self.from.contains(&from.id)
                    && self.to.contains(&to.id)
                    && (!with_start || from.pos == self.start())
            })
    }
}

/// Takes the pairs of `lines` and `ours` that match out of both. The lines with the fewest items
/// to choose from go first.
fn take_matches(lines: &mut Vec<&Found>, ours: &mut Vec<&Unconnected>, with_start: bool) {
    lines.sort_by_key(|l| l.from.len() * l.to.len());
    lines.retain(|line| {
        let place = ours.iter().position(|o| line.is(o, with_start));
        place.map(|i| ours.remove(i)).is_none()
    });
}

/// Writes out up to `MOST` of `items`.
fn list(items: impl ExactSizeIterator<Item = String>) -> String {
    const MOST: usize = 4;
    if items.len() == 0 {
        return "none".to_string();
    }
    let more = items.len().saturating_sub(MOST);
    let mut out = items.take(MOST).collect::<Vec<_>>().join("; ");
    if more > 0 {
        out.push_str(&format!("; and {more} more"));
    }
    out
}

fn place(p: Vector2I) -> String {
    format!("({}, {})", f64::from(p.x) / 1e6, f64::from(p.y) / 1e6)
}

fn distance(a: Vector2I, b: Vector2I) -> i64 {
    let gap = |a: i32, b: i32| i64::from(a) - i64::from(b);
    rounded_hypot(gap(a.x, b.x), gap(a.y, b.y)) as i64
}

struct Check<'a> {
    board: &'a Board,
    c: &'a Connectivity,
    /// The items by kind and position, made when an item isn't known by its UUID.
    places: OnceCell<HashMap<(Kind, Vector2I), Vec<ItemId>>>,
    clusters: OnceCell<Clusters>,
    found: Comparison,
}

impl Check<'_> {
    fn differs(&mut self, net: &str, what: String) {
        let net = net.to_string();
        self.found.differences.push(Difference { net, what });
    }

    fn net(&self, id: &ItemId) -> &str {
        let item = self.board.item(id);
        item.and_then(BoardItem::net).unwrap_or_default()
    }

    fn is_zone(&self, id: &ItemId) -> bool {
        matches!(self.board.item(id), Some(BoardItem::Zone(_)))
    }

    /// The missing connections.
    ///
    /// KiCad looks for them one net at a time, in order of net code (`RunOnUnconnectedEdges`), and
    /// asks whether it has reached the limit before each. So in a full report only the last net
    /// listed can lack lines, and those before it must be whole.
    fn lines(&mut self, lines: &[Line]) {
        let c = self.c;
        let mut nets: BTreeMap<(NetCode, String), Vec<Found>> = BTreeMap::new();
        let codes: HashMap<&str, NetCode> = c
            .clusters()
            .into_iter()
            .map(|(code, _)| (c.net_name(code), code))
            .collect();
        for line in lines {
            let (from, to) = (self.items(&line.0), self.items(&line.1));
            let (Some(a), Some(b)) = (from.first(), to.first()) else {
                let lost = if from.is_empty() { &line.0 } else { &line.1 };
                let net = described_net(self.board, &lost.description);
                let (what, uuid) = (&lost.description, lost.uuid);
                let what = format!("KiCad has {what} ({uuid}), which the board doesn't hold");
                self.differs(&net, what);
                continue;
            };
            let net = self.net(a).to_string();
            if net != self.net(b) {
                let to = self.net(b);
                let what = format!("KiCad's {} is on net {to:?} here", self.show(line));
                self.differs(&net, what);
                continue;
            }
            for (id, end) in [(a, &line.0), (b, &line.1)] {
                if !self.is_described(id, &end.description) {
                    self.names_another_net(id, end);
                }
            }
            let code = codes.get(&*net).copied().unwrap_or_default();
            let found = Found { line, from, to };
            nets.entry((code, net)).or_default().push(found);
        }
        for line in c.unconnected() {
            // The report can't show this: it says only where a line starts.
            for end in [line.from, line.to] {
                if !self.is_zone(&end.id) && !c.anchors(&end.id).contains(&end.pos) {
                    let what = format!("{} isn't between two anchors", self.show_ours(line));
                    self.differs(c.net_name(line.net), what);
                }
            }
        }
        let full = lines.len() >= LINE_LIMIT;
        let last = nets.keys().next_back().map(|(code, _)| *code);
        for line in c.unconnected() {
            if !full || Some(line.net) < last {
                let net = (line.net, c.net_name(line.net).to_string());
                nets.entry(net).or_default();
            }
        }
        for ((code, net), lines) in &nets {
            if full && Some(*code) == last && lines.len() < c.unconnected_on(net).len() {
                self.first_lines_of(net, lines);
            } else {
                self.lines_of(net, lines);
            }
        }
    }

    /// The missing connections of the net KiCad stopped in. KiCad lists the first of them in order
    /// of where they start, but lines can swap their ends where the engine's order is level, so
    /// which ones it gets to can't be told exactly. Those that aren't Leadframe's make the net a
    /// tie.
    fn first_lines_of(&mut self, net: &str, lines: &[Found]) {
        if let Err(line) = self.join(lines) {
            let what = format!(
                "KiCad's {} is between groups joined already",
                self.show(line.line)
            );
            return self.differs(net, what);
        }
        let mut theirs: Vec<&Found> = lines.iter().collect();
        let mut ours: Vec<&Unconnected> = self.c.unconnected_on(net).iter().collect();
        take_matches(&mut theirs, &mut ours, true);
        if let Some(fault) = self.wrong_start(&mut theirs, &mut ours) {
            let only = list(theirs.iter().map(|l| self.show(l.line)));
            self.differs(net, format!("{fault} (only KiCad: {only})"));
        } else if !theirs.is_empty() {
            self.found.tied.push(net.to_string());
        }
    }

    /// All the missing connections of one net.
    fn lines_of(&mut self, net: &str, lines: &[Found]) {
        let all = self.c.unconnected_on(net);
        let mut theirs: Vec<&Found> = lines.iter().collect();
        let mut ours: Vec<&Unconnected> = all.iter().collect();
        take_matches(&mut theirs, &mut ours, true);
        if theirs.is_empty() && ours.is_empty() {
            return;
        }
        let only = format!(
            "only KiCad: {}; only Leadframe: {}",
            list(theirs.iter().map(|l| self.show(l.line))),
            list(ours.iter().map(|l| self.show_ours(l))),
        );
        if lines.len() != all.len() {
            let (kicad, leadframe) = (lines.len(), all.len());
            let what =
                format!("KiCad has {kicad} missing connections, Leadframe {leadframe} ({only})");
            return self.differs(net, what);
        }
        if !self.join_all(net, lines) {
            let what = format!("KiCad's lines don't join all the groups here ({only})");
            return self.differs(net, what);
        }
        let zone_here = lines
            .iter()
            .any(|l| l.from.iter().chain(&l.to).any(|id| self.is_zone(id)))
            || all
                .iter()
                .any(|l| self.is_zone(&l.from.id) || self.is_zone(&l.to.id));
        if zone_here {
            // KiCad moves the ends to places it doesn't give, so the lengths can't be told.
            if let Some(fault) = self.wrong_start(&mut theirs, &mut ours) {
                return self.differs(net, format!("{fault} ({only})"));
            }
        } else {
            if !theirs.iter().all(|l| self.starts_at_anchor(l)) {
                return self.differs(net, format!("{NO_ANCHOR} ({only})"));
            }
            let kicad: i64 = lines.iter().map(|l| self.length(l)).sum();
            let leadframe: i64 = all.iter().map(Unconnected::length).sum();
            if kicad != leadframe {
                let what = format!(
                    "KiCad's lines are {kicad} nm long, Leadframe's {leadframe} nm ({only})"
                );
                return self.differs(net, what);
            }
        }
        self.found.tied.push(net.to_string());
    }

    /// What is wrong with where a line of `theirs` starts, if anything is. The lines that match
    /// are out of both lists, so any that still run between the same items start at different
    /// places.
    fn wrong_start(
        &self,
        theirs: &mut Vec<&Found>,
        ours: &mut Vec<&Unconnected>,
    ) -> Option<&'static str> {
        if !theirs.iter().all(|l| self.starts_at_anchor(l)) {
            return Some(NO_ANCHOR);
        }
        let left = theirs.len();
        take_matches(theirs, ours, false);
        (theirs.len() < left).then_some("a line starts at another place")
    }

    /// Whether a line starts at an anchor of its first item. On a zone it can start anywhere, as a
    /// zone has none.
    fn starts_at_anchor(&self, line: &Found) -> bool {
        let start = line.start();
        let mut items = line.from.iter();
        items.any(|id| self.is_zone(id) || self.c.anchors(id).contains(&start))
    }

    /// The length of a line of the report: from where it starts to the nearest anchor of its other
    /// item.
    fn length(&self, line: &Found) -> i64 {
        let anchors = line.to.iter().flat_map(|id| self.c.anchors(id));
        let lengths = anchors.map(|p| distance(line.start(), *p));
        lengths.min().unwrap_or_default()
    }

    fn clusters(&self) -> &Clusters {
        self.clusters.get_or_init(|| {
            let mut clusters = Clusters {
                of: HashMap::new(),
                on: HashMap::new(),
            };
            let has_anchor = |id: &ItemId| !self.c.anchors(id).is_empty();
            for (i, (net, items)) in self.c.clusters().into_iter().enumerate() {
                if items.iter().any(has_anchor) {
                    let net = self.c.net_name(net).to_string();
                    clusters.on.entry(net).or_default().insert(i);
                    for id in items {
                        clusters.of.entry(id).or_default().push(i);
                    }
                }
            }
            clusters
        })
    }

    /// The clusters that the ends of a line can be in.
    fn ends_in(&self, line: &Found) -> [Vec<usize>; 2] {
        let of = &self.clusters().of;
        [&line.from, &line.to].map(|ids| {
            let mut clusters: Vec<usize> = ids
                .iter()
                .filter_map(|id| of.get(id))
                .flatten()
                .copied()
                .collect();
            clusters.sort_unstable();
            clusters.dedup();
            clusters
        })
    }

    /// Joins the clusters that the lines run between, and gives the group each is then in. A line
    /// whose ends are joined already, as they are when a line comes twice or the lines make a loop,
    /// is an error.
    ///
    /// The lines whose ends can only be in one cluster each go first. Each of the others, on zones
    /// with several islands, takes the first two clusters that are still apart. Those may not be
    /// the ones KiCad means, so this errs towards failing: lines that join the net can be refused,
    /// but none pass that can't.
    fn join<'a, 'b>(&self, lines: &'a [Found<'b>]) -> Result<HashMap<usize, usize>, &'a Found<'b>> {
        let mut group: HashMap<usize, usize> = HashMap::new();
        let mut ends: Vec<_> = lines.iter().map(|l| (self.ends_in(l), l)).collect();
        ends.sort_by_key(|([from, to], _)| from.len() * to.len());
        for ([from, to], line) in ends {
            for c in from.iter().chain(&to) {
                group.entry(*c).or_insert(*c);
            }
            let pairs = from.iter().flat_map(|a| to.iter().map(move |b| (a, b)));
            let mut groups = pairs.map(|(a, b)| (group[a], group[b]));
            let (a, b) = groups.find(|(a, b)| a != b).ok_or(line)?;
            for g in group.values_mut().filter(|g| **g == b) {
                *g = a;
            }
        }
        Ok(group)
    }

    /// Whether the lines join all the clusters of their net.
    fn join_all(&self, net: &str, lines: &[Found]) -> bool {
        let Ok(group) = self.join(lines) else {
            return false;
        };
        let clusters = self.clusters().on.get(net).into_iter().flatten();
        let groups: HashSet<usize> = clusters.map(|c| *group.get(c).unwrap_or(c)).collect();
        groups.len() <= 1
    }

    /// The dangling tracks or vias.
    ///
    /// KiCad goes through them in the order of the file (`BOARD::Tracks`), and asks whether it has
    /// reached the limit before each. So a full list has all those before the last in it.
    fn dangling(&mut self, theirs: &[DrcEnd], what: &str, limit: usize) {
        let vias = what == "via";
        let mut ours: Vec<(ItemId, Vector2I)> = Vec::new();
        for child in &self.board.children {
            let BoardChild::Item(id) = child else {
                continue;
            };
            let wanted = match self.board.item(id) {
                Some(BoardItem::Via(_)) => vias,
                Some(BoardItem::Track(_) | BoardItem::Arc(_)) => !vias,
                _ => false,
            };
            if wanted && let Some(pos) = self.c.dangling(self.board, id) {
                ours.push((*id, pos));
            }
        }
        // Those the board knows by UUID choose first.
        let mut theirs: Vec<&DrcEnd> = theirs.iter().collect();
        let full = theirs.len() >= limit;
        theirs.sort_by_key(|end| self.board.item(&end.uuid).is_none());
        let mut found = vec![false; ours.len()];
        for end in theirs {
            let known = self.board.item(&end.uuid).is_some();
            let is = |(id, pos): &(ItemId, Vector2I)| {
                *pos == end.pos
                    && if known {
                        *id == end.uuid
                    } else {
                        self.kind(id) == Some(Kind::described(&end.description))
                            && self.is_described(id, &end.description)
                    }
            };
            if let Some(i) = (0..ours.len()).find(|i| !found[*i] && is(&ours[*i])) {
                found[i] = true;
                if !self.is_described(&ours[i].0, &end.description) {
                    self.names_another_net(&ours[i].0, end);
                }
                continue;
            }
            let net = match known {
                true => self.net(&end.uuid).to_string(),
                false => described_net(self.board, &end.description),
            };
            let (item, at) = (&end.description, place(end.pos));
            let what = format!("only KiCad has the dangling {what} {item} at {at}");
            self.differs(&net, what);
        }
        let compared = match full {
            true => found.iter().rposition(|f| *f).unwrap_or_default(),
            false => ours.len(),
        };
        let missing = ours[..compared].iter().zip(found).filter(|(_, f)| !f);
        for ((id, pos), _) in missing {
            let net = self.net(id).to_string();
            let at = place(*pos);
            let what = format!("only Leadframe has the dangling {what} {id} at {at}");
            self.differs(&net, what);
        }
    }

    /// Whether `description` is of this item, as far as its net goes. That of an NPTH pad gives
    /// none (`PAD::GetItemDescription`).
    fn is_described(&self, id: &ItemId, description: &str) -> bool {
        match self.board.item(id) {
            Some(BoardItem::Pad(pad)) if pad.attribute() == PadAttrib::Npth => true,
            _ => names_net(description, self.net(id)),
        }
    }

    fn names_another_net(&mut self, id: &ItemId, end: &DrcEnd) {
        let net = self.net(id).to_string();
        let what = format!(
            "KiCad's {} ({}) names another net",
            end.description, end.uuid
        );
        self.differs(&net, what);
    }

    /// The items that an end in the report can be.
    fn items(&self, end: &DrcEnd) -> Vec<ItemId> {
        if self.board.item(&end.uuid).is_some() {
            return vec![end.uuid];
        }
        let places = self.places.get_or_init(|| {
            let mut places: HashMap<(Kind, Vector2I), Vec<ItemId>> = HashMap::new();
            for (id, _) in self.board.items() {
                if let (Some(kind), Some(pos)) = (self.kind(id), self.position(id)) {
                    places.entry((kind, pos)).or_default().push(*id);
                }
            }
            for (id, pos) in self.pad_positions() {
                places.entry((Kind::Pad, pos)).or_default().push(id);
            }
            places
        });
        let kind = Kind::described(&end.description);
        let there = places.get(&(kind, end.pos)).into_iter().flatten();
        there
            .filter(|id| self.is_described(id, &end.description))
            .copied()
            .collect()
    }

    fn kind(&self, id: &ItemId) -> Option<Kind> {
        Some(match self.board.item(id)? {
            BoardItem::Pad(_) => Kind::Pad,
            BoardItem::Track(_) => Kind::Track,
            BoardItem::Arc(_) => Kind::Arc,
            BoardItem::Via(_) => Kind::Via,
            BoardItem::Zone(_) => Kind::Zone,
            BoardItem::Shape(_) => Kind::Shape,
            _ => return None,
        })
    }

    /// `GetPosition`, for what isn't a pad.
    fn position(&self, id: &ItemId) -> Option<Vector2I> {
        Some(match self.board.item(id)? {
            BoardItem::Track(track) => track.start,
            BoardItem::Arc(arc) => calc_arc_center(arc.track.start, arc.mid, arc.track.end),
            BoardItem::Via(via) => via.position,
            BoardItem::Zone(zone) => zone.vertices().next().unwrap_or_default(),
            BoardItem::Shape(shape) => match shape.kind {
                ShapeKind::Arc => calc_arc_center(shape.start, shape.arc_mid, shape.end),
                ShapeKind::Poly => {
                    let outline = shape.poly.polys.first().and_then(|p| p.first());
                    let corner = outline.and_then(|o| o.points.first().copied());
                    corner.unwrap_or(shape.start)
                }
                ShapeKind::Ellipse | ShapeKind::EllipseArc => shape.ellipse.center,
                _ => shape.start,
            },
            _ => return None,
        })
    }

    fn pad_positions(&self) -> impl Iterator<Item = (ItemId, Vector2I)> {
        let footprints = self.board.items().filter_map(|(_, item)| match item {
            BoardItem::Footprint(fp) => Some(fp),
            _ => None,
        });
        footprints.flat_map(|fp| {
            fp.pads.iter().filter_map(|id| match self.board.item(id) {
                Some(BoardItem::Pad(pad)) => Some((*id, pad.position(Some(&fp.transform)))),
                _ => None,
            })
        })
    }

    fn show(&self, (from, to, start): &Line) -> String {
        let (a, b) = (&from.description, &to.description);
        format!(
            "{a} ({}) at {} to {b} ({})",
            from.uuid,
            place(*start),
            to.uuid
        )
    }

    fn show_ours(&self, line: &Unconnected) -> String {
        let show = |id: &ItemId| match self.kind(id) {
            Some(kind) => format!("{kind:?} {id}"),
            None => id.to_string(),
        };
        let (from, to) = (line.from, line.to);
        format!(
            "{} at {} to {} at {}",
            show(&from.id),
            place(from.pos),
            show(&to.id),
            place(to.pos)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::workspace_root;

    /// A check left out of the list would run, and slow the run down.
    #[test]
    fn the_project_names_each_of_kicads_checks() {
        let path = workspace_root().join("vendor/kicad/pcbnew/drc/drc_item.cpp");
        let source = fs::read_to_string(path).expect("KiCad's source is in vendor/kicad");
        let mut theirs: Vec<&str> = source
            .split("wxT( \"")
            .filter_map(|rest| rest.split_once("\" ) );"))
            .map(|(key, _)| key)
            .filter(|key| key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
            .collect();
        let mut ours: Vec<&str> = [LINES, TRACKS, VIAS].into_iter().chain(IGNORED).collect();
        theirs.sort_unstable();
        ours.sort_unstable();
        assert_eq!(ours, theirs);
    }
}
