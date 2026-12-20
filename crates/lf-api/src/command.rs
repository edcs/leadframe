// Ported from KiCad: none (Leadframe's public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The commands of interface v0.
//!
//! Each variant's doc comment is the description agents see for it (it becomes the MCP tool
//! description), so it says what the command does, its units and its errors.

use std::collections::BTreeMap;

use lf_inspect::{Area, Frame};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One command of the public interface, tagged by `command`.
/// The most commands a `batch` may hold.
pub const MAX_BATCH_STEPS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Open a `.kicad_pcb` board file inside the workspace directory and return its handle
    /// (`board`), revision and whether it can be saved without loss. `path` is relative to the
    /// workspace directory. The sibling `.kicad_pro` is read if there is one, and never
    /// written. Opening a board that is already open returns it as it is. Errors: `not_found`
    /// (no such file), `invalid_argument` (not a `.kicad_pcb`, or outside the workspace), `io`
    /// (the file can't be read or parsed).
    OpenBoard {
        /// The board file, relative to the workspace directory.
        path: String,
    },
    /// List the open boards with their handles, revisions and unsaved state.
    ListOpen,
    /// Summarise the board: its layers, the bounding box of its board outline (Edge.Cuts) in
    /// millimetres, item counts by type, the number of nets, the revision, and the auxiliary
    /// and grid origins in millimetres. Coordinates are in the envelope's `frame`: absolute,
    /// from the page's top-left corner with Y pointing down, when it has none.
    BoardSummary,
    /// List the board's footprints: UUID, reference, value, library ID, position (mm),
    /// rotation (degrees, counter-clockwise), side and bounding box (mm), in the envelope's
    /// `frame`. `filter` keeps the footprints whose reference, value or library ID contains
    /// it, ignoring case.
    ListFootprints {
        /// Case-insensitive text to look for in the reference, value or library ID.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
    },
    /// Describe one item in full: its kind, its owner if it has one, and its KiCad
    /// S-expression, in which every item carries its id as `(uuid ...)`, as in change sets,
    /// even where the file gave it none. A footprint also gets its fields and its pads with their board positions
    /// (mm); a pad gets its position, rotation, size and net. `id` is the item's UUID, or a
    /// footprint's reference designator when only one footprint has it.
    ///
    /// Every item also gets `geometry`, its exact shape (a `type` such as `segment`, `arc`,
    /// `circle`, `polygon`, `pad` or `via`, with points in millimetres and arcs flattened),
    /// `properties`, the name, value and unit of each property as KiCad's Properties panel
    /// lists them, and `approximate`, true when its shape is a stand-in (a barcode, a reference
    /// image that isn't a PNG or JPEG it can decode, or text in a font the file doesn't carry). An item on a net also gets `net_classes`, its net's
    /// classes. Positions are in the envelope's `frame`. A zone's fill is left out unless
    /// `include_fill` is true; it can be large. Errors: `not_found`, `ambiguous_ref`.
    GetItem {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// Include a zone's filled areas, layer by layer, in its geometry. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_fill: Option<bool>,
    },
    /// Move a footprint so that its anchor is at (`x`, `y`), in millimetres in the envelope's
    /// `frame`: absolute, from the page's top-left corner with Y pointing down, when it has
    /// none. Not a delta. Its pads
    /// and other children move with it. Returns the new revision and the changed items.
    /// Errors: `not_found`, `ambiguous_ref`, `invalid_argument` (not a footprint, or a
    /// coordinate that isn't finite or lies beyond ±2147.483647 mm of the page's corner),
    /// `unsupported` (the
    /// footprint holds a part that can't move yet), `revision_mismatch`.
    MoveFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The anchor's X in millimetres, in the request's frame.
        x: f64,
        /// The anchor's Y in millimetres, in the request's frame.
        y: f64,
    },
    /// Turn a footprint about its anchor to the absolute orientation `angle`, in degrees,
    /// counter-clockwise as KiCad shows it, in every frame. Not a delta. The stored angle is
    /// folded into (-180, 180]. Returns the new revision and the changed items. Errors: as
    /// `move_footprint`.
    RotateFootprint {
        /// A UUID, or a reference designator such as `U3`.
        id: String,
        /// The orientation in degrees, counter-clockwise.
        angle: f64,
    },
    /// Move a group and everything in it by (`dx`, `dy`), in millimetres in the envelope's
    /// `frame`: a delta, so the Y sign follows the frame (with `y_up`, a positive `dy` moves
    /// the members up the page). Members in nested groups move too, each once; a footprint
    /// carries its pads and other children, and a zone moves with its fills. A zone inside a
    /// footprint loses its fill, as in KiCad. One undo step. Returns the new revision and the
    /// changed items. Errors: `not_found` (no such group), `invalid_argument` (the id names
    /// something that isn't a group, several groups share the name, a delta that isn't
    /// finite, or a move that would carry any member beyond ±2147.483647 mm of the page's
    /// corner, which changes nothing), `unsupported`, `revision_mismatch`.
    MoveGroup {
        /// A group's UUID or its name. A name that several groups share is
        /// `invalid_argument`; use the UUID.
        id: String,
        /// The shift along X in millimetres, in the request's frame.
        dx: f64,
        /// The shift along Y in millimetres, in the request's frame.
        dy: f64,
    },
    /// Apply `move_footprint`, `rotate_footprint`, `move_group`, `set_properties`, `add_items` and `delete_items` commands as one change: one new revision
    /// and one undo step. Each command sees the effect of the ones before it. If any command
    /// fails, none is applied and the error is `batch_failed`, with `failed_index` naming the
    /// command and the message giving its own error. Other commands can't go in a batch. A
    /// batch holds at most 1000 commands; a longer one is `invalid_argument`. The envelope's
    /// `frame` applies to every command in it.
    Batch {
        /// The commands, applied in order: `move_footprint`, `rotate_footprint`, `move_group`,
        /// `set_properties`, `add_items` and `delete_items` only, at most 1000 of them.
        #[schemars(with = "Vec<BatchStep>")]
        commands: Vec<Command>,
        /// The revision the batch expects the board to be at; on the wire it is the
        /// envelope's `expected_revision`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<u64>,
    },
    /// Undo the latest change to the board, whoever made it: the history is shared by every
    /// agent and browser. Returns the new revision (undo counts as a change) and the changed
    /// items. Errors: `nothing_to_undo`, `revision_mismatch`.
    Undo,
    /// Redo the latest undone change. Returns the new revision and the changed items. Errors:
    /// `nothing_to_redo`, `revision_mismatch`.
    Redo,
    /// Write the board to its file. Only the `.kicad_pcb` is written; the project file is not.
    /// Errors: `save_conflict` when the file changed on disk since it was opened or saved
    /// (`force: true` writes over it), `lossy_save` when this board can't be written without
    /// losing data (`force` doesn't override that), `io`.
    Save {
        /// Write over a file that changed on disk.
        #[serde(default)]
        force: bool,
    },
    /// Draw the board as a PNG picture, so you can see what you are editing.
    ///
    /// Returns `png` (the image, base64), `width` and `height` in pixels, `center`, `width_mm`
    /// and `height_mm` of the view drawn (millimetres; `center` is in the envelope's `frame`,
    /// and with none in the sheet coordinates every other command uses: origin at the
    /// top-left, Y pointing down), the `layers` shown and the board's `revision`.
    ///
    /// With no arguments it draws the whole board, fitted to the Edge.Cuts outline (to
    /// everything drawn when there is none), with the layers the board shows by default on
    /// KiCad's dark background. `px` is the length of the picture's longer side, 1024 by
    /// default: the width for a wide board, the height for a tall one. The other side follows
    /// the board's shape, and is never under a quarter of `px`.
    ///
    /// To zoom in, give `center` and `width_mm`: the picture then shows that many millimetres
    /// across. Either can be left out alone: `center` then stays on the board's middle and
    /// `width_mm` on the board's width. `center` may be up to 2000 mm from the frame's origin,
    /// and from the page's corner, on each axis, and `width_mm` up to 2000.
    ///
    /// The default view fits Edge.Cuts, so items that hang past the outline can be clipped.
    /// Give a larger `width_mm` and a `center` to see them.
    ///
    /// Rendering is slow compared with other commands: the first one starts the renderer, and
    /// a large board takes a few seconds. It doesn't block other commands. It shows the board
    /// as it is now, including unsaved edits.
    ///
    /// `focus` fits the view to items instead of the board: the box around what they draw, with
    /// a margin. `center` and `width_mm`, when given, still win over it, as over the default
    /// fit. `highlight` emphasises items (`{"ids": [...]}`, drawn as KiCad draws a selection)
    /// or a net (`{"net": "GND"}`, brightened with everything else dimmed). `active_layer`,
    /// `high_contrast`, `zone_display` (`filled`, `outline` or `hidden`) and `from_back` (the
    /// board seen from below, mirrored left to right) are KiCad's view options; `net_names:
    /// false` hides pad numbers and net names, along with the `x` and `*` that mark no-connect
    /// and free pads.
    ///
    /// `overlay` draws up to 2000 shapes over the board, above every layer: `polyline`,
    /// `polygon` (a closed outline), `circle` and `point` (a small cross), in the envelope's
    /// `frame`, each 2 pixels wide whatever the zoom, with an optional `label` and a `color`
    /// from `red`, `green`, `blue`, `yellow` (the default), `magenta`, `cyan` and `white`.
    ///
    /// Errors: `invalid_argument` (`px` 0 or over 4096, a `width_mm` that is not above 0 and at
    /// most 2000, a `center` out of range, a layer the board doesn't have, which the message
    /// names, an unknown net, an empty `focus`, `focus` or `highlight` naming over 1000 items,
    /// focus items that draw nothing, more than 2000 overlay shapes or 100000 points between
    /// them, an overlay point off the board's range, a polyline under 2 points, a polygon under
    /// 3, a `radius` that isn't above 0, a label over 200 characters, labels over 20000
    /// characters between them, or an unknown colour),
    /// `not_found` and `ambiguous_ref` (for `focus` and `highlight` ids), `revision_mismatch`,
    /// `unsupported` when the server has no graphics adapter, not even a software one.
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
    /// Find items by kind, layer, net, footprint, text and area. Every filter given must
    /// match; one left out matches everything. Items come in the order KiCad visits the board
    /// (footprints with their children, then tracks, and so on), at most `limit` of them (500
    /// by default, at most 10000), with `truncated` true when more matched.
    ///
    /// Each item has its `id`, `kind`, `owner` (its footprint's UUID, if it belongs to one),
    /// `layers`, `net` (for an item that carries one), `position_mm` and `bbox_mm`, in the
    /// envelope's `frame`, which the result echoes with the `revision`. A constraint has no
    /// position or box. Pass an `id` to `get_item` for its full shape and properties.
    ///
    /// Errors: `invalid_argument` (a `limit` over 10000, a kind or layer name that doesn't
    /// exist, which the message names, an `area` point off the board's range, or a circle
    /// `area` whose `radius` isn't a finite length above zero), `not_found` and
    /// `ambiguous_ref` (for `footprint`).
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
    /// List the board's nets, sorted by name: each net's `name`, its `classes` from the
    /// project's net class assignments and patterns (`["Default"]` when none applies), and how
    /// many `pads`, `tracks` (arc tracks included) and `vias` carry it. The unnamed net isn't
    /// listed. Give `net` for that net alone, with `pad_refs`, each of its pads as `REF.PAD`
    /// (such as `U3.2`). Give `name_contains` for the nets whose names contain that text,
    /// ignoring case. Errors: `not_found` (no net has that name).
    ListNets {
        /// One net's exact name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        /// Only the nets whose names contain this text, ignoring case. An empty list is not
        /// an error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name_contains: Option<String>,
    },
    /// Measure from one point or item to another, in millimetres in the envelope's `frame`.
    /// `from` and `to` are each a point `[x, y]` in the frame, or an item: a UUID, or a
    /// footprint's reference designator when only one footprint has it.
    ///
    /// Returns `anchors` and `bbox_centers`, each the ruler between two places as `dx` and
    /// `dy` along the frame's axes (so `dy` changes sign with `y_up`), `distance` (the same in
    /// every frame) and `angle_deg`, KiCad's ruler angle: degrees, positive anticlockwise as
    /// seen on screen, in every frame, whatever `y_up` says. `anchors` run between the two
    /// anchors; a point is its own anchor. An item's anchor is its position: a footprint's
    /// origin; a pad's or via's centre; a track's midpoint; an arc's or circle's centre; the
    /// centre of the box around a rectangle, polygon or curve; a zone's first outline corner;
    /// a text's position; a text box's or table's first corner; a dimension's start; a
    /// target's, point's, barcode's or reference image's position; and the centre of the box
    /// for a group, generator, drill map or constraint. `bbox_centers` run between the centres
    /// of the boxes around the two (a point is its own box).
    ///
    /// Between two items, `gap_mm` is the least distance between their shapes, 0 when they
    /// touch or overlap. With `layer`, only their shapes on that layer count. `gap_mm` is
    /// absent when either end is a point, and when an item has no shapes (an empty group, for
    /// one) and no `layer` was given.
    ///
    /// The result also carries `revision` and `frame`. Errors: `not_found` (no such item),
    /// `ambiguous_ref` (a reference more than one footprint has), `invalid_argument` (an
    /// unknown `layer`, which the message names; a layer that one of the two items has no
    /// shape on; a point that isn't finite or lies beyond ±2147.483647 mm of the page's
    /// corner).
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
    /// The board outline and its holes. Returns `outlines`, the closed Edge.Cuts outlines,
    /// each with its outer ring and its `cutouts`, flattened to `tolerance_mm`; `shapes`, every
    /// Edge.Cuts shape exactly, in footprints and on the board; `open_segments`, the runs
    /// that don't close (`outlines` is empty then); `bbox_mm`; `thickness_mm`; the `holes`;
    /// `truncated`; and the `revision` and `frame`, in which all coordinates are given.
    ///
    /// Each hole has its `class`, `position_mm` and `drill`. Unplated holes (`npth`) and
    /// mounting holes (`mounting`) are always listed. `include` adds `pth` (plated pad holes
    /// that aren't mounting holes) and `via`. At most `limit` holes are returned (500 by
    /// default, at most 10000), with `truncated` true when more matched.
    ///
    /// Errors: `invalid_argument` (a `limit` over 10000, an `include` other than `pth` and
    /// `via`, or a `tolerance_mm` that isn't a length above zero).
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
    /// List the board's missing connections: the lines of KiCad's ratsnest, each between two
    /// parts of one net that copper doesn't join yet. They come in net-name order, then
    /// shortest first, at most `limit` of them (500 by default, at most 10000), with `total`,
    /// how many matched, and `truncated` true when more matched than `limit` let through.
    ///
    /// Each entry has its `net`, `length_mm` (the straight distance between its ends) and its
    /// two ends, `from` and `to`. Each end has the item's `id`, `kind`, `ref` (`REF.PAD`, such
    /// as `U3.2`, for a pad, else null), `position_mm`, where the line ends, and `layers`, in
    /// the envelope's `frame`, which the result echoes with the `revision`.
    ///
    /// `net` keeps one net's; `footprint` keeps those with an end on one of its pads. Zone fills
    /// count as they are: a fill that is out of date can leave a connection missing, or make
    /// one.
    ///
    /// Errors: `not_found` (a net the board lacks, or no such footprint), `ambiguous_ref` (for
    /// `footprint`), `invalid_argument` (a `limit` over 10000, or a `footprint` that names
    /// another kind of item).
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
    /// List what an item is joined to through copper: a pad, track, arc, via, copper shape or
    /// zone. It follows copper across nets, as KiCad's Select/Expand Connection does, so an
    /// entry can be on another net than the item. It doesn't find shorts: two items that touch
    /// but whose nets can't change, such as overlapping pads on different nets, aren't joined,
    /// and nothing beyond either is found through them.
    ///
    /// `direct: true` gives only what touches the item, which includes the pads that a jumper
    /// joins a pad to (a footprint's jumper pad groups, or its pads sharing a number when the
    /// footprint says those are jumpers). `exclude_zones: true` follows no path through a zone
    /// and lists no zone. Zone fills count as they are, even when out of date.
    ///
    /// Returns the item's UUID as `id`, the `revision`, `total`, `truncated` and `items`, at
    /// most `limit` of them (500 by default, at most 10000), in the engine's order: zones,
    /// then tracks, arcs and vias, then pads, then copper shapes. Each has its `id`, `kind`,
    /// `ref` (`REF.PAD` for a pad, else null), `net` and `layers`.
    ///
    /// Errors: `not_found` (no such item, footprint or pad), `ambiguous_ref` (a reference more
    /// than one footprint has, or a pad number two of its pads share; the message lists their
    /// UUIDs), `invalid_argument` (an item of another kind, such as a footprint or a text, or a
    /// `limit` over 10000).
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
    /// List the properties `get_item` shows and `set_properties` sets, with their type, unit,
    /// choices and whether each is read-only. Give exactly one of `kind` (such as `via`) for
    /// the kind's properties in KiCad's panel order (a `generator` or `dimension` kind describes one subtype), or `id` for one item's, with `shown` and
    /// `read_only` as that item has them now. Layer choices are the board's enabled layers.
    /// Errors: `invalid_argument` (an unknown kind lists the valid ones), `not_found`, `ambiguous_ref`.
    DescribeProperties {
        /// A kind of item, such as `via`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        /// A UUID, or a footprint's reference designator such as `U3`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// Set properties of items, named as `describe_properties` lists them, in KiCad's panel
    /// order. `ids`: UUIDs, footprint references or `REF.PAD`. Values as `get_item` gives them
    /// (mm, degrees, in the `frame`). An item without a property skips it; an equal value is no
    /// change. One undo step. Returns `revision`, `changed`, `skipped`, `shorted`, `nets_added`.
    /// Errors: `invalid_argument` (hidden or read-only property, bad value, new net without
    /// `create_nets`, locked item: unlock first, or use `include_locked`), `not_found`,
    /// `ambiguous_ref`, `revision_mismatch`.
    SetProperties {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD` such as `U3.2`.
        ids: Vec<String>,
        /// Property names and values, such as `{"Width": 0.25, "Net": "GND"}`.
        properties: BTreeMap<String, serde_json::Value>,
        /// Add a net the board lacks, rather than refuse it. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_nets: Option<bool>,
        /// Change locked items, and the pads and fields of locked footprints. Default false.
        /// `Locked` itself can always be set.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
    /// Add items, each a KiCad S-expression (`sexpr`) or a `kind` (track, arc, via, shape,
    /// text) with `properties` as `set_properties` takes them. All get new UUIDs. One undo
    /// step. Returns `revision`, `changed`, `added`, `nets_added`. Errors: `invalid_argument`
    /// (lone pad or field, bad property, new net without `create_nets`), `unsupported`
    /// (outline-font text).
    AddItems {
        /// The items, in order.
        items: Vec<NewItem>,
        /// Add a net the board lacks, rather than refuse it. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_nets: Option<bool>,
    },
    /// Delete items by UUID, footprint reference or `REF.PAD`. A pad leaves its footprint, which
    /// changes; a field is hidden, and mandatory fields can't go. One undo step. Returns `revision`,
    /// `changed`. Errors: `not_found`, `invalid_argument` (mandatory field, locked item: unlock
    /// first, or use `include_locked`), `unsupported` (tuning pattern).
    DeleteItems {
        /// UUIDs, footprint references such as `U3`, or pads as `REF.PAD` such as `U3.2`.
        ids: Vec<String>,
        /// Delete locked items, and the pads and fields of locked footprints. Default false.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_locked: Option<bool>,
    },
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
        /// `track`, `arc`, `via`, `shape` (a line) or `text`.
        kind: String,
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
pub const FRAME_COMMANDS: [&str; 14] = [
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
];

// The schema of a batch's commands. `Command::Batch` holds `Command`s, and the dispatcher
// refuses any kind but these with `batch_failed`.
/// A command that can go in a batch: `move_footprint`, `rotate_footprint`, `move_group`,
/// `set_properties`, `add_items` or `delete_items`.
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
