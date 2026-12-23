// Ported from KiCad: none (Leadframe's check that random edits leave boards KiCad accepts)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Seeded runs of random commands on a fixed set of corpus boards: pic_programmer, a board
//! with zones and groups, and one with dimensions and text boxes. Each run sends adds, property
//! changes, deletes, every edit action, copy and paste, the board-wide tools, batches, undo and
//! redo, picked from the items the board holds at that step, then saves.
//!
//! - `seeded_runs_stay_consistent`: after every step, the connectivity engine and the query
//!   indices equal ones built from scratch, and every kind of command was taken at least once
//!   on every board. A refusal (`invalid_argument` for a locked item, say) is a normal outcome;
//!   any other error fails the run.
//! - `kicad_accepts_the_result`: `kicad-cli pcb upgrade` on a copy of each saved board warns of
//!   nothing and writes back the same bytes. Where KiCad's load rewrites what its own edits
//!   leave (a negative text angle after a mirror, a rectangle whose corners a flip swapped),
//!   KiCad's resave must equal Leadframe's read and write of its save instead, and the test
//!   says so. It needs `kicad-cli` (see
//!   `lf_conformance::oracle::find_cli`); without one it prints a message and passes, unless
//!   `LEADFRAME_REQUIRE_ORACLE` is set.
//!
//! A run is 300 commands on each board; `RANDOM_EDITS=3000` runs a longer one. The picks follow
//! the board's file order and the seed, but the UUIDs new items get are random, so a later
//! pick can differ between runs where it orders by UUID.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::OnceLock;
use std::time::Instant;

use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardChild, BoardItem, ItemId};
use lf_commit::Origin;
use lf_conformance::compare::{Outcome, diff};
use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{
    REQUIRE_ORACLE_VAR, cli_version, find_cli_from_env, require_oracle_from_env,
};
use lf_connectivity::Connectivity;
use serde_json::{Value, json};

/// The boards, each with its seed.
const BOARDS: [(&str, u64); 3] = [
    // Footprints, tracks and vias, some locked.
    (
        "vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb",
        0x5eed_1501,
    ),
    // Zones and groups.
    (
        "vendor/kicad/qa/data/pcbnew/issue22316/issue22316.kicad_pcb",
        0x5eed_1502,
    ),
    // Dimensions, text boxes, a table and locked items.
    (
        "vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb",
        0x5eed_1503,
    ),
];

const DEFAULT_STEPS: usize = 300;

/// Every kind of command a run sends. Each must be taken at least once on each board.
const KINDS: &[&str] = &[
    "add_items",
    "set_properties",
    "delete_items",
    "undo",
    "redo",
    "batch",
    "move_items",
    "move_items_to",
    "rotate_items",
    "flip_items",
    "mirror_items",
    "duplicate_items",
    "align_items",
    "distribute_items",
    "position_relative",
    "swap_positions",
    "swap_pad_nets",
    "justify_text",
    "group_items",
    "ungroup",
    "copy_items",
    "paste",
    "edit_tracks_and_vias",
    "edit_text_and_graphics",
    "cleanup_tracks_and_vias",
    "remove_unused_pads",
    "change_track_width",
    "change_track_layer",
    "rename_net",
    "delete_net",
];

/// Kinds a batch may hold, as `v0.md` lists them.
const BATCHABLE: &[&str] = &[
    "add_items",
    "set_properties",
    "delete_items",
    "move_items",
    "move_items_to",
    "rotate_items",
    "flip_items",
    "mirror_items",
    "duplicate_items",
    "align_items",
    "distribute_items",
    "position_relative",
    "swap_positions",
    "swap_pad_nets",
    "justify_text",
    "group_items",
    "ungroup",
    "edit_tracks_and_vias",
    "edit_text_and_graphics",
    "remove_unused_pads",
    "change_track_width",
    "change_track_layer",
    "rename_net",
    "delete_net",
];

