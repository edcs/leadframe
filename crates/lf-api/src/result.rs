// Ported from KiCad: none (Leadframe's public interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the commands return, and the change sets sent to every client after a change.

use std::collections::BTreeMap;

use lf_commit::Origin;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use lf_inspect::frame::{BoxMm, PointMm, ResolvedFrame};
pub use lf_inspect::{
    BoardOutline, ConnectedItem, ConnectedList, Found, FoundItem, Frame, Geometry, Measurement,
    NetInfo, NetList, Property, UnconnectedEnd, UnconnectedItem, UnconnectedList,
};

/// Which table a library row came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryScope {
    /// The user's global `fp-lib-table`, or a table nested in it.
    Global,
    /// The board's own `fp-lib-table`, or a table nested in it.
    Project,
}

/// One footprint library, as `list_libraries` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryRow {
    /// The library's nickname, the part of a library ID before the colon.
    pub name: String,
    pub scope: LibraryScope,
    /// The row's type: `KiCad` for a `.pretty` folder, the only kind that loads. A nested table
    /// that couldn't be read is `Table`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The URI as the table has it, with its variables.
    pub uri: String,
    pub description: String,
    /// False for a row the table disables.
    pub enabled: bool,
    /// True for a row the table hides, or that sits in a nested table it hides. A hidden row
    /// still loads.
    pub hidden: bool,
    /// True when the library's folder was found and Leadframe can read it.
    pub loads: bool,
    /// Why the row doesn't load, when it is enabled and doesn't: KiCad's words where it has
    /// them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A variable a library's URI may name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PathVariable {
    pub name: String,
    /// Empty when nothing defines it.
    pub value: String,
}

/// The result of `list_libraries`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryList {
    /// In KiCad's order.
    pub libraries: Vec<LibraryRow>,
    /// With `table`, the path variables the table's URIs name, and `KIPRJMOD` and KiCad's
    /// footprint and 3D model folders, by name. Left out of the merged list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<PathVariable>,
    /// Something to tell the user about where the libraries come from, such as a fetched
    /// library older than this Leadframe's pin and how to update it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

/// One pad of a library footprint, where its file puts it: the footprint's own frame, in
/// millimetres, Y down, with no board frame applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryPad {
    /// The pad's number; empty for a pad with none.
    pub number: String,
    /// `circle`, `rect`, `oval`, `trapezoid`, `roundrect`, `chamfered_rect` or `custom`.
    pub shape: String,
    /// `smd`, `thru_hole`, `connect`, `np_thru_hole` or `non_component`, as the footprint file says.
    #[serde(rename = "type")]
    pub kind: String,
    pub x: f64,
    pub y: f64,
}

/// The result of `get_library_footprint`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryFootprint {
    /// The library's nickname and the footprint's name, `Library:Name`.
    pub lib_id: String,
    pub description: String,
    pub keywords: String,
    /// The pads that map to a schematic pin, as KiCad's footprint chooser counts them: on
    /// copper, not a non-plated hole, and numbered as a pin is (`1`, `A1`, `A1_B12`). Pads
    /// that share a number count once. `pads` lists every pad.
    pub pad_count: usize,
    /// The distinct numbers among the pads on copper.
    pub unique_pad_count: usize,
    /// The width and height of the courtyard's box, or of the footprint's pads and shapes
    /// without its fields when it has no courtyard, in millimetres.
    pub size: PointMm,
    pub pads: Vec<LibraryPad>,
    /// The `.kicad_mod` file's text as it is on disk.
    pub sexpr: String,
}

/// One footprint `search_footprints` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FootprintHit {
    /// The library's nickname and the footprint's name, `Library:Name`.
    pub lib_id: String,
    pub description: String,
    pub keywords: String,
    /// The pads that map to a schematic pin, as `get_library_footprint` counts them.
    pub pad_count: usize,
}

/// The result of `search_footprints`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FootprintSearch {
    /// Best first, in the order KiCad's footprint chooser shows them: libraries by their best
    /// footprint, then each library's footprints. At most `limit`.
    pub items: Vec<FootprintHit>,
    /// How many footprints matched, `limit` aside.
    pub total: usize,
    /// More footprints matched than `items` holds.
    pub truncated: bool,
}

/// An open board. Returned by `open_board` and `new_board`, and listed by `list_open`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardInfo {
    /// The handle to pass as `board`: the file's path relative to the workspace directory.
    pub board: String,
    /// The file's absolute path.
    pub path: String,
    pub revision: u64,
    /// True when the board has changes that aren't saved.
    pub dirty: bool,
    /// False when saving would lose data; `save` then returns `lossy_save`.
    pub lossless_save: bool,
    /// Why saving would lose data, when it would.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lossy_reason: Option<String>,
    /// True when the board reads a project file: its sibling `.kicad_pro`, or a legacy `.pro`
    /// that KiCad migrates.
    pub project_loaded: bool,
    /// What the reader left out of the file or changed when it opened it, by kind, as KiCad's
    /// own reader does. Empty for most boards. Saving is allowed, and writes the board without
    /// what was left out.
    pub warnings: Vec<ReadWarning>,
}

