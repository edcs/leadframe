// Ported from KiCad: none (Leadframe's public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands of interface v0.
//!
//! Each variant's doc comment is the description agents see for it (it becomes the MCP tool
//! description), so it says in a few short sentences what the command does, its key arguments
//! and its errors. Every description is sent on every `tools/list`, so they stay short: at most
//! 600 characters each and 8 KB in all. The detail lives in `interface/v0.md`.

use std::collections::BTreeMap;

use lf_inspect::{Area, Frame};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::result::{FootprintModel, LibraryScope, PadStack, ZoneSettings};

/// One command of the public interface, tagged by `command`.
/// The most commands a `batch` may hold.
pub const MAX_BATCH_STEPS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Open a `.kicad_pcb` in the workspace; `path` is relative to it. Returns the `board` handle,
    /// the revision and `lossless_save`. Errors: `not_found`, `invalid_argument`, `io`.
    OpenBoard {
        /// The board file, relative to the workspace directory.
        path: String,
    },
    /// List the open boards with their handles, revisions and unsaved state.
    ListOpen,
    /// Summarise the board: layers, Edge.Cuts box, item counts, nets, missing connections, origins
    /// and revision. Positions in mm, in the `frame`.
    BoardSummary,
    /// List the footprints: UUID, reference, value, library ID, position, rotation, side and box,
    /// in mm in the `frame`. `filter` matches reference, value or library ID, ignoring case.
    ListFootprints {
        /// Case-insensitive text to look for in the reference, value or library ID.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
    },
    /// Describe one item by UUID or unique reference: kind, owner, S-expression, `geometry` and
    /// `properties` as KiCad's panel lists them, in mm in the `frame`. A footprint adds fields
    /// and pads; `include_fill` a zone's fill. Errors: `not_found`, `ambiguous_ref`.
    GetItem {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// Include a zone's filled areas, layer by layer, in its geometry. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_fill: Option<bool>,
    },
    /// Move a footprint's anchor to (`x`, `y`) in mm in the `frame` (not a delta); its children
    /// follow. Errors: `not_found`, `ambiguous_ref`, `invalid_argument`,
    /// `unsupported`, `revision_mismatch`.
    MoveFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The anchor's X in millimetres, in the request's frame.
        x: f64,
        /// The anchor's Y in millimetres, in the request's frame.
        y: f64,
    },
    /// Turn a footprint about its anchor to the absolute `angle`, in degrees counter-clockwise.
    /// Errors: as `move_footprint`.
    RotateFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The orientation in degrees, counter-clockwise.
        angle: f64,
    },
    /// Move a group and all its members by (`dx`, `dy`) in mm: a delta in the `frame`. `id` is a
    /// UUID or a unique name. Errors: `not_found`, `invalid_argument`, `unsupported`,
    /// `revision_mismatch`.
    MoveGroup {
        /// A group's UUID or its name. A name that several groups share is
        /// `invalid_argument`; use the UUID.
        id: String,
        /// The shift along X in millimetres, in the request's frame.
        dx: f64,
        /// The shift along Y in millimetres, in the request's frame.
        dy: f64,
    },
    /// Apply up to 1000 edit commands (not `undo` or `redo`) as one revision and one undo step.
    /// If one fails, none applies: `batch_failed` with `failed_index`.
    Batch {
        /// The commands, applied in order: edits only, at most 1000 of them.
        #[schemars(with = "Vec<BatchStep>")]
        commands: Vec<Command>,
        /// The revision the batch expects the board to be at; on the wire it is the
        /// envelope's `expected_revision`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<u64>,
    },
    /// Undo the latest change, whoever made it: agents and browsers share one history. Errors:
    /// `nothing_to_undo`, `revision_mismatch`.
    Undo,
    /// Redo the latest undone change. Errors: `nothing_to_redo`, `revision_mismatch`.
    Redo,
    /// Write the board to its `.kicad_pcb`, and its `.kicad_pro` when KiCad's save would.
    /// Errors: `save_conflict` (`file` changed on disk; `force: true` writes over it),
    /// `lossy_save` (data would be lost), `invalid_argument` (a project from a newer KiCad),
    /// `io`.
    Save {
        /// Write over files that changed on disk.
        #[serde(default)]
        force: bool,
    },
    /// Draw the board as a PNG (1024 px by default). Zoom with `center` and `width_mm` or
    /// `focus`; `highlight` items or a net, draw an `overlay` or the `ratsnest`, set KiCad's view
    /// options. Errors: `invalid_argument`, `not_found`, `ambiguous_ref`, `unsupported`.
    RenderPng {
        /// The board point at the middle of the picture, as `[x, y]` in millimetres in the
        /// envelope's `frame`. Left out, the middle of the board.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<(f64, f64)>,
        /// How many millimetres the picture's width covers, up to 2000. Left out, the whole board
        /// fits.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width_mm: Option<f64>,
        /// The layers to draw, by name (such as `F.Cu` or `Edge.Cuts`); the layers the board
        /// shows by default when left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<Vec<String>>,
        /// The length in pixels of the picture's longer side, 1 to 4096. Default 1024.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        px: Option<u32>,
        /// Items to fit the view to, by UUID or footprint reference: the box around what they
        /// draw, with a margin. `center` and `width_mm` win over it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<Vec<String>>,
        /// Items (`{"ids": [...]}`) or a net (`{"net": "GND"}`) to emphasise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        highlight: Option<Highlight>,
        /// The layer being worked on, by name: drawn on top, and kept bright by
        /// `high_contrast`. Default `F.Cu`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_layer: Option<String>,
        /// How layers other than the active one draw: `normal`, `dimmed` or `hidden`. `true`
        /// means `dimmed` and `false` means `normal`. Default `normal`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        high_contrast: Option<HighContrast>,
        /// See the board from the back, mirrored left to right. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_back: Option<bool>,
        /// How zone fills draw. Default `filled`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zone_display: Option<ZoneDisplay>,
        /// Show pad numbers and net names where they fit. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net_names: Option<bool>,
        /// Shapes to draw over the board, in the envelope's `frame`: at most 2000.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overlay: Option<Vec<OverlayShape>>,
        /// Draw the ratsnest: a line for each missing connection, as `list_unconnected` lists
        /// them, in KiCad's colour. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ratsnest: Option<bool>,
    },
    /// Find items by `kinds`, `layers`, `nets`, `footprint`, `text` and `area`; every filter given
    /// must match. Gives each item's id, kind, owner, layers, net, position and box in the
    /// `frame`, up to `limit` (500). Errors: `invalid_argument`, `not_found`, `ambiguous_ref`.
    FindItems {
        /// Item kinds: `footprint`, `pad`, `track`, `arc`, `via`, `shape`, `text`, `field`,
        /// `text_box`, `zone`, `point`, `target`, `group`, `generator`, `constraint`,
        /// `drill_chart`, `drill_map`, `barcode`, `reference_image`, `table` or `dimension`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kinds: Option<Vec<String>>,
        /// Layer names, such as `F.Cu` or `B.SilkS`: items on any of them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<Vec<String>>,
        /// Exact net names: items that carry any of these nets.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nets: Option<Vec<String>>,
        /// A footprint, by UUID or by a reference designator only one footprint has: the items
        /// it owns (pads, fields, shapes, ...).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        footprint: Option<String>,
        /// Text that a reference, value, other field or free text contains, ignoring case.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// Items whose shape touches this area, in the envelope's `frame`: a box
        /// `{x_min, y_min, x_max, y_max}` or a circle `{center: {x, y}, radius}`, in
        /// millimetres.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        area: Option<Area>,
        /// The most items to return: 500 by default, at most 10000.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// List the nets by name, with their classes and pad, track and via counts. `net` gives one net
    /// with its pads as `REF.PAD`; `name_contains` filters, ignoring case. Errors: `not_found`.
    ListNets {
        /// One net's exact name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        /// Only the nets whose names contain this text, ignoring case. An empty list is not
        /// an error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name_contains: Option<String>,
    },
    /// Measure from `from` to `to`, each a point `[x, y]` or an item, in mm in the `frame`: rulers
    /// between anchors and box centres, and `gap_mm` between two items' shapes, on `layer` if
    /// given. Errors: `not_found`, `ambiguous_ref`, `invalid_argument`.
    Measure {
        /// The start: `[x, y]` in the frame, or an item's UUID or reference designator.
        from: MeasureEnd,
        /// The end: `[x, y]` in the frame, or an item's UUID or reference designator.
        to: MeasureEnd,
        /// Count only the two items' shapes on this layer for `gap_mm`, by name (such as
        /// `F.Cu`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
    },
    /// Get the closed Edge.Cuts outlines with their cutouts, open runs, box, thickness and holes
    /// (`npth`, `mounting`; `include` adds `pth`, `via`), in the `frame`. Errors:
    /// `invalid_argument`.
    BoardOutline {
        /// Extra hole classes to list: `pth` and `via`. `npth` and `mounting` are always
        /// listed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include: Option<Vec<String>>,
        /// The most holes to return: 500 by default, at most 10000.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        /// How far a flattened arc or curve may stray from the true one, in millimetres.
        /// Default 0.005.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tolerance_mm: Option<f64>,
    },
    /// List the ratsnest's missing connections, by net then shortest: `net`, `length_mm` and two
    /// ends, in the `frame`. Filter by `net` or `footprint`. Errors:
    /// `not_found`, `ambiguous_ref`, `invalid_argument`.
    ListUnconnected {
        /// One net's exact name: only its missing connections.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        /// A footprint, by UUID or by a reference designator only one footprint has: the
        /// missing connections with an end on one of its pads.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        footprint: Option<String>,
        /// The most entries to return: 500 by default, at most 10000.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// List what a pad, track, arc, via, copper shape or zone (UUID or `REF.PAD`) is joined to
    /// through copper, across nets. It doesn't find shorts. `direct` keeps what touches it. Errors:
    /// `not_found`, `ambiguous_ref`, `invalid_argument`.
    ListConnected {
        /// A UUID, or a pad as `REF.PAD`, such as `U3.2`, split at the last dot.
        id: String,
        /// Only what touches the item. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direct: Option<bool>,
        /// Follow no path through a zone. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exclude_zones: Option<bool>,
        /// The most items to return: 500 by default, at most 10000.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// List the properties `get_item` shows and `set_properties` sets, with type, unit, choices and
    /// whether read-only. Give one of `kind` or `id`. Errors: `invalid_argument`, `not_found`,
    /// `ambiguous_ref`.
    DescribeProperties {
        /// A kind of item, such as `via`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        /// A UUID, a footprint's reference designator such as `U3`, or a pad as `REF.PAD`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// Set properties of items by name, as `describe_properties` lists them, with values as
    /// `get_item` gives them. `ids`: UUIDs, references or `REF.PAD`. Locked items need
    /// `include_locked`, new nets `create_nets`. Errors: `invalid_argument`, `not_found`,
    /// `ambiguous_ref`, `unsupported`, `revision_mismatch`.
    SetProperties {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD` such as `U3.2`.
        ids: Vec<String>,
        /// Property names and values, such as `{"Width": 0.25, "Net": "GND"}`.
        properties: BTreeMap<String, serde_json::Value>,
        /// Add a net the board lacks, rather than refuse it. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_nets: Option<bool>,
        /// Change locked items, and the pads of locked footprints. Default false.
        /// `Locked` itself can always be set.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Add items, each a KiCad S-expression (`sexpr`) or a `kind` (track, arc, via, shape, text,
    /// field with `parent`) with `properties` as `set_properties` takes them. New nets need
    /// `create_nets`. Errors:
    /// `invalid_argument`, `unsupported` (outline font not found), `revision_mismatch`.
    AddItems {
        /// The items, in order.
        items: Vec<NewItem>,
        /// Add a net the board lacks, rather than refuse it. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_nets: Option<bool>,
    },
    /// Delete by UUID, reference or `REF.PAD`. Fields hide unless
    /// `remove_fields`; mandatory ones stay. Locks need `include_locked`.
    /// Errors: `invalid_argument`,
    /// `not_found`, `ambiguous_ref`, `unsupported` (tuning pattern), `revision_mismatch`.
    DeleteItems {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD` such as `U3.2`.
        ids: Vec<String>,
        /// Delete locked items, and the pads of locked footprints. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
        /// Remove user fields from their footprints, rather than hide them. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remove_fields: Option<bool>,
    },
    /// Replace a footprint's 3D model list, as the footprint dialog's OK does. `id` is a UUID or
    /// reference; a locked footprint changes too. Errors: `invalid_argument`, `not_found`,
    /// `ambiguous_ref`, `revision_mismatch`.
    SetFootprintModels {
        /// The footprint: a UUID, or a reference designator such as `U3`.
        id: String,
        /// The whole list, in order; empty removes every model.
        models: Vec<FootprintModel>,
    },
    /// Replace a pad's layers and copper shapes, or a via's diameters, as their dialogs' OK
    /// does. `id` is a UUID or `REF.PAD`. A locked item, or a pad of a locked footprint, needs
    /// `include_locked`. KiCad's pad and via checks apply. Errors: `invalid_argument`,
    /// `not_found`, `ambiguous_ref`, `revision_mismatch`.
    SetPadstack {
        /// The pad or via: a UUID, or `REF.PAD` such as `U3.2`.
        id: String,
        /// The whole padstack, as `get_item` gives it.
        padstack: PadStack,
        /// Change a locked item. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Change what a zone's properties dialog edits, as its OK does: only the settings given
    /// change. A locked zone needs `include_locked`. Errors: `invalid_argument` (a setting the
    /// zone's kind hasn't got, a value outside KiCad's limits, a copper thieving zone),
    /// `not_found`, `revision_mismatch`.
    SetZoneSettings {
        /// The zone's UUID.
        id: String,
        /// The settings to change, in the shape `get_item` gives `zone_settings`.
        settings: Box<ZoneSettings>,
        /// Change a locked zone. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Move items by (`dx`, `dy`) in mm, a delta in the `frame`. A group's members go with it,
    /// each item once. Errors: `invalid_argument` (a locked item, a footprint's child),
    /// `not_found`, `ambiguous_ref`, `revision_mismatch`.
    MoveItems {
        /// UUIDs, footprint references such as `U3`, or group or other item UUIDs.
        ids: Vec<String>,
        /// The shift along X in millimetres, in the request's frame.
        dx: f64,
        /// The shift along Y in millimetres, in the request's frame.
        dy: f64,
        /// Move locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Move items so the selection's centre (a lone item's position) lands on (`x`, `y`) in mm
    /// in the `frame`. Errors: as `move_items`.
    MoveItemsTo {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// Where the centre goes: X in millimetres, in the request's frame.
        x: f64,
        /// Where the centre goes: Y in millimetres, in the request's frame.
        y: f64,
        /// Move locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Turn items by `angle` degrees counter-clockwise `about` the selection's centre (default),
    /// the first item's `anchor`, or a point. Errors: as `move_items`.
    RotateItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// The turn in degrees, counter-clockwise.
        angle: f64,
        /// `"centre"` (KiCad's: a lone item's position, else the middle of the items' box),
        /// `"anchor"` (the first item's position) or `{"x", "y"}` in the frame. Default
        /// `"centre"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<About>,
        /// A grid in millimetres to snap the centre of several items to, as the editor snaps
        /// it to its grid. Left out, no snapping.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grid: Option<f64>,
        /// Turn locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Flip items to the other side of the board `about` the selection's centre (default), the
    /// first item's `anchor`, or a point. Errors: as `move_items`, and `unsupported` (an image
    /// that isn't a PNG).
    FlipItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// `"centre"` (KiCad's: a lone item's position, else the middle of the items' box),
        /// `"anchor"` or `{"x", "y"}` in the frame. Default `"centre"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<About>,
        /// `"left_right"` (default, KiCad's setting) or `"top_bottom"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<String>,
        /// A grid in millimetres to snap the centre to. KiCad's flip doesn't snap. Left out,
        /// no snapping.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grid: Option<f64>,
        /// Flip locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Mirror items `horizontally` or `vertically` about the selection's centre, keeping their
    /// layers. Footprints and what can't mirror are left alone and listed in `skipped`.
    /// Errors: as `flip_items`.
    MirrorItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// `"horizontal"` (left to right) or `"vertical"` (top to bottom).
        direction: String,
        /// `"centre"` (default), `"anchor"` or `{"x", "y"}` in the frame.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<About>,
        /// A grid in millimetres to snap the centre of several items to. Left out, no
        /// snapping.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grid: Option<f64>,
        /// Mirror locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Duplicate items as KiCad's Duplicate does, then move the copies by (`dx`, `dy`) mm in
    /// the `frame`. Every copy gets new UUIDs and joins its original's group; references stay as
    /// they are; a pad stands for its footprint; zone names are made unique. Errors:
    /// `invalid_argument` (a locked item, a footprint's field or drawing), `not_found`,
    /// `ambiguous_ref`, `unsupported`, `revision_mismatch`.
    DuplicateItems {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD`.
        ids: Vec<String>,
        /// The copies' shift along X in millimetres, in the request's frame. Default 0.
        #[serde(default)]
        dx: f64,
        /// The copies' shift along Y in millimetres, in the request's frame. Default 0.
        #[serde(default)]
        dy: f64,
        /// Duplicate locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Line items up as KiCad's Align does: `to` is `top`, `bottom`, `left`, `right`,
    /// `center_x` or `center_y`. Each moves so its box's edge or centre meets the extreme item's;
    /// a locked item stays put and is the one aligned to. A pad stands for its footprint, and a
    /// footprint's box leaves out its text. Errors: `invalid_argument` (a group holding a locked
    /// item, a footprint's child that would move, an item with no box), `not_found`,
    /// `ambiguous_ref`, `revision_mismatch`.
    AlignItems {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD`.
        ids: Vec<String>,
        /// `"top"`, `"bottom"`, `"left"`, `"right"`, `"center_x"` or `"center_y"`.
        to: String,
        /// Move locked items like the others, rather than align to them. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Space items out as KiCad's Distribute does: `by` is `horizontal_centers`,
    /// `horizontal_gaps`, `vertical_centers` or `vertical_gaps`. The outer items stay; fewer
    /// than three change nothing. Errors: as `move_items`.
    DistributeItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// `"horizontal_centers"`, `"horizontal_gaps"`, `"vertical_centers"` or
        /// `"vertical_gaps"`.
        by: String,
        /// Move locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Move items as KiCad's Position Relative To does: the selection's anchor (its top-left
    /// footprint's position, else its top-left pad's, else its top-left item's) goes to the
    /// reference's position plus (`dx`, `dy`) mm in the `frame`. A pad moves its footprint.
    /// Errors: as `move_items`.
    PositionRelative {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD`.
        ids: Vec<String>,
        /// An item (UUID, reference or `REF.PAD`), `"origin"` (the request frame's origin) or
        /// `"grid_origin"` (the board's grid origin).
        reference: String,
        /// The offset along X from the reference in millimetres, in the request's frame.
        dx: f64,
        /// The offset along Y from the reference in millimetres, in the request's frame.
        dy: f64,
        /// Move locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Swap items' positions as KiCad's Swap does: each takes the next one's position in the
    /// order named, and the last the first's. Two footprints also trade sides and
    /// orientations; two items of one kind trade layers. A pad stands for its footprint.
    /// Errors: `invalid_argument` (a locked item, a track or another item Swap can't place),
    /// `not_found`, `ambiguous_ref`, `unsupported`, `revision_mismatch`.
    SwapPositions {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD`.
        ids: Vec<String>,
        /// Swap locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Swap pads' nets as KiCad's Swap Pad Nets does: each pad takes the next one's net in the
    /// order named, and the last the first's. The tracks, arcs, vias and copper shapes joined
    /// to a pad on its net follow it; other pads they reach keep their nets. Errors:
    /// `invalid_argument` (not a pad, a locked item, copper that would take two nets),
    /// `not_found`, `ambiguous_ref`, `revision_mismatch`.
    SwapPadNets {
        /// Pads as `REF.PAD`, or their UUIDs.
        ids: Vec<String>,
        /// Change locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Group items as KiCad's Group does: a new group holds them. An item in a group stands
    /// for its top-level group; a locked item makes the group locked. Gives the new group's
    /// UUID in `group`. Errors: `invalid_argument` (a footprint's pad or field, an item that
    /// can't be grouped, fewer than two items), `not_found`, `ambiguous_ref`,
    /// `revision_mismatch`.
    GroupItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// The new group's name. Left out, it has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Ungroup groups as KiCad's Ungroup does: each group goes and its members stay, out of
    /// any group. A locked group is refused unless `include_locked`. Errors: `invalid_argument`
    /// (not a group, a locked group, a name several groups have), `not_found`,
    /// `revision_mismatch`.
    Ungroup {
        /// Groups, by UUID or by a name only one group has.
        ids: Vec<String>,
        /// Ungroup locked groups too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Set texts' horizontal justification as KiCad's Left, Center and Right Justify do: texts,
    /// fields and text boxes take it and keep their positions; other items are left alone.
    /// Errors: `invalid_argument` (a locked item, a bad `justify`), `not_found`,
    /// `ambiguous_ref`, `revision_mismatch`.
    JustifyText {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD`.
        ids: Vec<String>,
        /// `"left"`, `"center"` or `"right"`.
        justify: String,
        /// Justify locked texts too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Copy items as KiCad's Copy does: gives the text KiCad puts on the clipboard in `text`,
    /// which KiCad's Paste and `paste` take. The copies are unlocked and moved so the origin is
    /// (0, 0): the selection's centre (a lone item's position), or (`x`, `y`) in the frame. A
    /// lone footprint's pads lose their nets. Changes nothing and can't go in a batch. Errors:
    /// `invalid_argument` (no items, `x` without `y`), `not_found`, `ambiguous_ref`,
    /// `unsupported` (a footprint's pad, field or drawing).
    CopyItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// The X of the copy's origin in millimetres, in the request's frame. Left out, the
        /// selection's centre.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<f64>,
        /// The Y of the copy's origin, with `x`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<f64>,
    },
    /// Paste clipboard text as KiCad's Paste does, the copy's origin at (`x`, `y`) in the frame.
    /// Every item gets new UUIDs; nets are matched by name, and a net the board lacks is added;
    /// zone names are made unique; footprints lose their paths. `references` is `"unique"`
    /// (default: a reference the board has takes the next free number), `"keep"` or `"remove"`
    /// (`REF**`); `clear_nets` pastes without nets, as Paste Special does. A drill map on a
    /// layer that has one is left out, and a paste left empty changes nothing. Gives the new
    /// items' UUIDs in `added`. Errors: `invalid_argument` (text that isn't KiCad's clipboard,
    /// an item on a layer the board lacks), `unsupported`, `revision_mismatch`.
    Paste {
        /// The clipboard text, as `copy_items` or KiCad's Copy gives it.
        text: String,
        /// Where the copy's origin goes: X in millimetres, in the request's frame.
        x: f64,
        /// Where the copy's origin goes: Y in millimetres, in the request's frame.
        y: f64,
        /// `"unique"` (default), `"keep"` or `"remove"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        references: Option<String>,
        /// Paste every item without a net. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clear_nets: Option<bool>,
        /// Turn the pasted items about (`x`, `y`), in degrees counter-clockwise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<f64>,
        /// Then flip them left to right about (`x`, `y`). Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flip: Option<bool>,
    },
    /// Edit tracks, arcs and vias across the board as KiCad's Edit Track & Via Properties
    /// dialog does. `filter` picks them (all by default); `set` is `"net_class"` (each takes
    /// its net class's width, or via diameter and drill, never below the board's minimums) or
    /// values: `track_width`, `layer` (tracks and arcs), `via_size` and `via_drill` (vias; a
    /// microvia takes its class's microvia size). Lengths are millimetres. Locked items are
    /// left alone and listed in `skipped` unless `include_locked`. Errors: `invalid_argument`
    /// (a net, class or layer the board lacks, a bad size), `not_found`, `ambiguous_ref`,
    /// `revision_mismatch`.
    EditTracksAndVias {
        /// Which tracks, arcs and vias to edit. Left out, all of them.
        #[serde(default)]
        filter: TrackFilter,
        /// `"net_class"`, or the values to set.
        set: TrackEdit,
        /// Edit locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Edit footprint fields and text, board text, graphics and dimensions across the board as
    /// KiCad's Edit Text & Graphics Properties dialog does. `filter` picks them (all by
    /// default); `set` is `"layer_defaults"` (each takes Board Setup's line width and text
    /// style for its layer class) or values: `layer`, `visible` (fields), `line_width`, `font`,
    /// `bold`, `italic`, `text_width`, `text_height`, `text_thickness`, `auto_thickness`,
    /// `keep_upright` and `center_on_footprint` (footprint text). Lengths are millimetres.
    /// Locked items, and outline-font text without a font, are left alone and listed in
    /// `skipped` with the reason. Errors: `invalid_argument` (a layer the board lacks, a bad
    /// size), `not_found`, `ambiguous_ref`, `revision_mismatch`.
    EditTextAndGraphics {
        /// Which items to edit. Left out, all of them.
        #[serde(default)]
        filter: GraphicFilter,
        /// `"layer_defaults"`, or the values to set.
        set: GraphicEdit,
        /// Edit locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Clean up tracks and vias as KiCad's Cleanup Tracks & Vias dialog does, its passes in its
    /// order. Locked items are left alone, as KiCad leaves them. Each cleaned item is listed in
    /// `items` with KiCad's reason; a deleted one leaves its group. With `dry_run` the board is
    /// left as it is, the dialog's Build Changes. Contacts are tested against the stored zone
    /// fills, which Leadframe can't recompute: where KiCad refills zones first, this refuses
    /// while a copper zone with a net is unfilled or its fill is stale, unless
    /// `ignore_zone_fills`. Errors: `invalid_argument`, `revision_mismatch`.
    CleanupTracksAndVias {
        /// Delete tracks and vias connecting different nets. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_shorts: Option<bool>,
        /// Delete vias on through-hole pads and vias stacked on others. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_redundant_vias: Option<bool>,
        /// Delete vias connected on only one layer. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_dangling_vias: Option<bool>,
        /// Merge co-linear tracks, and delete zero-length and duplicate ones. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        merge_segments: Option<bool>,
        /// Delete tracks unconnected at one end. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_dangling: Option<bool>,
        /// Delete tracks fully inside pads. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_tracks_in_pads: Option<bool>,
        /// Clean up against the stored zone fills even when some are missing or stale. Default
        /// false: such a cleanup is refused, as it can delete copper that connects through a
        /// zone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ignore_zone_fills: Option<bool>,
        /// List what would change and change nothing. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dry_run: Option<bool>,
    },
    /// Set which copper layers vias and plated through-hole pads keep where nothing connects,
    /// as KiCad's Remove Unused Pads dialog does. `mode` is `"keep_start_end"` (remove the
    /// unconnected layers but keep the outside ones, the dialog's default), `"remove_all"` or
    /// `"restore"` (all layers back, the dialog's Restore All Layers). Without `ids` it works on
    /// the whole board; with them, on the named vias, pads and footprints' pads. A through via
    /// counts only on a board with more than two copper layers, a blind or buried one only when
    /// it spans more than one layer pair. Locked items are left alone and listed in `skipped`
    /// unless `include_locked`. Errors: `invalid_argument`, `not_found`, `ambiguous_ref`,
    /// `revision_mismatch`.
    RemoveUnusedPads {
        /// UUIDs, footprint references or pads as `REF.PAD`. Left out, the whole board.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ids: Option<Vec<String>>,
        /// Change vias. Default true unless only `pads` is asked for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vias: Option<bool>,
        /// Change plated through-hole pads. Default true unless only `vias` is asked for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pads: Option<bool>,
        /// `"keep_start_end"`, `"remove_all"` or `"restore"`.
        mode: String,
        /// Change locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Give the named tracks and arcs the current track width, and the named vias the current
    /// via size and drill, as KiCad's Change Track Width action does; a microvia takes its net
    /// class's microvia size. The current sizes are Board Setup's with no size picked: the
    /// default net class's. Items that aren't tracks, arcs or vias are listed in `skipped`. A
    /// locked track or via refuses the call unless `include_locked`. Errors:
    /// `invalid_argument`, `not_found`, `ambiguous_ref`, `revision_mismatch`.
    ChangeTrackWidth {
        /// UUIDs of tracks, arcs and vias.
        ids: Vec<String>,
        /// Change locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Move the named tracks and arcs to the next or previous copper layer, as KiCad's Change
    /// Track Layer actions do: every one goes to the layer after (or before) the first named
    /// track's, wrapping round, and gives it in `layer`. Vias stay; items that aren't tracks,
    /// arcs or vias are listed in `skipped`. A locked track or via refuses the call unless
    /// `include_locked`. Errors: `invalid_argument`, `not_found`, `ambiguous_ref`,
    /// `revision_mismatch`.
    ChangeTrackLayer {
        /// UUIDs of tracks, arcs and vias.
        ids: Vec<String>,
        /// `"next"` or `"previous"`.
        direction: String,
        /// Change locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Rename a net, as KiCad's net inspector does: every item on it, locked ones too, takes
    /// the new name, and the net keeps its place. `name` is the whole new name, as the board
    /// holds net names. An empty name, or one a net has already, is refused, as is a name whose
    /// last part after a `/` names a net. Net class assignments by name stay with the old name,
    /// as in KiCad. Errors: `invalid_argument`, `not_found`, `revision_mismatch`.
    RenameNet {
        /// The net's name now.
        net: String,
        /// Its new name.
        name: String,
    },
    /// Delete a net, as KiCad's net inspector does: every item on it is left on no net, and the
    /// net goes. A locked item on the net refuses the call unless `include_locked`. Errors:
    /// `invalid_argument`, `not_found`, `revision_mismatch`.
    DeleteNet {
        /// The net's name.
        net: String,
        /// Change locked items too. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// List the footprint libraries KiCad would load for this board: the global table's rows in
    /// order, then those of the board's `fp-lib-table` that aren't already listed (a project
    /// row hides the global row of the same name), with nested tables expanded in place. Each
    /// row says whether it `loads` and, when it doesn't, why. Reads the tables from disk each
    /// time; changes nothing. With `table`, that table's own rows instead, as Manage Footprint
    /// Libraries shows a tab, and the path variables.
    ListLibraries {
        /// List one table's rows as it holds them: a nested table is one row, and disabled
        /// rows are listed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        table: Option<LibraryScope>,
    },
    /// Read one footprint from a library, without placing it: its description, keywords, pad
    /// counts, the size of its courtyard (or of its pads and shapes when it has none), each pad's
    /// number, shape, type and place in the footprint's own frame, and the `.kicad_mod` file's
    /// text. `library` is a nickname from `list_libraries`. A `library` that isn't in the tables,
    /// one that doesn't load and a `name` the library hasn't got are all `not_found`. Reads the
    /// file from disk each time; changes nothing.
    GetLibraryFootprint {
        /// The library's nickname.
        library: String,
        /// The footprint's name: its file's name without `.kicad_mod`.
        name: String,
    },
    /// Search the footprint libraries as KiCad's footprint chooser does. Each term of `query`
    /// (split at white space) must match a footprint's name, library, keywords or description,
    /// as text, a `*`/`?` wildcard, a `/regex/` or a `key<op>value` comparison; the scores and
    /// the order are the chooser's, without its recently used and already placed groups. An
    /// empty query lists every footprint. Waits for the libraries when they are still being
    /// read. A `library` that isn't in the tables, or doesn't load, is `not_found`; a `limit`
    /// over 1000 is `invalid_argument`. Changes nothing.
    SearchFootprints {
        /// The search terms, as typed in the chooser.
        query: String,
        /// Search only this library, by nickname.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        library: Option<String>,
        /// The most footprints to return: 50 by default, at most 1000.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// Place a footprint from a library as KiCad's Place Footprint does: its anchor at (`x`,
    /// `y`) in the frame, on the front at angle 0, then turned by `angle` degrees
    /// (counter-clockwise) and flipped left to right if `side` is `"back"`, both about the
    /// anchor, as `R` and `F` do while placing. It gets new UUIDs, no pad keeps a net, a
    /// footprint the library stored flipped goes to the front first, and the reference stays
    /// the library's (`REF**`) unless `reference` is given. Board Setup's "apply defaults to
    /// footprints" styles apply. Gives the footprint's UUID first in `added`. Errors:
    /// `not_found` (a library or footprint that isn't there, or a library that doesn't load,
    /// with its reason), `invalid_argument`, `io`, `revision_mismatch`.
    PlaceFootprint {
        /// The library's nickname.
        library: String,
        /// The footprint's name.
        name: String,
        /// The anchor's X in millimetres, in the request's frame.
        x: f64,
        /// The anchor's Y in millimetres, in the request's frame.
        y: f64,
        /// `"front"` (default) or `"back"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<String>,
        /// The turn in degrees, counter-clockwise. Default 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<f64>,
        /// The reference designator. Left out, the library's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    /// Replace footprints with their library footprints, as KiCad's Update Footprints from
    /// Library (`mode` `"update"`) and Change Footprints (`"change"`, to `new_lib_id`) do. Pads
    /// keep their nets where they match, the footprint keeps its UUID, reference and place,
    /// and the `reset_*` options say what else comes from the library. A footprint whose
    /// library footprint isn't found is listed `not_found` and the rest go ahead. With
    /// `dry_run` the board is left as it is and the result says what the call would do, so a
    /// client can ask before an update that changes pads, as KiCad's dialog does. Errors:
    /// `invalid_argument`, `not_found`, `ambiguous_ref`, `unsupported`, `revision_mismatch`.
    ExchangeFootprints {
        /// `"update"` (Update Footprints from Library) or `"change"` (Change Footprints).
        mode: String,
        /// Which footprints: exactly one of `all`, `ids`, `reference`, `value` or `lib_id`.
        #[serde(rename = "match")]
        match_: FootprintMatch,
        /// The library footprint (`Library:Name`) to change to. Required in `"change"` mode
        /// and refused in `"update"` mode.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_lib_id: Option<String>,
        /// Shift and turn each footprint so its pads stay where they were. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        match_pad_positions: Option<bool>,
        /// Delete text and fields the library footprint hasn't got. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remove_extra_text: Option<bool>,
        /// Take text layers and visibility from the library. Default false to update, true to
        /// change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_text_layers: Option<bool>,
        /// Take text sizes and styles from the library. Default false to update, true to
        /// change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_text_effects: Option<bool>,
        /// Take text positions from the library. Default false to update, true to change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_text_positions: Option<bool>,
        /// Take text content from the library. Default false to update, true to change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_text_content: Option<bool>,
        /// Take the footprint type and the exclusions from the library. Default false to
        /// update, true to change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_fabrication_attributes: Option<bool>,
        /// Take clearance and zone connection overrides from the library. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_clearance_overrides: Option<bool>,
        /// Take 3D models from the library. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_3d_models: Option<bool>,
        /// Take the scale from the library. Default false to update, true to change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_transform: Option<bool>,
        /// Say what would change and change nothing. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dry_run: Option<bool>,
    },
    /// Add, change or remove a row of a footprint library table, as KiCad's Manage Footprint
    /// Libraries dialog does, and write the table in KiCad's format. The project table is the
    /// `fp-lib-table` beside the board, made if missing; `global: true` edits the global table
    /// in KiCad's settings directory instead. Only the table's own rows are edited: a `Table`
    /// row is one row, whatever table it names. `add` needs `row.uri`, takes `type` `KiCad` by
    /// default and appends the row unless `position` is given; `change` finds the row by `name`
    /// and sets the fields given, a rename included, and moves it to `position` if given;
    /// `remove` drops it. KiCad's checks on nicknames and URIs apply. The file is written at
    /// once: it isn't a board edit, has no undo and can't go in a batch. Gives the libraries as
    /// `list_libraries` does, after the change. Errors: `invalid_argument` (a check, or no
    /// settings directory for `global`), `not_found` (no row `name` in the table), `io`.
    SetLibraryTable {
        /// `"add"`, `"change"` or `"remove"`.
        action: String,
        /// The row's nickname: the new row's for `add`, the row to change or remove otherwise.
        name: String,
        /// Edit the global table rather than the project's. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        global: Option<bool>,
        /// The row's fields: for `add`, the new row's (`uri` required); for `change`, those to
        /// set, left out when `position` only moves the row. Not given for `remove`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        row: Option<LibraryTableRow>,
        /// Where the row goes, counted from 0 among the table's rows: for `add`, in place of
        /// appending it; for `change`, where it moves to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<usize>,
    },
    /// Read one page of Board Setup, by KiCad's page title in snake case, such as
    /// `text_variables` or `net_classes`. Gives `fields`, by the panel's labels in snake case.
    /// The pages that wait for design rule checks (Constraints, the rule families, Custom
    /// Rules, Violation Severity), zones, teardrops, length tuning or embedded files aren't
    /// offered yet and are refused, naming what they wait for. Changes nothing. Errors:
    /// `invalid_argument` (a page that isn't there or isn't offered yet).
    GetBoardSetup {
        /// The page, such as `text_variables`.
        page: String,
    },
    /// Change one page of Board Setup, as its OK button does. `fields` is a partial map of the
    /// page's fields: those left out keep their values, and a grid (such as `variables`) given
    /// replaces the whole list. The panel's own checks apply, with KiCad's messages. One
    /// revision and one undo step, unlike KiCad, and it can go in a batch. Gives `removed`,
    /// the items the change removed. Errors: `invalid_argument` (a check, a field the page
    /// hasn't got, or a page that isn't there or isn't edited yet), `revision_mismatch`.
    SetBoardSetup {
        /// The page, such as `text_variables`.
        page: String,
        /// The fields to set, by name.
        fields: serde_json::Value,
    },
    /// Start a new board, as KiCad's New Project does: writes `<name>.kicad_pcb` (KiCad's stub)
    /// and `<name>.kicad_pro` (the project New Project writes) and opens the board, as
    /// `open_board` does. A missing folder is made, one level only. `copper_layers` sets the
    /// copper layer count as the `board_editor_layers` page does, in the first revision, so the
    /// board is unsaved until `save`. It can't go in a batch. Errors: `invalid_argument` (a
    /// path outside the workspace or not a `.kicad_pcb`, a board or project file already
    /// there, a layer count that isn't even from 2 to 32), `not_found` (a folder missing
    /// above the one made), `io`.
    NewBoard {
        /// The new board file, relative to the workspace directory, such as `amp/amp.kicad_pcb`.
        path: String,
        /// How many copper layers the board has: an even number from 2 to 32. Default 2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copper_layers: Option<u32>,
    },
}

/// The fields of a library table row that `set_library_table` sets. Those left out keep their
/// value, or for a new row take KiCad's default.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LibraryTableRow {
    /// The nickname, to rename a row with `change`. For `add`, the command's `name` is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The library's type, such as `KiCad` (a `.pretty` folder, the default) or `Table` (a
    /// nested library table).
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Where the library is, with KiCad's variables such as `${KIPRJMOD}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// The library's options, as KiCad stores them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<String>,
    /// The library's description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether the library is enabled. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Whether the library is hidden from the footprint chooser. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
}

/// Which footprints `exchange_footprints` takes, as the dialog's choices: give exactly one.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FootprintMatch {
    /// `true`: every footprint on the board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all: Option<bool>,
    /// These footprints: UUIDs or references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<String>>,
    /// Footprints whose reference matches this pattern (`*` and `?`, case ignored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Footprints whose value matches this pattern (`*` and `?`, case ignored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Footprints with this library link, `Library:Name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lib_id: Option<String>,
}

/// The scope and filters of `edit_text_and_graphics`, as the dialog's. The nine kinds of item
/// default to true while none is given true; once one is, only those given true are edited.
/// Every other filter given must hold.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphicFilter {
    /// Footprints' reference fields, and footprint text that is `${REFERENCE}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<bool>,
    /// Footprints' value fields, and footprint text that is `${VALUE}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<bool>,
    /// Footprints' other fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_footprint_fields: Option<bool>,
    /// Footprints' text and text boxes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_text: Option<bool>,
    /// Footprints' shapes and barcodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_graphics: Option<bool>,
    /// Footprints' dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_dimensions: Option<bool>,
    /// The board's text and text boxes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_text: Option<bool>,
    /// The board's shapes and barcodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_graphics: Option<bool>,
    /// The board's dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_dimensions: Option<bool>,
    /// Items on this layer, such as `F.SilkS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    /// Footprint items whose footprint's reference matches this pattern (`*` and `?`, case
    /// ignored). Board items pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Footprint items whose footprint's library link (`Library:Footprint`) matches this
    /// pattern (`*` and `?`, case ignored). Board items pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint: Option<String>,
    /// Only these items, the children of these footprints and the members of these groups:
    /// UUIDs or footprint references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_items: Option<Vec<String>>,
}

/// What `edit_text_and_graphics` sets: `"layer_defaults"` or values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum GraphicEdit {
    /// `"layer_defaults"`: Board Setup's values for each item's layer class.
    LayerDefaults(LayerDefaultValues),
    /// The values to set; one left out stays as it is.
    Values(GraphicValues),
}

/// `"layer_defaults"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayerDefaultValues {
    LayerDefaults,
}

/// The dialog's "Set to specified values".
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphicValues {
    /// The layer every item goes to, such as `F.Fab`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    /// Whether fields are shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// The line width of shapes, text boxes and dimensions, in millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_width: Option<f64>,
    /// The font's name; `KiCad Font` is KiCad's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    /// The text width, in millimetres, from 0.001 to 250.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_width: Option<f64>,
    /// The text height, in millimetres, from 0.001 to 250.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_height: Option<f64>,
    /// The text thickness, in millimetres. Not with `auto_thickness`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_thickness: Option<f64>,
    /// True makes the text thickness automatic. False leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_thickness: Option<bool>,
    /// Whether footprint text keeps upright.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_upright: Option<bool>,
    /// True moves footprint text and fields to the centre of their footprint's box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_on_footprint: Option<bool>,
}

/// The scope and filters of `edit_tracks_and_vias`, as the dialog's: every filter given must
/// hold.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackFilter {
    /// Tracks and arcs. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<bool>,
    /// Vias of every type: the default of the four below. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vias: Option<bool>,
    /// Through vias. Default `vias`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through_vias: Option<bool>,
    /// Microvias. Default `vias`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microvias: Option<bool>,
    /// Blind vias. Default `vias`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blind_vias: Option<bool>,
    /// Buried vias. Default `vias`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buried_vias: Option<bool>,
    /// Items on this net, by name; `""` is no net.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// Items whose net has this net class among its classes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_class: Option<String>,
    /// Items on this copper layer, such as `B.Cu`; a via's layer is its start layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    /// Tracks and arcs this wide, in millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_width: Option<f64>,
    /// Vias of this diameter, in millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_diameter: Option<f64>,
    /// Only these items and the members of these groups: UUIDs or footprint references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_items: Option<Vec<String>>,
}

/// What `edit_tracks_and_vias` sets: `"net_class"` or values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TrackEdit {
    /// `"net_class"`: the net class / custom rule values.
    NetClass(NetClassValues),
    /// The values to set; one left out stays as it is.
    Values(TrackValues),
}

/// `"net_class"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetClassValues {
    NetClass,
}

/// The dialog's "Set to specified values".
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackValues {
    /// The copper layer tracks and arcs go to, such as `F.Cu`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    /// The width of tracks and arcs, in millimetres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_width: Option<f64>,
    /// The diameter of vias, in millimetres, with `via_drill`. A microvia takes its net class's microvia
    /// diameter and drill instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_size: Option<f64>,
    /// The drill of vias, in millimetres, smaller than `via_size`. The two come together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_drill: Option<f64>,
}

/// The point a turn, flip or mirror goes about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(from = "AboutInput", into = "AboutInput")]
pub enum About {
    /// KiCad's centre: a lone item's position, else the middle of the items' box.
    Centre,
    /// The first item's position.
    Anchor,
    /// A point in millimetres, in the envelope's frame.
    Point { x: f64, y: f64 },
}

/// What `about` takes: `"centre"`, `"anchor"` or `{"x", "y"}`.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
enum AboutInput {
    Named(AboutName),
    Point {
        /// X in millimetres, in the envelope's frame.
        x: f64,
        /// Y in millimetres, in the envelope's frame.
        y: f64,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum AboutName {
    Centre,
    Anchor,
}

impl From<AboutInput> for About {
    fn from(input: AboutInput) -> Self {
        match input {
            AboutInput::Named(AboutName::Centre) => About::Centre,
            AboutInput::Named(AboutName::Anchor) => About::Anchor,
            AboutInput::Point { x, y } => About::Point { x, y },
        }
    }
}

impl From<About> for AboutInput {
    fn from(about: About) -> Self {
        match about {
            About::Centre => AboutInput::Named(AboutName::Centre),
            About::Anchor => AboutInput::Named(AboutName::Anchor),
            About::Point { x, y } => AboutInput::Point { x, y },
        }
    }
}

/// One item `add_items` makes: its S-expression, or its kind and properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum NewItem {
    /// A top-level item as a board file writes it, such as `(segment (start 0 0) ...)` or a
    /// whole `(footprint ...)` with its pads.
    Sexpr {
        /// The item's S-expression.
        sexpr: String,
    },
    /// An item of a kind, made as KiCad's tools make it, then given these properties.
    Kind {
        /// `track`, `arc`, `via`, `shape` (a line), `text`, or `field` (a footprint's user
        /// field).
        kind: String,
        /// The footprint a `field` goes in: a UUID, or a reference designator such as `U3`.
        /// Only a `field` takes it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        /// Property names and values, as `set_properties` takes them.
        #[serde(default)]
        properties: BTreeMap<String, serde_json::Value>,
    },
}

/// One end of a `measure`: a point or an item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum MeasureEnd {
    /// A point `[x, y]` in millimetres in the envelope's frame.
    Point([f64; 2]),
    /// An item's UUID, or a footprint's reference designator.
    Item(String),
}

/// What `render_png` emphasises: items or a net.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Highlight {
    /// Items by UUID or footprint reference, drawn as KiCad draws a selection.
    Ids {
        /// UUIDs or footprint references.
        ids: Vec<String>,
    },
    /// A net by its exact name: its copper brightened, everything else dimmed.
    Net {
        /// The net's exact name.
        net: String,
    },
}

/// How `render_png` draws the layers other than the active one. JSON takes `"normal"`,
/// `"dimmed"` or `"hidden"`, and `true` (dimmed) or `false` (normal) as older clients send it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(from = "HighContrastInput", rename_all = "snake_case")]
pub enum HighContrast {
    /// Every layer in its own colour.
    Normal,
    /// Inactive layers fade towards the background.
    Dimmed,
    /// Inactive layers don't draw.
    Hidden,
}

/// What `high_contrast` accepts: a mode, or the older true and false.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum HighContrastInput {
    Flag(bool),
    Mode(HighContrastMode),
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum HighContrastMode {
    Normal,
    Dimmed,
    Hidden,
}

impl From<HighContrastInput> for HighContrast {
    fn from(input: HighContrastInput) -> Self {
        match input {
            HighContrastInput::Flag(true) | HighContrastInput::Mode(HighContrastMode::Dimmed) => {
                HighContrast::Dimmed
            }
            HighContrastInput::Flag(false) | HighContrastInput::Mode(HighContrastMode::Normal) => {
                HighContrast::Normal
            }
            HighContrastInput::Mode(HighContrastMode::Hidden) => HighContrast::Hidden,
        }
    }
}

/// How `render_png` draws zone fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneDisplay {
    /// The fills, and each zone's outline.
    Filled,
    /// The fills' outlines only, and each zone's outline.
    Outline,
    /// Each zone's outline only.
    Hidden,
}

/// The most shapes one `render_png` overlay holds.
pub const MAX_OVERLAY_SHAPES: usize = 2000;

/// An overlay shape's colour, from a small fixed palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OverlayColor {
    Red,
    Green,
    Blue,
    Yellow,
    Magenta,
    Cyan,
    White,
}

impl OverlayColor {
    /// Every colour, in the palette's order.
    pub const ALL: [OverlayColor; 7] = [
        OverlayColor::Red,
        OverlayColor::Green,
        OverlayColor::Blue,
        OverlayColor::Yellow,
        OverlayColor::Magenta,
        OverlayColor::Cyan,
        OverlayColor::White,
    ];

    /// The colour's name, as the wire spells it.
    pub fn name(self) -> &'static str {
        match self {
            OverlayColor::Red => "red",
            OverlayColor::Green => "green",
            OverlayColor::Blue => "blue",
            OverlayColor::Yellow => "yellow",
            OverlayColor::Magenta => "magenta",
            OverlayColor::Cyan => "cyan",
            OverlayColor::White => "white",
        }
    }
}

/// A shape `render_png` draws over the board, tagged by `type`. Points are `[x, y]` in
/// millimetres in the envelope's frame. Each takes an optional `label`, drawn beside it, and
/// `color`, yellow when left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OverlayShape {
    /// An open line through `points`: at least 2.
    Polyline {
        points: Vec<[f64; 2]>,
        /// Text drawn beside the first point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<OverlayColor>,
    },
    /// A closed outline through `points`, not filled: at least 3.
    Polygon {
        points: Vec<[f64; 2]>,
        /// Text drawn beside the first point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<OverlayColor>,
    },
    /// A circle's outline: its `center` and its `radius` in millimetres, above 0.
    Circle {
        center: [f64; 2],
        radius: f64,
        /// Text drawn beside the circle, up and to the right.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<OverlayColor>,
    },
    /// A point, marked with a small cross whatever the zoom.
    Point {
        at: [f64; 2],
        /// Text drawn beside the point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<OverlayColor>,
    },
}

impl OverlayShape {
    /// The shape's label, if it has one.
    pub fn label(&self) -> Option<&str> {
        match self {
            OverlayShape::Polyline { label, .. }
            | OverlayShape::Polygon { label, .. }
            | OverlayShape::Circle { label, .. }
            | OverlayShape::Point { label, .. } => label.as_deref(),
        }
    }

    /// The shape's colour: yellow when it gives none.
    pub fn color(&self) -> OverlayColor {
        match self {
            OverlayShape::Polyline { color, .. }
            | OverlayShape::Polygon { color, .. }
            | OverlayShape::Circle { color, .. }
            | OverlayShape::Point { color, .. } => color.unwrap_or(OverlayColor::Yellow),
        }
    }
}

impl Command {
    /// The command's name, as its `command` tag gives it.
    pub fn name(&self) -> &'static str {
        match self {
            Command::OpenBoard { .. } => "open_board",
            Command::ListOpen => "list_open",
            Command::BoardSummary => "board_summary",
            Command::ListFootprints { .. } => "list_footprints",
            Command::GetItem { .. } => "get_item",
            Command::MoveFootprint { .. } => "move_footprint",
            Command::RotateFootprint { .. } => "rotate_footprint",
            Command::MoveGroup { .. } => "move_group",
            Command::Batch { .. } => "batch",
            Command::Undo => "undo",
            Command::Redo => "redo",
            Command::Save { .. } => "save",
            Command::RenderPng { .. } => "render_png",
            Command::FindItems { .. } => "find_items",
            Command::ListNets { .. } => "list_nets",
            Command::Measure { .. } => "measure",
            Command::BoardOutline { .. } => "board_outline",
            Command::ListUnconnected { .. } => "list_unconnected",
            Command::ListConnected { .. } => "list_connected",
            Command::DescribeProperties { .. } => "describe_properties",
            Command::SetProperties { .. } => "set_properties",
            Command::AddItems { .. } => "add_items",
            Command::DeleteItems { .. } => "delete_items",
            Command::SetFootprintModels { .. } => "set_footprint_models",
            Command::SetPadstack { .. } => "set_padstack",
            Command::SetZoneSettings { .. } => "set_zone_settings",
            Command::MoveItems { .. } => "move_items",
            Command::MoveItemsTo { .. } => "move_items_to",
            Command::RotateItems { .. } => "rotate_items",
            Command::FlipItems { .. } => "flip_items",
            Command::MirrorItems { .. } => "mirror_items",
            Command::DuplicateItems { .. } => "duplicate_items",
            Command::AlignItems { .. } => "align_items",
            Command::DistributeItems { .. } => "distribute_items",
            Command::PositionRelative { .. } => "position_relative",
            Command::SwapPositions { .. } => "swap_positions",
            Command::SwapPadNets { .. } => "swap_pad_nets",
            Command::GroupItems { .. } => "group_items",
            Command::Ungroup { .. } => "ungroup",
            Command::JustifyText { .. } => "justify_text",
            Command::CopyItems { .. } => "copy_items",
            Command::Paste { .. } => "paste",
            Command::EditTracksAndVias { .. } => "edit_tracks_and_vias",
            Command::EditTextAndGraphics { .. } => "edit_text_and_graphics",
            Command::CleanupTracksAndVias { .. } => "cleanup_tracks_and_vias",
            Command::RemoveUnusedPads { .. } => "remove_unused_pads",
            Command::ChangeTrackWidth { .. } => "change_track_width",
            Command::ChangeTrackLayer { .. } => "change_track_layer",
            Command::RenameNet { .. } => "rename_net",
            Command::DeleteNet { .. } => "delete_net",
            Command::ListLibraries { .. } => "list_libraries",
            Command::GetLibraryFootprint { .. } => "get_library_footprint",
            Command::SearchFootprints { .. } => "search_footprints",
            Command::PlaceFootprint { .. } => "place_footprint",
            Command::ExchangeFootprints { .. } => "exchange_footprints",
            Command::SetLibraryTable { .. } => "set_library_table",
            Command::GetBoardSetup { .. } => "get_board_setup",
            Command::SetBoardSetup { .. } => "set_board_setup",
            Command::NewBoard { .. } => "new_board",
        }
    }

    /// Whether the command changes the board: an edit, an undo or a redo, or a batch of edits.
    pub fn edits(&self) -> bool {
        matches!(
            self,
            Command::MoveFootprint { .. }
                | Command::RotateFootprint { .. }
                | Command::MoveGroup { .. }
                | Command::SetProperties { .. }
                | Command::AddItems { .. }
                | Command::DeleteItems { .. }
                | Command::SetFootprintModels { .. }
                | Command::SetPadstack { .. }
                | Command::SetZoneSettings { .. }
                | Command::MoveItems { .. }
                | Command::MoveItemsTo { .. }
                | Command::RotateItems { .. }
                | Command::FlipItems { .. }
                | Command::MirrorItems { .. }
                | Command::DuplicateItems { .. }
                | Command::AlignItems { .. }
                | Command::DistributeItems { .. }
                | Command::PositionRelative { .. }
                | Command::SwapPositions { .. }
                | Command::SwapPadNets { .. }
                | Command::GroupItems { .. }
                | Command::Ungroup { .. }
                | Command::JustifyText { .. }
                | Command::Paste { .. }
                | Command::EditTracksAndVias { .. }
                | Command::EditTextAndGraphics { .. }
                | Command::CleanupTracksAndVias { .. }
                | Command::RemoveUnusedPads { .. }
                | Command::ChangeTrackWidth { .. }
                | Command::ChangeTrackLayer { .. }
                | Command::RenameNet { .. }
                | Command::DeleteNet { .. }
                | Command::PlaceFootprint { .. }
                | Command::ExchangeFootprints { .. }
                | Command::SetBoardSetup { .. }
                | Command::Batch { .. }
                | Command::Undo
                | Command::Redo
        )
    }

    /// Whether the command takes or returns coordinates, so that the envelope's `frame`
    /// applies to it.
    pub fn uses_frame(&self) -> bool {
        FRAME_COMMANDS.contains(&self.name())
    }
}

/// The commands the envelope's `frame` applies to; the rest ignore it.
pub const FRAME_COMMANDS: [&str; 24] = [
    "board_summary",
    "list_footprints",
    "get_item",
    "move_footprint",
    "rotate_footprint",
    "move_group",
    "batch",
    "render_png",
    "find_items",
    "measure",
    "board_outline",
    "list_unconnected",
    "set_properties",
    "add_items",
    "move_items",
    "move_items_to",
    "rotate_items",
    "flip_items",
    "mirror_items",
    "duplicate_items",
    "position_relative",
    "copy_items",
    "paste",
    "place_footprint",
];

// The schema of a batch's commands. `Command::Batch` holds `Command`s, and the dispatcher
// refuses any kind but these with `batch_failed`.
/// A command that can go in a batch: an edit, but not `undo` or `redo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum BatchStep {
    /// As the `move_footprint` command: the anchor to (`x`, `y`) in millimetres.
    MoveFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The anchor's X in millimetres, in the request's frame.
        x: f64,
        /// The anchor's Y in millimetres, in the request's frame.
        y: f64,
    },
    /// As the `rotate_footprint` command: the orientation to `angle` degrees.
    RotateFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The orientation in degrees, counter-clockwise.
        angle: f64,
    },
    /// As the `move_group` command: the group and its members by (`dx`, `dy`) millimetres.
    MoveGroup {
        /// A group's UUID or its name.
        id: String,
        /// The shift along X in millimetres, in the request's frame.
        dx: f64,
        /// The shift along Y in millimetres, in the request's frame.
        dy: f64,
    },
    /// As the `set_properties` command: properties of items, by name.
    SetProperties {
        /// UUIDs, footprint references or pads as `REF.PAD`.
        ids: Vec<String>,
        /// Property names and values.
        properties: BTreeMap<String, serde_json::Value>,
        /// Add a net the board lacks. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_nets: Option<bool>,
        /// Change locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `add_items` command: new items, by S-expression or by kind and properties.
    AddItems {
        /// The items, in order.
        items: Vec<NewItem>,
        /// Add a net the board lacks. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_nets: Option<bool>,
    },
    /// As the `delete_items` command: items, by UUID, reference or `REF.PAD`.
    DeleteItems {
        /// UUIDs, footprint references or pads as `REF.PAD`.
        ids: Vec<String>,
        /// Delete locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
        /// Remove user fields, rather than hide them. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remove_fields: Option<bool>,
    },
    /// As the `set_footprint_models` command: a footprint's 3D model list replaced.
    SetFootprintModels {
        /// The footprint: a UUID, or a reference designator such as `U3`.
        id: String,
        /// The whole list, in order; empty removes every model.
        models: Vec<FootprintModel>,
    },
    /// As the `set_padstack` command: a pad's or a via's padstack replaced.
    SetPadstack {
        /// The pad or via: a UUID, or `REF.PAD` such as `U3.2`.
        id: String,
        /// The whole padstack, as `get_item` gives it.
        padstack: PadStack,
        /// Change a locked item. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `set_zone_settings` command: a zone's settings changed.
    SetZoneSettings {
        /// The zone's UUID.
        id: String,
        /// The settings to change, in the shape `get_item` gives `zone_settings`.
        settings: Box<ZoneSettings>,
        /// Change a locked zone. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `move_items` command: items by (`dx`, `dy`) millimetres.
    MoveItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// The shift along X in millimetres, in the request's frame.
        dx: f64,
        /// The shift along Y in millimetres, in the request's frame.
        dy: f64,
        /// Move locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `move_items_to` command: the selection's centre to (`x`, `y`).
    MoveItemsTo {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// X in millimetres, in the request's frame.
        x: f64,
        /// Y in millimetres, in the request's frame.
        y: f64,
        /// Move locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `rotate_items` command: items turned by `angle` degrees.
    RotateItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// The turn in degrees, counter-clockwise.
        angle: f64,
        /// `"centre"`, `"anchor"` or `{"x", "y"}`. Default `"centre"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<About>,
        /// A grid in millimetres to snap the centre to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grid: Option<f64>,
        /// Turn locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `flip_items` command: items to the other side.
    FlipItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// `"centre"`, `"anchor"` or `{"x", "y"}`. Default `"centre"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<About>,
        /// `"left_right"` (default) or `"top_bottom"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<String>,
        /// A grid in millimetres to snap the centre to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grid: Option<f64>,
        /// Flip locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `mirror_items` command: items mirrored in place.
    MirrorItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// `"horizontal"` or `"vertical"`.
        direction: String,
        /// `"centre"`, `"anchor"` or `{"x", "y"}`. Default `"centre"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<About>,
        /// A grid in millimetres to snap the centre to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grid: Option<f64>,
        /// Mirror locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `duplicate_items` command: copies moved by (`dx`, `dy`) millimetres.
    DuplicateItems {
        /// UUIDs, footprint references or pads as `REF.PAD`.
        ids: Vec<String>,
        /// The shift along X in millimetres, in the request's frame. Default 0.
        #[serde(default)]
        dx: f64,
        /// The shift along Y in millimetres, in the request's frame. Default 0.
        #[serde(default)]
        dy: f64,
        /// Duplicate locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `align_items` command: items lined up on an edge or centre.
    AlignItems {
        /// UUIDs, footprint references or pads as `REF.PAD`.
        ids: Vec<String>,
        /// `"top"`, `"bottom"`, `"left"`, `"right"`, `"center_x"` or `"center_y"`.
        to: String,
        /// Move locked items like the others. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `distribute_items` command: items spaced out evenly.
    DistributeItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// `"horizontal_centers"`, `"horizontal_gaps"`, `"vertical_centers"` or
        /// `"vertical_gaps"`.
        by: String,
        /// Move locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `position_relative` command: the selection's anchor to a reference plus an
    /// offset.
    PositionRelative {
        /// UUIDs, footprint references or pads as `REF.PAD`.
        ids: Vec<String>,
        /// An item, `"origin"` or `"grid_origin"`.
        reference: String,
        /// The offset along X in millimetres, in the request's frame.
        dx: f64,
        /// The offset along Y in millimetres, in the request's frame.
        dy: f64,
        /// Move locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `swap_positions` command: items' positions passed along in the order named.
    SwapPositions {
        /// UUIDs, footprint references or pads as `REF.PAD`.
        ids: Vec<String>,
        /// Swap locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `swap_pad_nets` command: pads' nets passed along in the order named.
    SwapPadNets {
        /// Pads as `REF.PAD`, or their UUIDs.
        ids: Vec<String>,
        /// Change locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `group_items` command: a new group holding the items.
    GroupItems {
        /// UUIDs or footprint references.
        ids: Vec<String>,
        /// The new group's name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// As the `ungroup` command: groups gone, their members kept.
    Ungroup {
        /// Groups, by UUID or name.
        ids: Vec<String>,
        /// Ungroup locked groups. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `justify_text` command: texts' horizontal justification set.
    JustifyText {
        /// UUIDs, footprint references or pads as `REF.PAD`.
        ids: Vec<String>,
        /// `"left"`, `"center"` or `"right"`.
        justify: String,
        /// Justify locked texts. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `paste` command: clipboard text pasted with its origin at (`x`, `y`).
    Paste {
        /// The clipboard text.
        text: String,
        /// X in millimetres, in the request's frame.
        x: f64,
        /// Y in millimetres, in the request's frame.
        y: f64,
        /// `"unique"` (default), `"keep"` or `"remove"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        references: Option<String>,
        /// Paste without nets. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clear_nets: Option<bool>,
        /// Turn about (`x`, `y`), in degrees counter-clockwise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<f64>,
        /// Then flip left to right about (`x`, `y`). Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flip: Option<bool>,
    },
    /// As the `edit_tracks_and_vias` command: tracks, arcs and vias edited across the board.
    EditTracksAndVias {
        /// Which tracks, arcs and vias to edit. Left out, all of them.
        #[serde(default)]
        filter: TrackFilter,
        /// `"net_class"`, or the values to set.
        set: TrackEdit,
        /// Edit locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `edit_text_and_graphics` command: text and graphics edited across the board.
    EditTextAndGraphics {
        /// Which items to edit. Left out, all of them.
        #[serde(default)]
        filter: GraphicFilter,
        /// `"layer_defaults"`, or the values to set.
        set: GraphicEdit,
        /// Edit locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `cleanup_tracks_and_vias` command, without `dry_run`.
    CleanupTracksAndVias {
        /// Delete tracks and vias connecting different nets. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_shorts: Option<bool>,
        /// Delete vias on through-hole pads and vias stacked on others. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_redundant_vias: Option<bool>,
        /// Delete vias connected on only one layer. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_dangling_vias: Option<bool>,
        /// Merge co-linear tracks, and delete zero-length and duplicate ones. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        merge_segments: Option<bool>,
        /// Delete tracks unconnected at one end. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_dangling: Option<bool>,
        /// Delete tracks fully inside pads. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delete_tracks_in_pads: Option<bool>,
        /// Clean up against the stored zone fills even when some are missing or stale. Default
        /// false: such a cleanup is refused, as it can delete copper that connects through a
        /// zone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ignore_zone_fills: Option<bool>,
    },
    /// As the `remove_unused_pads` command: the unconnected layers of vias and pads set.
    RemoveUnusedPads {
        /// UUIDs, footprint references or pads as `REF.PAD`. Left out, the whole board.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ids: Option<Vec<String>>,
        /// Change vias.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vias: Option<bool>,
        /// Change plated through-hole pads.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pads: Option<bool>,
        /// `"keep_start_end"`, `"remove_all"` or `"restore"`.
        mode: String,
        /// Change locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `change_track_width` command: tracks and vias given the current sizes.
    ChangeTrackWidth {
        /// UUIDs of tracks, arcs and vias.
        ids: Vec<String>,
        /// Change locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `change_track_layer` command: tracks moved to the next or previous copper layer.
    ChangeTrackLayer {
        /// UUIDs of tracks, arcs and vias.
        ids: Vec<String>,
        /// `"next"` or `"previous"`.
        direction: String,
        /// Change locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `rename_net` command: a net renamed. Another command of the batch may not add,
    /// rename or delete a net of the same name.
    RenameNet {
        /// The net's name now.
        net: String,
        /// Its new name.
        name: String,
    },
    /// As the `delete_net` command: a net deleted, its items left on no net. Another command
    /// of the batch may not add, rename or delete a net of the same name.
    DeleteNet {
        /// The net's name.
        net: String,
        /// Change locked items. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// As the `place_footprint` command: a library footprint placed at (`x`, `y`).
    PlaceFootprint {
        /// The library's nickname.
        library: String,
        /// The footprint's name.
        name: String,
        /// X in millimetres, in the request's frame.
        x: f64,
        /// Y in millimetres, in the request's frame.
        y: f64,
        /// `"front"` (default) or `"back"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<String>,
        /// The turn in degrees, counter-clockwise. Default 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<f64>,
        /// The reference designator. Left out, the library's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    /// As the `exchange_footprints` command, without `dry_run`: footprints replaced with
    /// library footprints.
    ExchangeFootprints {
        /// `"update"` (Update Footprints from Library) or `"change"` (Change Footprints).
        mode: String,
        /// Which footprints: exactly one of `all`, `ids`, `reference`, `value` or `lib_id`.
        #[serde(rename = "match")]
        match_: FootprintMatch,
        /// The library footprint (`Library:Name`) to change to. Required in `"change"` mode
        /// and refused in `"update"` mode.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_lib_id: Option<String>,
        /// Shift and turn each footprint so its pads stay where they were. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        match_pad_positions: Option<bool>,
        /// Delete text and fields the library footprint hasn't got. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remove_extra_text: Option<bool>,
        /// Take text layers and visibility from the library. Default false to update, true to
        /// change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_text_layers: Option<bool>,
        /// Take text sizes and styles from the library. Default false to update, true to
        /// change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_text_effects: Option<bool>,
        /// Take text positions from the library. Default false to update, true to change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_text_positions: Option<bool>,
        /// Take text content from the library. Default false to update, true to change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_text_content: Option<bool>,
        /// Take the footprint type and the exclusions from the library. Default false to
        /// update, true to change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_fabrication_attributes: Option<bool>,
        /// Take clearance and zone connection overrides from the library. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_clearance_overrides: Option<bool>,
        /// Take 3D models from the library. Default true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_3d_models: Option<bool>,
        /// Take the scale from the library. Default false to update, true to change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_transform: Option<bool>,
    },
    /// As the `set_board_setup` command: one page of Board Setup changed.
    SetBoardSetup {
        /// The page, such as `text_variables`.
        page: String,
        /// The fields to set, by name.
        fields: serde_json::Value,
    },
}

/// A command with what every command may carry: the board it goes to and the revision it
/// expects. On the wire the command's fields sit beside these, as in
/// `{"board": "main.kicad_pcb", "expected_revision": 4, "command": "move_footprint", "id": "U3", "x": 10, "y": 20}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Envelope {
    /// The board's handle, as `open_board` or `list_open` gives it. Left out, the command goes
    /// to the only open board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    /// The revision the board must be at, or the command is refused with
    /// `revision_mismatch` and changes nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<u64>,
    /// The coordinate frame for the command's coordinates, in and out:
    /// `{"origin": "page" | "aux" | "grid" | [x, y], "y_up": false}`. `aux` is the drill/place
    /// origin, `grid` the grid origin, and `[x, y]` a point in page millimetres; `y_up` makes Y
    /// point up. Angles keep their on-screen sense in every frame. Left out, the page's
    /// top-left corner with Y down, and results don't echo it. Change sets sent to every
    /// client stay in page coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    #[serde(flatten)]
    pub command: Command,
}

impl Envelope {
    /// The command, for the only open board, at any revision.
    pub fn new(command: Command) -> Envelope {
        Envelope {
            board: None,
            expected_revision: None,
            frame: None,
            command,
        }
    }

    /// The same envelope, for the board with this handle.
    pub fn on_board(mut self, board: impl Into<String>) -> Envelope {
        self.board = Some(board.into());
        self
    }

    /// The same envelope, expecting this revision.
    pub fn at_revision(mut self, revision: u64) -> Envelope {
        self.expected_revision = Some(revision);
        self
    }

    /// The same envelope, with its coordinates in this frame.
    pub fn in_frame(mut self, frame: Frame) -> Envelope {
        self.frame = Some(frame);
        self
    }
}