fn steps() -> usize {
    std::env::var("RANDOM_EDITS")
        .ok()
        .map(|v| {
            v.parse()
                .unwrap_or_else(|_| panic!("RANDOM_EDITS={v} isn't a number"))
        })
        .unwrap_or(DEFAULT_STEPS)
}

/// A small, repeatable source of numbers (a 64-bit LCG, as `lf-wasm`'s replica test uses).
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        assert!(n > 0);
        (self.next() % n as u64) as usize
    }

    /// True one time in `n`.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    /// Between `lo` and `hi`, in steps of a hundredth.
    fn mm(&mut self, lo: f64, hi: f64) -> f64 {
        let steps = ((hi - lo) * 100.0).round() as u64;
        lo + (self.next() % (steps + 1)) as f64 / 100.0
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        (!items.is_empty()).then(|| &items[self.below(items.len())])
    }

    /// Up to `most` different items, at least `least` if there are that many.
    fn some<T: Clone>(&mut self, items: &[T], least: usize, most: usize) -> Vec<T> {
        let want = (least + self.below(most - least + 1)).min(items.len());
        let mut left: Vec<T> = items.to_vec();
        let mut chosen = Vec::with_capacity(want);
        for _ in 0..want {
            chosen.push(left.remove(self.below(left.len())));
        }
        chosen
    }

    /// The order to try the kinds in for one round: each once, shuffled.
    fn round(&mut self) -> Vec<&'static str> {
        let mut kinds: Vec<&'static str> = KINDS.to_vec();
        for i in (1..kinds.len()).rev() {
            kinds.swap(i, self.below(i + 1));
        }
        kinds
    }
}

/// What the board holds at a step, as UUIDs in file order.
#[derive(Default)]
struct Items {
    /// Top-level items of every kind.
    top: Vec<String>,
    footprints: Vec<String>,
    /// Tracks, arcs and vias.
    copper: Vec<String>,
    tracks: Vec<String>,
    vias: Vec<String>,
    pads: Vec<String>,
    /// Each footprint's pads.
    footprint_pads: Vec<Vec<String>>,
    /// Pads on a net.
    net_pads: Vec<String>,
    /// Board text, text boxes and footprint fields.
    texts: Vec<String>,
    groups: Vec<String>,
    nets: Vec<String>,
}

impl Items {
    fn of(board: &Board) -> Items {
        let mut items = Items::default();
        for child in &board.children {
            let BoardChild::Item(id) = child else {
                continue;
            };
            let Some(item) = board.item(id) else {
                continue;
            };
            let uuid = id.to_string();
            items.top.push(uuid.clone());
            match item {
                BoardItem::Footprint(fp) => {
                    items.footprints.push(uuid);
                    items
                        .footprint_pads
                        .push(fp.pads.iter().map(ItemId::to_string).collect());
                    for pad in &fp.pads {
                        items.pads.push(pad.to_string());
                        if board.item(pad).and_then(BoardItem::net).is_some() {
                            items.net_pads.push(pad.to_string());
                        }
                    }
                    items.texts.extend(fp.fields.iter().map(ItemId::to_string));
                }
                BoardItem::Track(_) | BoardItem::Arc(_) => {
                    items.copper.push(uuid.clone());
                    items.tracks.push(uuid);
                }
                BoardItem::Via(_) => {
                    items.copper.push(uuid.clone());
                    items.vias.push(uuid);
                }
                BoardItem::Text(_) | BoardItem::TextBox(_) => items.texts.push(uuid),
                BoardItem::Group(_) => items.groups.push(uuid),
                _ => {}
            }
        }
        items.nets = board
            .nets
            .iter()
            .map(|n| n.name.clone())
            .filter(|n| !n.is_empty())
            .collect();
        items
    }
}