/// Items of one kind that the reader left out of the file, or changed, when it opened it, or
/// that a save left out of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadWarning {
    /// `track_on_non_copper_layer` and `arc_on_non_copper_layer` (a track or arc track on a
    /// layer that isn't copper, left out), `straight_arc_read_as_segment` (an arc track whose
    /// points are in line, read as a straight track), `zone_without_outline` (a zone with no
    /// corners, left out), `generator_without_members` (a tuning pattern or via stack with no
    /// members, left out), `unknown_layer_read_as_rescue` (a layer name the board hasn't
    /// got, read as the Rescue layer), `pad_orphaned_net` (a pad whose legacy net number and
    /// net name disagree, read with no net), `legacy_stroked_fill_kept` (an old zone fill drawn
    /// with a stroke, kept as written where KiCad grows it), `fill_segments_dropped` (an old
    /// zone fill made of segments, left out where KiCad turns it into polygons),
    /// `net_reassigned` (a track, arc, via or copper shape given the net of the pads its copper
    /// joins, as KiCad gives it when it reads a board) or `stray_temp_file` (temporary files
    /// beside the board that a save left behind). A save
    /// adds `embedded_font_not_saved` (font files embedded in a board whose `embedded_fonts`
    /// is off, left out of the file).
    pub kind: String,
    /// How many items, or layer names, of this kind.
    pub count: u64,
}

impl From<lf_pcb_io::ReadDrop> for ReadWarning {
    fn from(drop: lf_pcb_io::ReadDrop) -> ReadWarning {
        ReadWarning {
            kind: drop.kind.to_string(),
            count: drop.count as u64,
        }
    }
}

/// The result of `list_open`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpenBoards {
    pub boards: Vec<BoardInfo>,
}

/// One enabled layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerInfo {
    /// The canonical name, such as `F.Cu`.
    pub name: String,
    /// The name the user gave the layer, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    /// `signal`, `power`, `mixed`, `jumper` or `user` for copper layers; `user` and the like
    /// for the others, as the board file says.
    pub kind: String,
}

/// The result of `board_summary`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardSummary {
    pub board: String,
    pub revision: u64,
    pub dirty: bool,
    /// The enabled layers, in the order of their KiCad layer IDs.
    pub layers: Vec<LayerInfo>,
    pub copper_layers: usize,
    /// The bounding box of the board outline (shapes on Edge.Cuts), or absent when the board
    /// has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_bbox_mm: Option<BoxMm>,
    /// Item counts by type (`footprint`, `pad`, `track`, `via`, `zone`, ...).
    pub counts: BTreeMap<String, usize>,
    /// Parts of the file this version keeps as text without understanding them. They are
    /// written back unchanged.
    pub raw_nodes: usize,
    /// The number of nets.
    pub nets: usize,
    /// The number of missing connections: the lines KiCad's ratsnest draws, which
    /// `list_unconnected` lists.
    pub unconnected: usize,
    pub aux_origin_mm: PointMm,
    pub grid_origin_mm: PointMm,
    pub project_loaded: bool,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
}

/// A footprint as `list_footprints` lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FootprintSummary {
    /// The footprint's UUID.
    pub id: String,
    pub reference: String,
    pub value: String,
    /// The library ID, such as `Package_TO_SOT_THT:TO-220-3_Horizontal_TabDown`.
    pub lib_id: String,
    /// The anchor, in millimetres.
    pub position_mm: PointMm,
    /// Degrees, counter-clockwise, in (-180, 180].
    pub rotation_deg: f64,
    /// `front` or `back`.
    pub side: String,
    pub locked: bool,
    /// An approximate bounding box from the footprint's pads and drawn shapes; absent when it
    /// has neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox_mm: Option<BoxMm>,
}

/// The result of `list_footprints`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FootprintList {
    pub revision: u64,
    pub footprints: Vec<FootprintSummary>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
}

/// A pad with its board position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PadInfo {
    pub id: String,
    /// The pad number, such as `1` or `A12`; empty for a pad without one.
    pub number: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    pub position_mm: PointMm,
    /// Degrees, counter-clockwise.
    pub rotation_deg: f64,
    /// The pad's size on its first copper layer, before rotation.
    pub size_mm: PointMm,
    /// `pth`, `smd`, `conn`, `npth` or `none`.
    pub attribute: String,
}

/// A footprint field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FieldInfo {
    pub name: String,
    pub text: String,
}