/// The page box the edits stay in: the board outline's, in mm.
#[derive(Clone, Copy)]
struct Area {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Area {
    fn point(&self, n: &mut Numbers) -> (f64, f64) {
        (n.mm(self.x0, self.x1), n.mm(self.y0, self.y1))
    }
}

fn agent() -> Origin {
    Origin::Agent {
        client: "random-edits".into(),
    }
}

fn run(ws: &mut Workspace, command: Command) -> Result<Value, ApiError> {
    ws.execute(Envelope::new(command), agent()).map(|(v, _)| v)
}

fn command(value: Value) -> Command {
    serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("{value}: {e}"))
}

/// One board's run: the commands it sends, and what it saves.
struct Run<'a> {
    ws: Workspace,
    n: Numbers,
    area: Area,
    /// Clipboard text from the last copy, for the paste that follows.
    clipboard: Option<String>,
    /// Taken and refused, by kind.
    counts: BTreeMap<&'static str, (usize, usize)>,
    renamed: usize,
    file: &'a str,
    /// Every command sent, one JSON line each, so a failing run can be replayed.
    log: std::fs::File,
}

impl Run<'_> {
    fn board(&self) -> &Board {
        &self.ws.documents()[0].board
    }

    /// The command of this kind, built from what the board holds now; `None` when the board
    /// holds nothing it could act on.
    fn build(&mut self, kind: &str) -> Option<Value> {
        if kind == "batch" {
            let mut commands = Vec::new();
            for _ in 0..2 + self.n.below(2) {
                let inner = BATCHABLE[self.n.below(BATCHABLE.len())];
                if let Some(c) = self.build(inner) {
                    commands.push(c);
                }
            }
            return Some(json!({"command": "batch", "commands": commands}));
        }
        let items = Items::of(self.board());
        let clipboard = self.clipboard.clone();
        let Run {
            n, area, renamed, ..
        } = self;
        let area = *area;
        let grid = |n: &mut Numbers| n.one_in(2).then_some(0.1);
        let movable = |n: &mut Numbers, most: usize| -> Vec<String> {
            // Mostly footprints and copper, which carry the nets, with any top-level item.
            let mut pool = items.footprints.clone();
            pool.extend(items.copper.iter().cloned());
            if n.one_in(2) {
                pool.extend(items.top.iter().cloned());
            }
            n.some(&pool, 1, most)
        };
        let value = match kind {
            "add_items" => {
                let (x, y) = area.point(n);
                let layer = if n.one_in(2) { "F.Cu" } else { "B.Cu" };
                let track = json!({"kind": "track", "properties": {
                    "Start X": x, "Start Y": y, "End X": x + n.mm(-5.0, 5.0),
                    "End Y": y + n.mm(-5.0, 5.0), "Layer": layer, "Width": n.mm(0.1, 0.5)}});
                let item = match n.below(4) {
                    0 => track,
                    1 => json!({"kind": "via", "properties": {"Position X": x, "Position Y": y}}),
                    2 => json!({"kind": "shape", "properties": {
                        "Start X": x, "Start Y": y, "End X": x + n.mm(1.0, 8.0), "End Y": y,
                        "Layer": "F.SilkS"}}),
                    _ => json!({"kind": "text", "properties": {
                        "Text": format!("T{}", n.below(1000)), "Position X": x, "Position Y": y}}),
                };
                let mut new = vec![item];
                if n.one_in(3) {
                    new.push(track_from(n, area));
                }
                json!({"command": "add_items", "items": new})
            }
            "set_properties" => {
                let (ids, properties) = match n.below(5) {
                    0 => (
                        n.some(&items.tracks, 1, 3),
                        json!({"Width": n.mm(0.1, 0.6)}),
                    ),
                    1 => (n.some(&items.top, 1, 2), json!({"Locked": n.one_in(2)})),
                    2 => {
                        let net = n.pick(&items.nets).cloned()?;
                        (n.some(&items.copper, 1, 2), json!({"Net": net}))
                    }
                    3 => {
                        let angle = [0, 90, 180, 270, 45][n.below(5)];
                        (
                            n.some(&items.footprints, 1, 1),
                            json!({"Orientation": angle}),
                        )
                    }
                    _ => (
                        n.some(&items.footprints, 1, 2),
                        json!({"Position X": area.point(n).0}),
                    ),
                };
                if ids.is_empty() {
                    return None;
                }
                json!({"command": "set_properties", "ids": ids, "properties": properties,
                       "include_locked": n.one_in(4)})
            }
            "delete_items" => {
                let pool = match n.below(3) {
                    0 => &items.copper,
                    1 => &items.pads,
                    _ => &items.top,
                };
                let ids = n.some(pool, 1, 2);
                if ids.is_empty() {
                    return None;
                }
                json!({"command": "delete_items", "ids": ids, "include_locked": n.one_in(4)})
            }
            "undo" => json!({"command": "undo"}),
            "redo" => json!({"command": "redo"}),
            "move_items" => {
                let ids = movable(n, 3);
                json!({"command": "move_items", "ids": ids, "dx": n.mm(-5.0, 5.0),
                       "dy": n.mm(-5.0, 5.0), "include_locked": n.one_in(4)})
            }
            "move_items_to" => {
                let ids = movable(n, 3);
                let (x, y) = area.point(n);
                json!({"command": "move_items_to", "ids": ids, "x": x, "y": y,
                       "include_locked": n.one_in(4)})
            }
            "rotate_items" => {
                let ids = movable(n, 3);
                let angle = [90.0, -90.0, 180.0, 45.0, 30.0][n.below(5)];
                let mut c = json!({"command": "rotate_items", "ids": ids, "angle": angle,
                                   "include_locked": n.one_in(4)});
                if let Some(g) = grid(n) {
                    c["grid"] = json!(g);
                }
                if n.one_in(4) {
                    c["about"] = json!("anchor");
                }
                c
            }
            "flip_items" => {
                let ids = movable(n, 3);
                let direction = if n.one_in(3) {
                    "top_bottom"
                } else {
                    "left_right"
                };
                let mut c = json!({"command": "flip_items", "ids": ids, "direction": direction,
                                   "include_locked": n.one_in(4)});
                if let Some(g) = grid(n) {
                    c["grid"] = json!(g);
                }
                c
            }
            "mirror_items" => {
                // Footprints are skipped, so lean on the rest.
                let ids = n.some(&items.top, 1, 3);
                let direction = if n.one_in(2) {
                    "horizontal"
                } else {
                    "vertical"
                };
                let mut c = json!({"command": "mirror_items", "ids": ids,
                                   "direction": direction, "include_locked": n.one_in(4)});
                if let Some(g) = grid(n) {
                    c["grid"] = json!(g);
                }
                c
            }
            "duplicate_items" => {
                let ids = movable(n, 2);
                json!({"command": "duplicate_items", "ids": ids, "dx": n.mm(-10.0, 10.0),
                       "dy": n.mm(-10.0, 10.0), "include_locked": n.one_in(4)})
            }
            "align_items" => {
                let ids = movable(n, 4);
                let to = ["top", "bottom", "left", "right", "center_x", "center_y"][n.below(6)];
                json!({"command": "align_items", "ids": ids, "to": to,
                       "include_locked": n.one_in(4)})
            }
            "distribute_items" => {
                let ids = n.some(&items.footprints, 3, 5);
                let by = [
                    "horizontal_centers",
                    "horizontal_gaps",
                    "vertical_centers",
                    "vertical_gaps",
                ][n.below(4)];
                json!({"command": "distribute_items", "ids": ids, "by": by,
                       "include_locked": n.one_in(4)})
            }
            "position_relative" => {
                let ids = movable(n, 2);
                let (reference, (x, y)) = match n.below(3) {
                    0 => ("origin".to_string(), area.point(n)),
                    1 => ("grid_origin".to_string(), area.point(n)),
                    _ => (
                        n.pick(&items.pads).cloned()?,
                        (n.mm(-5.0, 5.0), n.mm(-5.0, 5.0)),
                    ),
                };
                json!({"command": "position_relative", "ids": ids, "reference": reference,
                       "dx": x, "dy": y, "include_locked": n.one_in(4)})
            }
            "swap_positions" => {
                let pool = if n.one_in(4) {
                    &items.vias
                } else {
                    &items.footprints
                };
                let ids = n.some(pool, 2, 3);
                json!({"command": "swap_positions", "ids": ids, "include_locked": n.one_in(4)})
            }
            "swap_pad_nets" => {
                // Two pads of one footprint most of the time, as the tool is used.
                let ids = if n.one_in(3) {
                    n.some(&items.net_pads, 2, 2)
                } else {
                    let pads = n.pick(&items.footprint_pads)?;
                    n.some(pads, 2, 2)
                };
                json!({"command": "swap_pad_nets", "ids": ids, "include_locked": n.one_in(4)})
            }
            "justify_text" => {
                let ids = n.some(&items.texts, 1, 3);
                let justify = ["left", "center", "right"][n.below(3)];
                json!({"command": "justify_text", "ids": ids, "justify": justify,
                       "include_locked": n.one_in(4)})
            }
            "group_items" => {
                let ids = n.some(&items.top, 2, 3);
                let mut c = json!({"command": "group_items", "ids": ids});
                if n.one_in(2) {
                    c["name"] = json!(format!("g{}", n.below(100)));
                }
                c
            }
            "ungroup" => {
                let ids = n.some(&items.groups, 1, 1);
                if ids.is_empty() {
                    return None;
                }
                json!({"command": "ungroup", "ids": ids, "include_locked": n.one_in(4)})
            }
            "copy_items" => {
                let ids = movable(n, 3);
                let mut c = json!({"command": "copy_items", "ids": ids});
                if n.one_in(2) {
                    let (x, y) = area.point(n);
                    c["x"] = json!(x);
                    c["y"] = json!(y);
                }
                c
            }
            "paste" => {
                let text = clipboard?;
                let (x, y) = area.point(n);
                let references = ["unique", "keep", "remove"][n.below(3)];
                json!({"command": "paste", "text": text, "x": x, "y": y,
                       "references": references, "clear_nets": n.one_in(4)})
            }
            "edit_tracks_and_vias" => {
                let mut filter = json!({});
                match n.below(3) {
                    0 => filter["net"] = json!(n.pick(&items.nets).cloned()?),
                    1 => filter["layer"] = json!(if n.one_in(2) { "F.Cu" } else { "B.Cu" }),
                    _ => {}
                }
                let set = match n.below(3) {
                    0 => json!("net_class"),
                    1 => json!({"track_width": n.mm(0.15, 0.6)}),
                    _ => {
                        let size = n.mm(0.6, 1.2);
                        json!({"via_size": size, "via_drill": (size / 2.0 * 100.0).round() / 100.0})
                    }
                };
                json!({"command": "edit_tracks_and_vias", "filter": filter, "set": set,
                       "include_locked": n.one_in(4)})
            }
            "edit_text_and_graphics" => {
                let filter = match n.below(4) {
                    0 => json!({"references": true}),
                    1 => json!({"values": true, "layer": "F.Fab"}),
                    2 => json!({"board_graphics": true}),
                    _ => json!({"board_text": true, "board_dimensions": true}),
                };
                let set = match n.below(3) {
                    0 => json!("layer_defaults"),
                    1 => {
                        let size = n.mm(0.8, 1.5);
                        json!({"text_width": size, "text_height": size})
                    }
                    _ => json!({"line_width": n.mm(0.1, 0.3)}),
                };
                json!({"command": "edit_text_and_graphics", "filter": filter, "set": set,
                       "include_locked": n.one_in(4)})
            }
            "cleanup_tracks_and_vias" => {
                json!({"command": "cleanup_tracks_and_vias", "dry_run": n.one_in(3),
                       "delete_tracks_in_pads": n.one_in(2)})
            }
            "remove_unused_pads" => {
                let mode = ["keep_start_end", "remove_all", "restore"][n.below(3)];
                let mut c = json!({"command": "remove_unused_pads", "mode": mode,
                                   "include_locked": n.one_in(4)});
                if n.one_in(2) {
                    let mut ids = n.some(&items.vias, 0, 2);
                    ids.extend(n.some(&items.footprints, 0, 2));
                    if !ids.is_empty() {
                        c["ids"] = json!(ids);
                    }
                }
                c
            }
            "change_track_width" => {
                let ids = n.some(&items.copper, 1, 3);
                json!({"command": "change_track_width", "ids": ids,
                       "include_locked": n.one_in(4)})
            }
            "change_track_layer" => {
                let ids = n.some(&items.tracks, 1, 3);
                let direction = if n.one_in(2) { "next" } else { "previous" };
                json!({"command": "change_track_layer", "ids": ids, "direction": direction,
                       "include_locked": n.one_in(4)})
            }
            "rename_net" => {
                let net = n.pick(&items.nets).cloned()?;
                *renamed += 1;
                json!({"command": "rename_net", "net": net,
                       "name": format!("RENAMED_{renamed}")})
            }
            "delete_net" => {
                let net = n.pick(&items.nets).cloned()?;
                json!({"command": "delete_net", "net": net, "include_locked": n.one_in(2)})
            }
            other => panic!("no builder for {other}"),
        };
        Some(value)
    }

    /// Sends one command of this kind and records what came of it.
    fn step(&mut self, kind: &'static str) -> Option<String> {
        if kind == "undo" && !self.ws.documents()[0].history.can_undo() {
            return None;
        }
        if kind == "redo" && !self.ws.documents()[0].history.can_redo() {
            return None;
        }
        let value = self.build(kind)?;
        let what = short(&value);
        writeln!(self.log, "{value}").unwrap();
        let result = run(&mut self.ws, command(value));
        let counts = self.counts.entry(kind).or_default();
        match result {
            Ok(result) => {
                counts.0 += 1;
                if kind == "copy_items" {
                    self.clipboard = result["text"].as_str().map(str::to_string);
                }
            }
            Err(e) => {
                counts.1 += 1;
                let normal = matches!(
                    e.code,
                    ErrorCode::InvalidArgument | ErrorCode::Unsupported | ErrorCode::BatchFailed
                );
                assert!(
                    normal,
                    "{}: {what} failed with {}: {}",
                    self.file, e.code, e.message
                );
                if e.code == ErrorCode::BatchFailed {
                    assert!(
                        !e.message.contains("internal"),
                        "{}: {what}: {}",
                        self.file,
                        e.message
                    );
                }
            }
        }
        Some(what)
    }
}