/// A 3D model on a footprint, as `get_item` gives it and `set_footprint_models` takes it.
/// Everything but the file name has KiCad's default when left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FootprintModel {
    /// The model file, as the board file names it, such as
    /// `${KICAD10_3DMODEL_DIR}/x.3dshapes/y.step` or `kicad-embed://y.step`.
    pub filename: String,
    /// Whether the model is shown. Default true.
    #[serde(default = "shown")]
    pub show: bool,
    /// From 0 (clear) to 1 (solid, the default).
    #[serde(default = "solid")]
    pub opacity: f64,
    /// The offset in millimetres, x, y and z, whatever the frame.
    #[serde(default)]
    pub offset: [f64; 3],
    /// The scale factors, x, y and z. Default 1, 1, 1.
    #[serde(default = "unscaled")]
    pub scale: [f64; 3],
    /// The rotation in degrees about x, y and z, as the board file holds it: KiCad's 3D model
    /// page shows the opposite sign.
    #[serde(default)]
    pub rotation: [f64; 3],
}

fn shown() -> bool {
    true
}

fn solid() -> f64 {
    1.0
}

fn unscaled() -> [f64; 3] {
    [1.0; 3]
}

impl From<&lf_board::Model3D> for FootprintModel {
    fn from(model: &lf_board::Model3D) -> Self {
        FootprintModel {
            filename: model.filename.clone(),
            show: model.show,
            opacity: model.opacity,
            offset: model.offset,
            scale: model.scale,
            rotation: model.rotation,
        }
    }
}

/// A footprint as `get_item` describes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FootprintDetail {
    #[serde(flatten)]
    pub summary: FootprintSummary,
    pub fields: Vec<FieldInfo>,
    pub pads: Vec<PadInfo>,
    /// The 3D models, in order.
    #[serde(default)]
    pub models: Vec<FootprintModel>,
}

/// One property as `describe_properties` lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PropertyInfo {
    /// KiCad's name, as its Properties panel shows it, and `get_item` and `set_properties`
    /// name it.
    pub name: String,
    /// KiCad's group, such as `Basic Properties`.
    pub group: String,
    /// The value's type: `length`, `coord`, `angle`, `area`, `int`, `float`, `ratio`, `bool`,
    /// `text`, `choice`, `layer`, `layerset`, `net` or `color`.
    pub r#type: String,
    /// The unit of a number: `mm` for a length or a coordinate, `deg` for an angle, `mm2` for
    /// an area. Left out for the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The names a choice or a layer takes. Empty for the rest, a net included.
    pub choices: Vec<String>,
    /// True when the property can't be set: its class has no setter, or, for an item, the item
    /// doesn't allow it now.
    pub read_only: bool,
    /// When the property shows, in words, if it doesn't always show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_when: Option<String>,
    /// For an item: whether the item shows the property now. Left out for a kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<bool>,
    /// True for a footprint's user field, whose name `set_properties` reads as another item's
    /// property when an item it names has that property. Left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dynamic: bool,
}

/// How a padstack's copper shapes differ between layers: KiCad's `PadStackType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PadStackMode {
    /// One shape on every copper layer, given as the `F.Cu` entry.
    Normal,
    /// A shape each for `F.Cu`, the inner layers (given as `In1.Cu`) and `B.Cu`.
    FrontInnerBack,
    /// Any copper layer can have its own shape; a layer without an entry takes `F.Cu`'s.
    Custom,
}

/// A pad's shape on one copper layer: KiCad's `PadStackShape`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PadStackShape {
    Circle,
    Rectangle,
    Oval,
    Trapezoid,
    Roundrect,
    ChamferedRect,
    Custom,
}

/// The corners a `chamfered_rect` has cut off, as the pad lies before it turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChamferedCorners {
    #[serde(default)]
    pub top_left: bool,
    #[serde(default)]
    pub top_right: bool,
    #[serde(default)]
    pub bottom_left: bool,
    #[serde(default)]
    pub bottom_right: bool,
}

/// A size or offset of a pad's shape, in millimetres along the pad's own axes. The request's
/// frame doesn't turn it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PadVectorMm {
    pub x: f64,
    pub y: f64,
}

/// One copper layer of a padstack: KiCad's `PadStackLayer`. Given to `set_padstack`, a
/// value left out stays as the layer had it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PadStackLayer {
    /// The copper layer, such as `F.Cu`.
    pub layer: String,
    pub shape: PadStackShape,
    /// The shape's size, or the anchor's for a `custom` shape, in millimetres.
    pub size_mm: PadVectorMm,
    /// The corner radius as a fraction of the shorter side, 0 to 0.5, for `roundrect` and
    /// `chamfered_rect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_rounding_ratio: Option<f64>,
    /// The chamfer as a fraction of the shorter side, 0 to 0.5, for `chamfered_rect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamfer_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamfered_corners: Option<ChamferedCorners>,
    /// The shape's centre from the pad's position (its hole), in the pad's own axes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_mm: Option<PadVectorMm>,
    /// A `trapezoid`'s difference between its sides, on one axis: the other is 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trapezoid_delta_mm: Option<PadVectorMm>,
    /// The anchor of a `custom` shape: `circle` or `rectangle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_anchor_shape: Option<PadStackShape>,
}

/// Which annular rings a via keeps on layers it isn't connected on: KiCad's
/// `UNCONNECTED_LAYER_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnconnectedLayers {
    KeepAll,
    RemoveExceptStartAndEnd,
    RemoveAll,
    StartEndOnly,
}