/// A loose track somewhere in the area.
fn track_from(n: &mut Numbers, area: Area) -> Value {
    let (x, y) = area.point(n);
    json!({"kind": "track", "properties": {
        "Start X": x, "Start Y": y, "End X": x + n.mm(-3.0, 3.0), "End Y": y + n.mm(-3.0, 3.0),
        "Layer": "F.Cu"}})
}

/// A command shortened for messages: a paste's text is long.
fn short(value: &Value) -> String {
    let mut value = value.clone();
    if let Some(text) = value.get_mut("text") {
        *text = json!("…");
    }
    let s = value.to_string();
    if s.len() > 400 {
        format!("{}…", &s[..400])
    } else {
        s
    }
}

/// Fails unless the board's connectivity engine and indices equal ones built from scratch,
/// as `lf-api`'s connectivity tests check them.
#[track_caller]
fn assert_fresh(ws: &Workspace, what: &str) {
    let doc = &ws.documents()[0];
    let board = &doc.board;
    assert!(
        board.check_indices(),
        "{what}: the board's indices aren't a fresh build's"
    );
    let mut engine = doc.connectivity().clone();
    engine.refresh_unconnected(board);
    let mut copy = board.clone();
    let (mut fresh, spread) = Connectivity::load(&mut copy);
    fresh.refresh_unconnected(&copy);
    assert!(spread.is_empty(), "{what}: a fresh load spreads {spread:?}");
    assert_eq!(
        engine.node_order(),
        fresh.node_order(),
        "{what}: the nodes are not in a fresh build's order"
    );
    if engine != fresh {
        let difference = engine.difference(&fresh, board);
        panic!("{what}: the engines differ: {difference:?}");
    }
    let inspector = doc.inspector();
    let fresh = lf_inspect::Inspector::with_text_variables(
        board,
        doc.connectivity().flashing(),
        inspector.net_settings().clone(),
        inspector.text_variables().clone(),
    );
    let differences = inspector.differences(&fresh);
    assert!(
        differences.is_empty(),
        "{what}: the query index is not a fresh build's: {differences:?}"
    );
}