/// A pad's or a via's padstack, as `get_item` gives it and `set_padstack` takes it: KiCad's
/// `PadStack`, without the hole and the settings the item's properties hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PadStack {
    pub mode: PadStackMode,
    /// The board layers the pad is on. `*.Cu` stands for every copper layer. Empty for a via.
    pub layers: Vec<String>,
    pub copper_layers: Vec<PadStackLayer>,
    /// A via's annular rings; a pad's are its `Copper Layers` property. Left out, the via
    /// keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unconnected_layers: Option<UnconnectedLayers>,
}

/// A zone's settings, as `get_item` gives them and `set_zone_settings` takes them: what
/// KiCad's three zone dialogs edit. `get_item` gives those of the zone's kind: every zone's
/// `layers` to `hatch_pitch_mm`, a filled zone's `corner_smoothing` to
/// `hatch_smoothing_amount`, a copper zone's `net` to `hatch_offsets`, and a rule area's
/// `keep_out` and `placement`. In a command, a setting left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoneSettings {
    /// The layers the zone is on: copper for a copper zone, others for a non-copper zone,
    /// any for a rule area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<String>>,
    /// The zone's name, taken as given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the zone is locked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    /// How the outline is drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_display: Option<ZoneOutlineDisplay>,
    /// The spacing of the outline's hatch marks, 0.1 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch_pitch_mm: Option<f64>,
    /// How the outline's corners are smoothed in the fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_smoothing: Option<ZoneCornerSmoothing>,
    /// The chamfer's distance or the fillet's radius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius_mm: Option<f64>,
    /// The narrowest copper or shape the fill keeps; at least 0.025 on a copper zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width_mm: Option<f64>,
    /// Solid, or a hatch pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_mode: Option<ZoneFill>,
    /// The hatch's angle, which a `frame` doesn't turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch_orientation_deg: Option<f64>,
    /// The width of a hatch pattern's lines; at least `min_width_mm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch_width_mm: Option<f64>,
    /// The gap between a hatch pattern's lines; at least `min_width_mm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch_gap_mm: Option<f64>,
    /// The hatch corners' smoothing effort, 0 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch_smoothing_level: Option<i32>,
    /// How far the hatch corners are smoothed, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch_smoothing_amount: Option<f64>,
    /// Empty for no net.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// The fill's clearance from other copper, 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_mm: Option<f64>,
    /// How the fill connects to the pads of its net.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_connection: Option<ZonePadConnection>,
    /// The gap a thermal relief leaves around a pad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_gap_mm: Option<f64>,
    /// The width of a thermal relief's spokes; at least `min_width_mm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoke_width_mm: Option<f64>,
    /// Which unconnected islands of the fill are removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub island_removal: Option<ZoneIslandRemoval>,
    /// The area under which `below_area_limit` removes an island.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_island_area_mm2: Option<f64>,
    /// The hatch's offset on each layer that has one. Given, it replaces them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hatch_offsets: Option<Vec<ZoneHatchOffset>>,
    /// What a rule area keeps out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_out: Option<ZoneKeepOut>,
    /// What a rule area places in itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<ZonePlacement>,
}

/// How a zone's outline is drawn. KiCad's dialogs offer all but `invisible`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneOutlineDisplay {
    Line,
    Hatched,
    FullyHatched,
    Invisible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneCornerSmoothing {
    None,
    Chamfer,
    Fillet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneFill {
    Solid,
    Hatch,
}

/// How a copper zone connects to the pads of its net.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZonePadConnection {
    Solid,
    ThermalReliefs,
    /// Thermal reliefs for plated through-hole pads, solid for the rest.
    ThermalReliefsPth,
    None,
}

/// Which unconnected islands of a copper zone's fill are removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneIslandRemoval {
    Always,
    Never,
    /// Those smaller than `min_island_area_mm2`.
    BelowAreaLimit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoneHatchOffset {
    pub layer: String,
    pub x_mm: f64,
    pub y_mm: f64,
}

/// What a rule area keeps out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoneKeepOut {
    pub tracks: bool,
    pub vias: bool,
    pub pads: bool,
    pub zone_fills: bool,
    pub footprints: bool,
}

/// What a rule area places in itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZonePlacement {
    pub enabled: bool,
    pub source_type: ZonePlacementSource,
    /// The sheet's, component class's, group's or design block's name.
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZonePlacementSource {
    SheetName,
    ComponentClass,
    Group,
    DesignBlock,
}

/// The result of `describe_properties`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PropertyList {
    /// The kind the properties are of: the one asked for, or the item's.
    pub kind: String,
    /// For a `generator` or a `dimension`, the subclass the properties are of, since each has
    /// a table of its own: `kind` alone describes a `via_stack` generator and an `aligned`
    /// dimension, and `id` gives the item's own subclass and table. Left out for the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    /// In KiCad's panel order.
    pub properties: Vec<PropertyInfo>,
}

/// The result of `get_item`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemDetail {
    pub id: String,
    /// The item's type: `footprint`, `pad`, `track`, `via`, `zone`, `shape`, ...
    pub kind: String,
    /// The item that owns this one (a pad's footprint), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The item as a saved file writes it, except that every item carries its id as
    /// `(uuid ...)`. An item a footprint owns is given in the footprint's frame, as the board
    /// file holds it. Null for an item KiCad writes nothing for, such as an empty group.
    pub sexpr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint: Option<FootprintDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad: Option<PadInfo>,
    /// A pad's layers and copper shapes, or a via's diameters, as `set_padstack` takes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padstack: Option<PadStack>,
    /// A zone's settings, as `set_zone_settings` takes them. Left out for a copper thieving
    /// zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_settings: Option<Box<ZoneSettings>>,
    /// The item's exact shape, in the frame. Lengths are in millimetres, angles in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<Geometry>,
    /// The item's properties, as KiCad's Properties panel lists them, in its order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<Vec<Property>>,
    /// True when the shape is a stand-in: a barcode, a reference image that isn't a PNG or
    /// JPEG it can decode (one too large included), drawn as a labelled outline, or text in an
    /// outline font without glyphs for what it shows (no font was found to lay it out),
    /// measured with the stroke font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approximate: Option<bool>,
    /// The classes of the item's net, for an item that carries a net.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_classes: Option<Vec<String>>,
    /// For a pad or a via, the copper layers it really has copper on. One that removes its
    /// unused layers has none on a layer where nothing connects to it, though it is still on
    /// that layer (`layers` in `find_items` lists it there). An unplated pad has none on a layer
    /// where it is a round pad on a round hole or an oval pad on an oblong hole, with no offset
    /// and no bigger than the hole, though its geometry keeps its shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copper_layers: Option<Vec<String>>,
    /// For a zone, true when a property the fill depends on, or a pad, track, via, shape or
    /// zone on one of its layers near it, changed after the fill was made: the fill shown is
    /// the old one until the zone is filled again. False for a rule area, which has no fill.
    /// Never saved to the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_stale: Option<bool>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
}

/// A changed top-level item, in brief.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemSummary {
    pub id: String,
    pub kind: String,
    /// True when the change removed the item.
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_mm: Option<PointMm>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_deg: Option<f64>,
}

/// The result of every command that changes the board and has no result of its own:
/// `move_footprint`, `rotate_footprint`, the moves, turns and flips of items, `batch`, `undo` and
/// `redo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mutation {
    /// The board's revision afterwards. A command that changes nothing leaves it as it was.
    pub revision: u64,
    /// The top-level items that changed, with those whose net the change spread through copper.
    /// A change to a pad or field shows as its footprint.
    pub changed: Vec<ItemSummary>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    /// Each face that outline-font text the call laid out again asked for, and the font it was
    /// laid out in: `{"Ubuntu Sans": "Noto Sans"}`. Where bold or italic text in one face was
    /// laid out in another font, the regular style's font is named. Left out when the call laid
    /// no text out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts_used: BTreeMap<String, String>,
}

/// The result of `mirror_items`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MirrorItemsResult {
    /// The board's revision afterwards. A call that changes nothing leaves it as it was.
    pub revision: u64,
    /// The top-level items that changed, with those whose net the change spread through copper.
    pub changed: Vec<ItemSummary>,
    /// The named items left as they were, in the order named: footprints, and what KiCad's
    /// mirror can't mirror (targets, dimensions, barcodes, groups holding a footprint).
    pub skipped: Vec<String>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
}

/// The result of `edit_tracks_and_vias`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EditTracksAndViasResult {
    /// The board's revision afterwards. A call that changes nothing leaves it as it was.
    pub revision: u64,
    /// The tracks, arcs and vias that changed, with those whose net the change spread through
    /// copper.
    pub changed: Vec<ItemSummary>,
    /// The UUIDs of the locked items the edit would have changed and left alone, in the board's
    /// order. Empty with `include_locked`.
    pub skipped: Vec<String>,
}

/// The result of `edit_text_and_graphics`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EditTextAndGraphicsResult {
    /// The board's revision afterwards. A call that changes nothing leaves it as it was.
    pub revision: u64,
    /// The items that changed; a change to a footprint's field or drawing shows as the
    /// footprint.
    pub changed: Vec<ItemSummary>,
    /// The items the edit would have changed and left alone, in the order the dialog visits
    /// them, each with the reason.
    pub skipped: Vec<SkippedItem>,
    /// Each face that outline-font text the call laid out again asked for, and the font it was
    /// laid out in: `{"Ubuntu Sans": "Noto Sans"}`. Where bold or italic text in one face was
    /// laid out in another font, the regular style's font is named. Left out when the call laid
    /// no text out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts_used: BTreeMap<String, String>,
}