/// What one board's run came to.
struct BoardRun {
    file: String,
    saved: PathBuf,
    counts: BTreeMap<&'static str, (usize, usize)>,
    commands: usize,
    seconds: f64,
}

fn scratch_for(file: &str) -> PathBuf {
    let stem = Path::new(file).file_stem().unwrap().to_str().unwrap();
    let dir = workspace_root().join("target/tmp/random-edits").join(stem);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let source = workspace_root().join(file);
    std::fs::copy(&source, dir.join(source.file_name().unwrap())).unwrap();
    let project = source.with_extension("kicad_pro");
    if project.is_file() {
        std::fs::copy(&project, dir.join(project.file_name().unwrap())).unwrap();
    }
    dir
}

/// Runs the commands on one board, checking after each, and saves.
fn run_board(file: &str, seed: u64, steps: usize) -> BoardRun {
    let started = Instant::now();
    let dir = scratch_for(file);
    let name = Path::new(file).file_name().unwrap().to_str().unwrap();
    let mut ws = Workspace::new(&dir);
    let opened = run(&mut ws, Command::OpenBoard { path: name.into() })
        .unwrap_or_else(|e| panic!("{file}: {e:?}"));
    assert_eq!(opened["lossless_save"], true, "{file}: {opened}");
    let summary = run(&mut ws, Command::BoardSummary).unwrap();
    let outline = &summary["outline_bbox_mm"];
    let mm = |v: &Value| v.as_f64().unwrap_or_else(|| panic!("{file}: {summary}"));
    let area = Area {
        x0: mm(&outline["x_min"]),
        y0: mm(&outline["y_min"]),
        x1: mm(&outline["x_max"]),
        y1: mm(&outline["y_max"]),
    };
    assert_fresh(&ws, &format!("{file}: opened"));
    let mut run_ = Run {
        ws,
        n: Numbers(seed),
        area,
        clipboard: None,
        counts: BTreeMap::new(),
        renamed: 0,
        file,
        log: std::fs::File::create(dir.join("commands.jsonl")).unwrap(),
    };
    let mut sent = 0;
    'rounds: while sent < steps {
        for kind in run_.n.round() {
            if sent >= steps {
                break 'rounds;
            }
            // A paste follows the copy, and a redo the undo, most of the time: any other
            // edit in between clears the redo.
            let next = match kind {
                "copy_items" => "paste",
                "undo" => "redo",
                _ => "",
            };
            let follow = !next.is_empty() && run_.n.below(3) > 0;
            let Some(what) = run_.step(kind) else {
                continue;
            };
            sent += 1;
            assert_fresh(&run_.ws, &format!("{file}: step {sent}, {what}"));
            if follow
                && sent < steps
                && let Some(what) = run_.step(next)
            {
                sent += 1;
                assert_fresh(&run_.ws, &format!("{file}: step {sent}, {what}"));
            }
        }
    }
    let saved = run(&mut run_.ws, Command::Save { force: false });
    assert!(saved.is_ok(), "{file}: the save failed: {saved:?}");
    BoardRun {
        file: file.to_string(),
        saved: dir.join(name),
        counts: run_.counts,
        commands: sent,
        seconds: started.elapsed().as_secs_f64(),
    }
}