/// The result of `cleanup_tracks_and_vias`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CleanupTracksAndViasResult {
    /// The board's revision afterwards; absent for a dry run. A cleanup that changes nothing
    /// leaves it as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// The items that changed: the deleted ones and the tracks merges lengthened. Empty for a
    /// dry run.
    pub changed: Vec<ItemSummary>,
    /// What the cleanup did, or would do, in KiCad's order: one entry for each reason an item
    /// is cleaned, so an item can be listed more than once.
    pub items: Vec<CleanupItem>,
}

/// One change of `cleanup_tracks_and_vias`, as a line of KiCad's dialog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CleanupItem {
    /// `track`, `arc` or `via`.
    pub kind: String,
    /// The item's UUID. A merge names the track that stays and takes the other's length.
    pub id: String,
    /// KiCad's message, such as `Remove track not connected at both ends`.
    pub reason: String,
}

/// The result of `remove_unused_pads`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RemoveUnusedPadsResult {
    /// The board's revision afterwards. A call that changes nothing leaves it as it was.
    pub revision: u64,
    /// The vias and footprints that changed; a change to a pad shows as its footprint.
    pub changed: Vec<ItemSummary>,
    /// The items left alone, each with the reason: locked vias and pads (without
    /// `include_locked`), and named items that are neither vias, pads nor footprints.
    pub skipped: Vec<SkippedItem>,
}

/// The result of `change_track_width`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangeTrackWidthResult {
    /// The board's revision afterwards. A call that changes nothing leaves it as it was.
    pub revision: u64,
    /// The tracks, arcs and vias that changed, with those whose net the change spread through
    /// copper.
    pub changed: Vec<ItemSummary>,
    /// The named items that aren't tracks, arcs or vias, as given, in the order named.
    pub skipped: Vec<String>,
}

/// The result of `change_track_layer`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangeTrackLayerResult {
    /// The board's revision afterwards. A call that changes nothing leaves it as it was.
    pub revision: u64,
    /// The tracks and arcs that changed, with those whose net the change spread through copper.
    pub changed: Vec<ItemSummary>,
    /// The layer the tracks went to, such as `In1.Cu`; absent when no track was named, or when
    /// the first one's layer is off the board's copper stack, which moves nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    /// The named items that aren't tracks, arcs or vias, as given, in the order named.
    pub skipped: Vec<String>,
}

/// An item a board-wide tool left alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SkippedItem {
    /// The item's UUID.
    pub id: String,
    /// Why it was left alone.
    pub reason: String,
}

/// The result of `duplicate_items`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DuplicateItemsResult {
    /// The board's revision afterwards.
    pub revision: u64,
    /// The top-level items that changed: the copies, a group a copy joined, and those whose net
    /// the change spread through copper.
    pub changed: Vec<ItemSummary>,
    /// The UUID of each copy, in the order the originals were named. A pad's footprint, a
    /// member of a group also named, or an item named twice gives one copy.
    pub added: Vec<String>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    /// Each face that outline-font text the call laid out again asked for, and the font it was
    /// laid out in: `{"Ubuntu Sans": "Noto Sans"}`. Where bold or italic text in one face was
    /// laid out in another font, the regular style's font is named. Left out when the call laid
    /// no text out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts_used: BTreeMap<String, String>,
}

/// What `exchange_footprints` did to one footprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExchangeStatus {
    /// Replaced, and different from what it was.
    Updated,
    /// Replaced by a library footprint it already matched.
    Unchanged,
    /// Its library footprint wasn't found; it was left as it was.
    NotFound,
}

/// The pads an update moves, adds or removes, compared in the library frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PadChanges {
    pub moved: usize,
    pub added: usize,
    pub removed: usize,
}

/// One footprint `exchange_footprints` took.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExchangedFootprint {
    /// The footprint's UUID, which the new footprint keeps.
    pub id: String,
    /// Its reference designator.
    pub reference: String,
    /// The library link it had.
    pub from: String,
    /// The library link it has now, or would have had.
    pub to: String,
    pub status: ExchangeStatus,
    /// Whether it was shifted or turned to keep its pads in place.
    pub shifted: bool,
    /// In `"update"` mode, the pads the update moved, added or removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pads: Option<PadChanges>,
}

/// The result of `exchange_footprints`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExchangeReport {
    /// The footprints taken, the board's last first, as KiCad goes through them.
    pub footprints: Vec<ExchangedFootprint>,
    /// The board's revision afterwards: the same as before when nothing changed. Absent for
    /// a dry run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// Each face that outline-font text the call laid out again asked for, and the font it was
    /// laid out in: `{"Ubuntu Sans": "Noto Sans"}`. Where bold or italic text in one face was
    /// laid out in another font, the regular style's font is named. Left out when the call laid
    /// no text out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts_used: BTreeMap<String, String>,
}

/// The result of `place_footprint`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaceFootprintResult {
    /// The board's revision afterwards.
    pub revision: u64,
    /// The top-level items that changed: the new footprint.
    pub changed: Vec<ItemSummary>,
    /// The new footprint's UUID.
    pub added: Vec<String>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    /// Each face that outline-font text the call laid out again asked for, and the font it was
    /// laid out in: `{"Ubuntu Sans": "Noto Sans"}`. Where bold or italic text in one face was
    /// laid out in another font, the regular style's font is named. Left out when the call laid
    /// no text out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts_used: BTreeMap<String, String>,
}

/// The result of `group_items`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupItemsResult {
    /// The board's revision afterwards.
    pub revision: u64,
    /// The top-level items that changed: the new group, and a group or generator an item
    /// left for it.
    pub changed: Vec<ItemSummary>,
    /// The new group's UUID.
    pub group: String,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
}

/// The result of `copy_items`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopyItemsResult {
    /// The clipboard text, as KiCad's Copy gives it: `(kicad_pcb ...)` with the board's layers
    /// and the copies.
    pub text: String,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
}

/// The result of `paste`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PasteResult {
    /// The board's revision afterwards.
    pub revision: u64,
    /// The top-level items that changed: the new ones.
    pub changed: Vec<ItemSummary>,
    /// The UUID of each pasted item that isn't in a pasted group, in the clipboard's order.
    pub added: Vec<String>,
    /// The nets the paste added to the board: those the clipboard names and the board lacked.
    pub nets_added: Vec<String>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    /// Each face that outline-font text the call laid out again asked for, and the font it was
    /// laid out in: `{"Ubuntu Sans": "Noto Sans"}`. Where bold or italic text in one face was
    /// laid out in another font, the regular style's font is named. Left out when the call laid
    /// no text out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts_used: BTreeMap<String, String>,
}

/// A property `set_properties` left alone on an item that doesn't have it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Skipped {
    /// The item's UUID.
    pub id: String,
    /// The property's name.
    pub property: String,
}

/// A changed item whose copper now touches copper of another net.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Short {
    /// The changed item's UUID.
    pub id: String,
    /// Its net.
    pub net: String,
    /// The UUID of the item it touches.
    pub touches: String,
    /// That item's net.
    pub other_net: String,
}

/// The result of `set_properties`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetPropertiesResult {
    /// The board's revision afterwards; the same when nothing changed.
    pub revision: u64,
    /// The top-level items that changed, with those whose net the change spread through copper.
    /// A change to a pad or field shows as its footprint.
    pub changed: Vec<ItemSummary>,
    /// Each property an item doesn't have, by item.
    pub skipped: Vec<Skipped>,
    /// Each changed item that now touches copper of another net, with what it touches.
    pub shorted: Vec<Short>,
    /// The nets the call added to the board, with `create_nets`.
    pub nets_added: Vec<String>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    /// Each face that outline-font text the call laid out again asked for, and the font it was
    /// laid out in: `{"Ubuntu Sans": "Noto Sans"}`. Where bold or italic text in one face was
    /// laid out in another font, the regular style's font is named. Left out when the call laid
    /// no text out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts_used: BTreeMap<String, String>,
}

/// The result of `add_items`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AddItemsResult {
    /// The board's revision afterwards.
    pub revision: u64,
    /// The top-level items that changed: the new ones, with those whose net the change spread
    /// through copper.
    pub changed: Vec<ItemSummary>,
    /// The UUID of each new item, in the order the call gave them.
    pub added: Vec<String>,
    /// Each changed item that now touches copper of another net: `{id, net, touches,
    /// other_net}`, as `set_properties` lists them.
    pub shorted: Vec<Short>,
    /// The nets the call added to the board, with `create_nets`.
    pub nets_added: Vec<String>,
    /// The frame the coordinates are in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    /// Each face that outline-font text the call laid out again asked for, and the font it was
    /// laid out in: `{"Ubuntu Sans": "Noto Sans"}`. Where bold or italic text in one face was
    /// laid out in another font, the regular style's font is named. Left out when the call laid
    /// no text out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fonts_used: BTreeMap<String, String>,
}

/// The result of `save`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Saved {
    /// The board file written.
    pub path: String,
    /// The project file, when the save wrote it too. Left out when the project was left as it
    /// was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    /// The revision that was saved.
    pub revision: u64,
    /// What the save left out of the file on purpose, by kind, in the form `open_board` uses
    /// for `warnings`. Left out of the result when there is nothing to report.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ReadWarning>,
}

/// The result of `render_png`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderedPng {
    /// The picture, a PNG file, base64-encoded.
    pub png: String,
    /// The picture's width in pixels.
    pub width: u32,
    /// The picture's height in pixels.
    pub height: u32,
    /// The board point at the middle of the picture, `[x, y]` in millimetres.
    pub center: [f64; 2],
    /// How many millimetres the picture's width covers.
    pub width_mm: f64,
    /// How many millimetres the picture's height covers.
    pub height_mm: f64,
    /// The layers drawn, by name.
    pub layers: Vec<String>,
    /// The board's revision the picture shows.
    pub revision: u64,
    /// The frame `center` is in, when the command was given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
}