/// Each board's run, made once for both tests. The boards run side by side.
fn outcomes() -> &'static [BoardRun] {
    static OUTCOMES: OnceLock<Vec<BoardRun>> = OnceLock::new();
    OUTCOMES.get_or_init(|| {
        let steps = steps();
        std::thread::scope(|scope| {
            let runs: Vec<_> = BOARDS
                .iter()
                .map(|(file, seed)| scope.spawn(move || run_board(file, *seed, steps)))
                .collect();
            runs.into_iter()
                .map(|run| run.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                .collect()
        })
    })
}

#[test]
fn seeded_runs_stay_consistent() {
    for outcome in outcomes() {
        let mut lines = Vec::new();
        let mut never = Vec::new();
        for kind in KINDS {
            let (taken, refused) = outcome.counts.get(kind).copied().unwrap_or_default();
            lines.push(format!("{kind} {taken}/{}", taken + refused));
            if taken == 0 {
                never.push(*kind);
            }
        }
        println!(
            "{}: {} commands in {:.1} s; taken/sent: {}",
            outcome.file,
            outcome.commands,
            outcome.seconds,
            lines.join(", ")
        );
        assert!(
            never.is_empty(),
            "{}: no {never:?} was taken; the run checks too little",
            outcome.file
        );
    }
}