/// The result of `find_items`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FoundItems {
    /// The board's revision the items were found in.
    pub revision: u64,
    /// The frame the positions and boxes are in.
    pub frame: Frame,
    #[serde(flatten)]
    pub found: Found,
}

/// The result of `measure`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Measured {
    /// The board's revision measured.
    pub revision: u64,
    /// The frame the deltas are in.
    pub frame: Frame,
    #[serde(flatten)]
    pub measurement: Measurement,
}

/// The result of `board_outline`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OutlineResult {
    /// The board's revision the outline was read at.
    pub revision: u64,
    /// The frame the coordinates are in.
    pub frame: Frame,
    #[serde(flatten)]
    pub outline: BoardOutline,
}

/// What changed in one step, sent to every client of the board so it can update its copy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangeSet {
    /// The board's revision after the change.
    pub revision: u64,
    /// Who made the change.
    pub origin: Origin,
    /// The changed top-level items. A change to an owned item (a pad) is given as its owner.
    pub items: Vec<ChangedItem>,
    /// The nets the board gained since the last change set, in the board's order, which is
    /// how its connectivity numbers them. Left out when there are none. A client that keeps
    /// the server's net order adds these, in this order, before it reads the items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nets: Vec<String>,
    /// The nets the change renamed, each as `[old, new]`, in order. Left out when there are
    /// none. A renamed net keeps its place in the board's order. A client renames these before
    /// it adds `nets` and reads the items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nets_renamed: Vec<(String, String)>,
    /// The nets the change took off the board, as `delete_net` and an undo of `set_properties`
    /// with `create_nets` do. Left out when there are none. A client that keeps the server's
    /// net order removes these after it reads the items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nets_removed: Vec<String>,
    /// The change to the board's setup and the project's settings, as `set_board_setup` and
    /// its undo make. Left out when the change made none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupChanged>,
    /// The UUIDs of every zone whose fill is out of date after the change, as `get_item`'s
    /// `fill_stale` says: the full list each time, empty when none are.
    #[serde(default)]
    pub stale_fills: Vec<String>,
}

/// What a change set says of a change to Board Setup: each part it changed, as it is now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetupChanged {
    /// The board's header sections (general, paper, title block, layers, setup, properties and
    /// variants) in replica text: a `kicad_pcb` with no items. A client takes its layers,
    /// design settings and properties. Left out when the board's setup didn't change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    /// The board's `embedded_fonts` and its own embedded files, with their data, in replica
    /// text: a `kicad_pcb` with no items. Left out when neither changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded: Option<String>,
    /// The project's whole settings tree, as the `.kicad_pro` holds it, or KiCad's default
    /// project for a board with no project file. Left out when the project didn't change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<serde_json::Value>,
    /// The text variables the board reads now, as a snapshot gives them: the project's, except
    /// for a board with no project file whose project is as it was read, which reads only a
    /// legacy `.pro`'s. Left out when the project didn't change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_variables: Option<BTreeMap<String, String>>,
    /// The net classes and assignments the board reads now, as a snapshot gives them, in the
    /// `.kicad_pro`'s `net_settings` form; empty for a board with no project file whose project
    /// is as it was read. Left out when the project didn't change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_settings: Option<serde_json::Value>,
    /// Whether the board reads its nets' classes (a via's drill) from `net_settings`, as a
    /// snapshot says: false for a board with no project file whose project is as it was read,
    /// which reads the classes its own file holds, if it is old enough to hold any. Sent with
    /// `net_settings`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_classes: Option<bool>,
}

/// The result of `get_board_setup`: one page of Board Setup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardSetupPage {
    /// The page's name, as the command gave it.
    pub page: String,
    /// The page's fields, by the panel's labels in snake case.
    pub fields: serde_json::Value,
}

/// The result of `set_board_setup`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetupMutation {
    /// The board's revision afterwards. A call that changes nothing leaves it as it was.
    pub revision: u64,
    /// The top-level items the change changed or removed.
    pub changed: Vec<ItemSummary>,
    /// The UUIDs of the items the change removed, as dropping a layer removes the items on it.
    /// Empty for a page that removes nothing.
    pub removed: Vec<String>,
}

/// One changed top-level item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedItem {
    /// The item's UUID.
    pub id: String,
    /// True when the change removed the item; `sexpr` is then null.
    pub deleted: bool,
    /// The whole item, children included, in Leadframe's replica text, which gives a reader
    /// exactly the server's item. It differs from a saved file: every item (children and
    /// teardrop zones too) carries its ID as its `(uuid ...)`; nothing is sorted; a pad adds
    /// `transport_lib_at`; zone-layer overrides come as `transport_zone_layers` in place of
    /// `zone_layer_connections`; items on the outer copper pair name `F.Cu` and `B.Cu` where a
    /// save writes `*.Cu`; a via with no drill of its own has no `drill`. It isn't a file to
    /// save: `get_item` and saving give the saved-file form. Null when the item was deleted,
    /// and for an item that is on the board but that KiCad writes nothing for, such as an
    /// empty group.
    pub sexpr: Option<String>,
}