#[test]
fn kicad_accepts_the_result() {
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!("skipped: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)");
        return;
    };
    println!("oracle: {}", cli_version(&cli).unwrap());
    let mut failures = Vec::new();
    for outcome in outcomes() {
        let saved = std::fs::read_to_string(&outcome.saved).unwrap();
        let work = outcome.saved.with_file_name("kicad");
        std::fs::create_dir_all(&work).unwrap();
        let copy = work.join(outcome.saved.file_name().unwrap());
        std::fs::write(&copy, &saved).unwrap();
        let upgrade = Process::new(&cli)
            .args(["pcb", "upgrade", "--force"])
            .arg(&copy)
            .env("TMPDIR", &work)
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&upgrade.stdout),
            String::from_utf8_lossy(&upgrade.stderr)
        );
        if !upgrade.status.success() {
            failures.push(format!("{}: kicad-cli failed: {said}", outcome.file));
            continue;
        }
        let warnings: Vec<&str> = said
            .lines()
            .filter(|l| {
                let l = l.to_lowercase();
                l.contains("warning") || l.contains("error")
            })
            .collect();
        if !warnings.is_empty() {
            failures.push(format!("{}: kicad-cli warns: {warnings:?}", outcome.file));
        }
        let resaved = std::fs::read_to_string(&copy).unwrap();
        if resaved == saved {
            continue;
        }
        // KiCad's load rewrites some of what its own edits leave, such as a negative text
        // angle after a mirror or a rectangle whose corners a flip swapped, so its resave of
        // such a file differs from the file. Leadframe saves what KiCad's edit saves, and its
        // reader rewrites the same things, so a read and a write of its save give KiCad's
        // resave.
        let reread = lf_pcb_io::read_board(&saved)
            .map_err(|e| e.to_string())
            .and_then(|board| lf_pcb_io::save_board(&board).map_err(|e| e.to_string()));
        match reread {
            Ok(rewritten) if rewritten == resaved => {
                if let Outcome::Fail {
                    first_diff_line, ..
                } = diff(&resaved, &saved)
                {
                    println!(
                        "{}: KiCad's load rewrites the save, first at line {first_diff_line}, \
                         as Leadframe's does",
                        outcome.file
                    );
                }
            }
            Ok(rewritten) => {
                let Outcome::Fail {
                    first_diff_line,
                    expected,
                    actual,
                } = diff(&resaved, &rewritten)
                else {
                    unreachable!()
                };
                failures.push(format!(
                    "{}: KiCad's resave differs from Leadframe's save, read and written again, \
                     at line {first_diff_line}\nKiCad:\n{expected}Leadframe:\n{actual}",
                    outcome.file
                ));
            }
            Err(e) => failures.push(format!(
                "{}: Leadframe can't read its save: {e}",
                outcome.file
            )),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
