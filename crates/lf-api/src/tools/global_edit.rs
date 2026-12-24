// Ported from KiCad: pcbnew/dialogs/dialog_global_edit_tracks_and_vias.cpp (DIALOG_GLOBAL_EDIT_TRACKS_AND_VIAS::TransferDataFromWindow, visitItem, processItem, buildFilterLists), pcbnew/edit_track_width.cpp (PCB_EDIT_FRAME::SetTrackSegmentWidth), pcbnew/pcb_track.cpp (PCB_TRACK::GetWidthConstraint, PCB_VIA::GetWidthConstraint, GetDrillConstraint, SetSizeFromRules), pcbnew/drc/drc_engine.cpp (DRC_ENGINE::loadImplicitRules: the board setup, micro-via and net class track width, diff pair width, via diameter and hole size rules; MatchDpSuffix), pcbnew/pcbexpr_functions.cpp (inDiffPairFunc), pcbnew/board_design_settings.cpp (GetCurrentTrackWidth, GetCurrentViaSize, GetCurrentViaDrill, the `rules.min_*` parameters), common/netclass.cpp (ContainsNetclassWithName, the default class values), common/project/net_settings.cpp (makeEffectiveNetclass, addMissingDefaults), pcbnew/dialogs/panel_setup_tracks_and_vias.cpp (the predefined via sizes' ValidateViaParameters), pcbnew/dialogs/dialog_global_edit_text_and_graphics.cpp (DIALOG_GLOBAL_EDIT_TEXT_AND_GRAPHICS::TransferDataFromWindow, visitItem, processItem), pcbnew/pcb_text.cpp, pcb_textbox.cpp, pcb_shape.cpp, pcb_dimension.cpp and pcb_barcode.cpp (StyleFromSettings), common/string_utils.cpp (WildCompareString) @ 717864d
// Deliberate differences: KiCad's dialog checks no locks and edits locked tracks and vias; here a locked item (one in a locked group or generator too) that the edit would change is left alone and listed in `skipped`, unless `include_locked`, which gives KiCad's result. The dialog offers only the board's predefined track widths and via sizes; the command takes any width, or any via size and drill, of at least 0.001 mm, with the drill under the size, as the predefined sizes' validation asks; as each predefined via size does, `via_size` and `via_drill` come together. "Selected items only" is the items named in `selected_items`, with the members of groups and generators named. Custom rules (`.kicad_dru`) and tuning profile rules aren't read: the net class path takes the net class's values pinned to the board setup minimums, as KiCad's implicit rules give them. The net class filter compares class names exactly, where `ContainsNetclassWithName` uses `wxString::Matches`, so a class whose name holds `*` or `?` would match as a pattern there. The via annular rings and via protection features settings aren't offered. A net or class the board lacks is refused, where the dialog's lists can't name one. In Edit Text & Graphics Properties: KiCad's dialog checks no locks either; a locked item (`IsLocked()`) that the edit would change is left alone and listed in `skipped` with the reason, unless `include_locked`. Outline-font text that a change would lay out again (any setter that clears the render cache) is left alone and listed too, as its glyphs can't be laid out yet, and so is stroke-font text given an outline font. The scope's kinds all default to true while none is asked for, where the dialog remembers its ticks. Table cells aren't edited. Keep upright isn't set on a footprint's text box. Center on footprint moves footprint text and fields, not text boxes or dimensions, to the centre of the footprint's box without text (`GetCenter`) as it was before the edit. A text box's line width is set as its stored border width, where KiCad scales it by a scaled footprint's scale. A font is set by name, where the dialog picks the face's bold or italic variant. A layer the board hasn't enabled, or a negative line width or thickness, is refused, where the dialog's lists can't name one and its boxes take any value. The project's `defaults` are read where it has them and in range, and the board's kept otherwise, where KiCad takes the compiled defaults.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `edit_tracks_and_vias`: KiCad's Edit Track & Via Properties dialog, which sets the width and
//! layer of tracks and the size of vias across the board, or sets them to their net classes'
//! values. `edit_text_and_graphics`: its Edit Text & Graphics Properties dialog, which sets the
//! layer, line width and text style of fields, text, graphics and dimensions, or sets them to
//! Board Setup's defaults for their layers.

use std::collections::HashSet;

use lf_board::eda_text::{TEXT_MAX_SIZE_MM, TEXT_MIN_SIZE_MM, is_stroke_font_name};
use lf_board::item_box::item_box;
use lf_board::project::{NetClass, ProjectSettings};
use lf_board::{
    Board, BoardChild, BoardItem, FieldId, Footprint, ItemId, LayerClass, PcbLayerId, Via, ViaType,
};
use lf_commit::Change;
use lf_geom::{IU_PER_MM, ki_round, mm_to_iu};
use lf_inspect::{Inspector, ResolvedFrame};
use lf_props::classes::eda_text::check_clearable;
use lf_props::{PropError, parse_value, table_of};
use serde_json::Value;

use crate::actions::{boxes, named};
use crate::command::{
    Command, GraphicEdit, GraphicFilter, GraphicValues, TrackEdit, TrackFilter, TrackValues,
};
use crate::dispatch::coordinate;
use crate::edit::{NewItemDefaults, is_locked};
use crate::error::ApiError;
use crate::result::SkippedItem;

/// `GEOMETRY_MIN_SIZE`: 0.001 mm.
const GEOMETRY_MIN_SIZE: i32 = 1_000;

/// What `edit_tracks_and_vias` would change, and the locked items it leaves alone.
#[derive(Debug, Default)]
pub struct StagedTrackEdit {
    /// The changed tracks, arcs and vias, in the board's order.
    pub changes: Vec<Change>,
    /// The locked items the edit would have changed, in the board's order.
    pub skipped: Vec<ItemId>,
}

/// The dialog's filters, read and checked.
struct Filter {
    tracks: bool,
    through: bool,
    micro: bool,
    blind: bool,
    buried: bool,
    net: Option<String>,
    net_class: Option<String>,
    layer: Option<PcbLayerId>,
    track_width: Option<i32>,
    via_diameter: Option<i32>,
    selected: Option<HashSet<ItemId>>,
}

/// The dialog's action.
enum Action {
    /// "Set to net class / custom rule values".
    NetClass,
    /// "Set to specified values".
    Values {
        layer: Option<PcbLayerId>,
        track_width: Option<i32>,
        via: Option<(i32, i32)>,
    },
}

/// The board setup minimums the implicit rules use (`m_TrackMinWidth`, `m_ViasMinSize`,
/// `m_MinThroughDrill`, `m_MicroViasMinSize`, `m_MicroViasMinDrill`).
pub(crate) struct Minimums {
    track: i32,
    via: i32,
    drill: i32,
    microvia: i32,
    microvia_drill: i32,
}

impl Minimums {
    /// The project's `board.design_settings.rules`, else the board's. A value out of the
    /// parameter's range is left at the board's. `PARAM_SCALED` falls back to its compiled
    /// default instead, which is the board's for a board that sets none in `setup`.
    pub(crate) fn of(board: &Board, project: Option<&ProjectSettings>) -> Minimums {
        let legacy = &board.design_settings.legacy;
        let rules = project.map(|p| &p.design_rules);
        let read = |key: &str, max_mm: f64, fallback: i32| {
            rules
                .and_then(|r| r.get(key))
                .and_then(Value::as_f64)
                .filter(|mm| (0.0..=max_mm).contains(mm))
                .map_or(fallback, mm_to_iu)
        };
        Minimums {
            track: read("min_track_width", 25.0, legacy.track_min_width),
            via: read("min_via_diameter", 25.0, legacy.vias_min_size),
            drill: read("min_through_hole_diameter", 25.0, legacy.min_through_drill),
            microvia: read("min_microvia_diameter", 10.0, legacy.micro_vias_min_size),
            microvia_drill: read("min_microvia_drill", 10.0, legacy.micro_vias_min_drill),
        }
    }
}

/// The values of a net's effective net class that the dialog uses.
pub(crate) struct ClassValues {
    track_width: i32,
    diff_pair_width: i32,
    via_diameter: i32,
    via_drill: i32,
    microvia_diameter: i32,
    microvia_drill: i32,
}

/// The net classes: each net's classes from the query index, their values from the project.
pub(crate) struct Classes<'a> {
    inspector: &'a Inspector,
    /// The default class: the project's, else the board's.
    default: &'a NetClass,
}

impl<'a> Classes<'a> {
    pub(crate) fn new(board: &'a Board, inspector: &'a Inspector) -> Classes<'a> {
        let default = inspector
            .net_settings()
            .classes
            .iter()
            .rev()
            .find(|c| c.is_default())
            .unwrap_or(&board.design_settings.net_settings.default_netclass);
        Classes { inspector, default }
    }

    /// The class named `name`: the last of the name in the project, as `m_netClasses` keeps it.
    fn class(&self, name: &str) -> Option<&'a NetClass> {
        if name == NetClass::DEFAULT_NAME {
            return Some(self.default);
        }
        self.inspector
            .net_settings()
            .classes
            .iter()
            .rev()
            .find(|c| c.name == name)
    }

    /// Whether the dialog's class list has `name`: the default class and the configured ones.
    fn exists(&self, name: &str) -> bool {
        name == NetClass::DEFAULT_NAME || self.class(name).is_some()
    }

    /// `GetEffectiveNetClass()->GetName()` of each constituent, for `ContainsNetclassWithName`.
    fn names(&self, net: &str) -> Vec<String> {
        self.inspector.net_classes(net)
    }

    /// `makeEffectiveNetclass`: each value from the highest-priority class that sets it, else
    /// the default class (`addMissingDefaults`), whose unset values are `NETCLASS`'s defaults.
    pub(crate) fn values(&self, net: &str) -> ClassValues {
        let classes: Vec<&NetClass> = self
            .names(net)
            .iter()
            .filter_map(|n| self.class(n))
            .collect();
        let pick = |get: fn(&NetClass) -> Option<i32>, default_mm: f64| {
            classes
                .iter()
                .find_map(|c| get(c))
                .or_else(|| get(self.default))
                .unwrap_or_else(|| mm_to_iu(default_mm))
        };
        ClassValues {
            track_width: pick(|c| c.track_width, 0.2),
            diff_pair_width: pick(|c| c.diff_pair_width, 0.2),
            via_diameter: pick(|c| c.via_diameter, 0.6),
            via_drill: pick(|c| c.via_drill, 0.3),
            microvia_diameter: pick(|c| c.microvia_diameter, 0.3),
            microvia_drill: pick(|c| c.microvia_drill, 0.1),
        }
    }
}

/// `DRC_ENGINE::MatchDpSuffix`: the net that pairs with `name` as a differential pair (`+` and
/// `-`, `P` and `N`, before any trailing digits and underscores), if its name has a suffix.
fn dp_complement(name: &str) -> Option<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut count = 0;
    let mut complement = None;
    for &ch in chars.iter().rev() {
        let other = match ch {
            '0'..='9' | '_' => {
                count += 1;
                continue;
            }
            '+' => '-',
            '-' => '+',
            'N' => 'P',
            'P' => 'N',
            _ => break,
        };
        count += 1;
        complement = Some(other);
        break;
    }
    let other = complement?;
    let base: String = chars[..chars.len() - count].iter().collect();
    let rest: String = chars[chars.len() - count + 1..].iter().collect();
    Some(format!("{base}{other}{rest}"))
}

/// `inDiffPair('*')`: the net has a differential pair suffix and the board has its partner.
fn in_diff_pair(board: &Board, net: &str) -> bool {
    dp_complement(net).is_some_and(|other| board.find_net(&other).is_some())
}

/// A copper layer the board has, by its canonical name.
fn copper_layer(board: &Board, what: &str, name: &str) -> Result<PcbLayerId, ApiError> {
    let layer = PcbLayerId::from_name(name)
        .ok_or_else(|| ApiError::invalid(format!("{what}: no layer is named {name:?}")))?;
    if !layer.is_copper() {
        return Err(ApiError::invalid(format!(
            "{what}: {name} isn't a copper layer"
        )));
    }
    if !board.layers.is_enabled(layer) {
        return Err(ApiError::invalid(format!(
            "{what}: {name} isn't enabled on the board"
        )));
    }
    Ok(layer)
}

/// A width or size to set, of at least `GEOMETRY_MIN_SIZE`.
fn size(what: &str, mm: f64) -> Result<i32, ApiError> {
    let iu = coordinate(what, mm)?;
    if iu < GEOMETRY_MIN_SIZE {
        return Err(ApiError::invalid(format!(
            "{what} = {mm} mm: it must be at least 0.001 mm"
        )));
    }
    Ok(iu)
}

fn read_filter(board: &Board, classes: &Classes, filter: &TrackFilter) -> Result<Filter, ApiError> {
    let vias = filter.vias.unwrap_or(true);
    if let Some(net) = &filter.net
        && !net.is_empty()
        && board.find_net(net).is_none()
    {
        return Err(ApiError::invalid(format!(
            "filter.net: the board has no net {net:?}"
        )));
    }
    if let Some(class) = &filter.net_class
        && !classes.exists(class)
    {
        return Err(ApiError::invalid(format!(
            "filter.net_class: the board has no net class {class:?}"
        )));
    }
    let layer = filter
        .layer
        .as_deref()
        .map(|name| copper_layer(board, "filter.layer", name))
        .transpose()?;
    let track_width = filter
        .track_width
        .map(|mm| size("filter.track_width", mm))
        .transpose()?;
    let via_diameter = filter
        .via_diameter
        .map(|mm| size("filter.via_diameter", mm))
        .transpose()?;
    let selected = match &filter.selected_items {
        None => None,
        Some(ids) if ids.is_empty() => Some(HashSet::new()),
        Some(ids) => Some(named(board, ids)?.into_iter().map(|(_, id)| id).collect()),
    };
    Ok(Filter {
        tracks: filter.tracks.unwrap_or(true),
        through: filter.through_vias.unwrap_or(vias),
        micro: filter.microvias.unwrap_or(vias),
        blind: filter.blind_vias.unwrap_or(vias),
        buried: filter.buried_vias.unwrap_or(vias),
        net: filter.net.clone(),
        net_class: filter.net_class.clone(),
        layer,
        track_width,
        via_diameter,
        selected,
    })
}

fn read_action(board: &Board, set: &TrackEdit) -> Result<Action, ApiError> {
    let TrackValues {
        layer,
        track_width,
        via_size,
        via_drill,
    } = match set {
        TrackEdit::NetClass(_) => return Ok(Action::NetClass),
        TrackEdit::Values(values) => values,
    };
    let layer = layer
        .as_deref()
        .map(|name| copper_layer(board, "set.layer", name))
        .transpose()?;
    let track_width = track_width
        .map(|mm| size("set.track_width", mm))
        .transpose()?;
    // Each of the dialog's via sizes sets a diameter and a drill.
    let via = match (via_size, via_drill) {
        (None, None) => None,
        (None, Some(_)) => {
            return Err(ApiError::invalid(
                "set.via_drill needs set.via_size: KiCad's via sizes give both",
            ));
        }
        (Some(_), None) => {
            return Err(ApiError::invalid(
                "set.via_size needs set.via_drill: KiCad's via sizes give both",
            ));
        }
        (Some(diameter), Some(drill)) => {
            let diameter = size("set.via_size", *diameter)?;
            let drill = size("set.via_drill", *drill)?;
            if drill >= diameter {
                // `ValidateViaParameters`, as the predefined via sizes are checked.
                return Err(ApiError::invalid(
                    "set.via_drill: Via hole size must be smaller than via diameter",
                ));
            }
            Some((diameter, drill))
        }
    };
    Ok(Action::Values {
        layer,
        track_width,
        via,
    })
}

/// Whether the item, or a group or generator holding it, is among the items named
/// (`IsSelected`, or a selected parent group).
fn selected(board: &Board, id: &ItemId, named: &HashSet<ItemId>) -> bool {
    if named.contains(id) {
        return true;
    }
    let index = board.index();
    let mut seen = HashSet::new();
    let mut stack: Vec<ItemId> = index.named_by_key(id).to_vec();
    while let Some(parent) = stack.pop() {
        if !seen.insert(parent) {
            continue;
        }
        if !matches!(
            board.item(&parent),
            Some(BoardItem::Group(_) | BoardItem::Generator(_))
        ) {
            continue;
        }
        if named.contains(&parent) {
            return true;
        }
        stack.extend(index.named_by_key(&parent));
    }
    false
}

/// The net of a track, arc or via, `""` for none.
fn net_of(item: &BoardItem) -> &str {
    match item {
        BoardItem::Track(t) => t.net.as_deref(),
        BoardItem::Arc(a) => a.track.net.as_deref(),
        BoardItem::Via(v) => v.net.as_deref(),
        _ => None,
    }
    .unwrap_or("")
}

/// `visitItem`'s filters, after the scope.
fn passes(
    board: &Board,
    classes: &Classes,
    filter: &Filter,
    id: &ItemId,
    item: &BoardItem,
) -> bool {
    if let Some(named) = &filter.selected
        && !selected(board, id, named)
    {
        return false;
    }
    let net = net_of(item);
    if let Some(want) = &filter.net
        && net != want
    {
        return false;
    }
    if let Some(class) = &filter.net_class
        && !classes.names(net).iter().any(|n| n == class)
    {
        return false;
    }
    let (layer, width) = match item {
        BoardItem::Track(t) => (t.layer, t.width),
        BoardItem::Arc(a) => (a.track.layer, a.track.width),
        BoardItem::Via(v) => (v.layer(), v.width(PcbLayerId::F_CU)),
        _ => return false,
    };
    if filter.layer.is_some_and(|l| l != layer) {
        return false;
    }
    let width_filter = match item {
        BoardItem::Via(_) => filter.via_diameter,
        _ => filter.track_width,
    };
    width_filter.is_none_or(|w| w == width)
}

/// `GetDrillValue`: the via's drill, or its net class's for a via with none of its own.
fn drill_value(classes: &Classes, via: &Via) -> i32 {
    let values = classes.values(via.net.as_deref().unwrap_or(""));
    via.drill_value((Some(values.via_drill), Some(values.microvia_drill)))
}

/// `SetSizeFromRules` with the net class's microvia size: the diameter and drill pinned to the
/// micro-via minimums.
pub(crate) fn microvia_size(values: &ClassValues, min: &Minimums) -> (i32, i32) {
    (
        values.microvia_diameter.max(min.microvia),
        values.microvia_drill.max(min.microvia_drill),
    )
}

/// `SetTrackSegmentWidth` on a via, given the new diameter and drill, each 0 or less to keep
/// the via's. A via that changes takes its drill as its own.
fn set_via_size(via: &mut Via, classes: &Classes, (width, drill): (i32, i32)) {
    let current = via.width(PcbLayerId::F_CU);
    let current_drill = drill_value(classes, via);
    let width = if width <= 0 { current } else { width };
    let drill = if drill <= 0 { current_drill } else { drill };
    if current != width || current_drill != drill {
        // `PADSTACK::ALL_LAYERS` is F.Cu.
        via.set_width(PcbLayerId::F_CU, width);
        if drill > 0 {
            via.set_drill(drill);
        }
    }
}

/// `processItem`: the item as the action leaves it.
fn process(
    board: &Board,
    classes: &Classes,
    min: &Minimums,
    action: &Action,
    item: &BoardItem,
) -> BoardItem {
    let mut after = item.clone();
    let net = net_of(item).to_string();
    match (action, &mut after) {
        (Action::NetClass, BoardItem::Track(_) | BoardItem::Arc(_)) => {
            // `GetWidthConstraint`: the net class's width, or its diff pair width on a net in a
            // differential pair, pinned to the board's minimum.
            let values = classes.values(&net);
            let opt = if in_diff_pair(board, &net) {
                values.diff_pair_width
            } else {
                values.track_width
            };
            set_track_width(&mut after, opt.max(min.track));
        }
        (Action::NetClass, BoardItem::Via(via)) => {
            let values = classes.values(&net);
            let size = if via.via_type == ViaType::Microvia {
                microvia_size(&values, min)
            } else {
                (
                    values.via_diameter.max(min.via),
                    values.via_drill.max(min.drill),
                )
            };
            set_via_size(via, classes, size);
        }
        (
            Action::Values {
                layer, track_width, ..
            },
            BoardItem::Track(_) | BoardItem::Arc(_),
        ) => {
            if let Some(width) = track_width {
                set_track_width(&mut after, *width);
            }
            if let Some(layer) = layer {
                match &mut after {
                    BoardItem::Track(t) => t.layer = *layer,
                    BoardItem::Arc(a) => a.track.layer = *layer,
                    _ => {}
                }
            }
        }
        (
            Action::Values {
                via: Some((diameter, drill)),
                ..
            },
            BoardItem::Via(via),
        ) => {
            let size = if via.via_type == ViaType::Microvia {
                microvia_size(&classes.values(&net), min)
            } else {
                (*diameter, *drill)
            };
            set_via_size(via, classes, size);
        }
        _ => {}
    }
    after
}

/// `SetWidth` on a track or arc; a width of 0 or less leaves it.
fn set_track_width(item: &mut BoardItem, width: i32) {
    if width <= 0 {
        return;
    }
    match item {
        BoardItem::Track(t) => t.width = width,
        BoardItem::Arc(a) => a.track.width = width,
        _ => {}
    }
}

/// The changes `edit_tracks_and_vias` makes (`TransferDataFromWindow`), staged off the board:
/// each track, arc and via in scope, in the board's order, through the filters and the action.
/// A locked item it would change is skipped unless `include_locked`.
pub fn stage_edit_tracks_and_vias(
    board: &Board,
    inspector: &Inspector,
    project: Option<&ProjectSettings>,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<StagedTrackEdit, ApiError> {
    let Command::EditTracksAndVias {
        filter,
        set,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not edit_tracks_and_vias",
            command.name()
        )));
    };
    let classes = Classes::new(board, inspector);
    let filter = read_filter(board, &classes, filter)?;
    let action = read_action(board, set)?;
    let min = Minimums::of(board, project);
    let mut staged = StagedTrackEdit::default();
    for child in &board.children {
        let BoardChild::Item(id) = child else {
            continue;
        };
        let Some(item) = board.item(id) else {
            continue;
        };
        let in_scope = match item {
            BoardItem::Track(_) | BoardItem::Arc(_) => filter.tracks,
            BoardItem::Via(v) => match v.via_type {
                ViaType::Through => filter.through,
                ViaType::Microvia => filter.micro,
                ViaType::Blind => filter.blind,
                ViaType::Buried => filter.buried,
            },
            _ => false,
        };
        if !in_scope || !passes(board, &classes, &filter, id, item) {
            continue;
        }
        let after = process(board, &classes, &min, &action, item);
        if &after == item {
            continue;
        }
        if !include_locked.unwrap_or(false) && is_locked(board, id, item, frame) {
            staged.skipped.push(*id);
            continue;
        }
        staged.changes.push(Change {
            id: *id,
            before: Some(item.clone()),
            after: Some(after),
        });
    }
    Ok(staged)
}

// Edit Text & Graphics Properties.

/// What `edit_text_and_graphics` would change, and the items it leaves alone.
#[derive(Debug, Default)]
pub struct StagedGraphicEdit {
    /// The changed items, in the order the dialog visits them.
    pub changes: Vec<Change>,
    /// The items the edit would have changed and left alone, with the reason.
    pub skipped: Vec<SkippedItem>,
}

/// The dialog's Scope: which kinds of item it visits.
struct Scope {
    references: bool,
    values: bool,
    other_fields: bool,
    footprint_text: bool,
    footprint_graphics: bool,
    footprint_dimensions: bool,
    board_text: bool,
    board_graphics: bool,
    board_dimensions: bool,
}

/// The dialog's Scope and Filter Items, read and checked.
struct GraphicFilterRead {
    scope: Scope,
    layer: Option<PcbLayerId>,
    reference: Option<String>,
    footprint: Option<String>,
    selected: Option<HashSet<ItemId>>,
}

/// The dialog's "Set to specified values", read and checked.
struct Specified {
    layer: Option<PcbLayerId>,
    visible: Option<bool>,
    line_width: Option<i32>,
    font: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
    text_width: Option<i32>,
    text_height: Option<i32>,
    thickness: Option<i32>,
    auto_thickness: bool,
    keep_upright: Option<bool>,
    center: bool,
}

/// The dialog's action.
enum GraphicAction {
    /// "Set to layer default values": `StyleFromSettings`.
    Defaults(Box<NewItemDefaults>),
    Values(Specified),
}

/// A layer the board has, by its canonical name, as the dialog's layer lists offer.
fn board_layer(board: &Board, what: &str, name: &str) -> Result<PcbLayerId, ApiError> {
    let layer = PcbLayerId::from_name(name)
        .ok_or_else(|| ApiError::invalid(format!("{what}: no layer is named {name:?}")))?;
    if !board.layers.is_enabled(layer) {
        return Err(ApiError::invalid(format!(
            "{what}: {name} isn't enabled on the board"
        )));
    }
    Ok(layer)
}

/// A text width or height, which the dialog validates between `TEXT_MIN_SIZE_MM` and
/// `TEXT_MAX_SIZE_MM` (`UNIT_BINDER::Validate`).
fn text_size(what: &str, label: &str, mm: f64) -> Result<i32, ApiError> {
    let iu = coordinate(what, mm)?;
    let min = ki_round(TEXT_MIN_SIZE_MM * IU_PER_MM);
    let max = ki_round(TEXT_MAX_SIZE_MM * IU_PER_MM);
    if iu < min {
        return Err(ApiError::invalid(format!(
            "{what}: {label} must be at least {TEXT_MIN_SIZE_MM} mm."
        )));
    }
    if iu > max {
        return Err(ApiError::invalid(format!(
            "{what}: {label} must be less than {TEXT_MAX_SIZE_MM} mm."
        )));
    }
    Ok(iu)
}

/// A line width or text thickness, of 0 or more.
fn width(what: &str, mm: f64) -> Result<i32, ApiError> {
    let iu = coordinate(what, mm)?;
    if iu < 0 {
        return Err(ApiError::invalid(format!(
            "{what} = {mm} mm: it must be at least 0 mm"
        )));
    }
    Ok(iu)
}

fn read_graphic_filter(
    board: &Board,
    filter: &GraphicFilter,
) -> Result<GraphicFilterRead, ApiError> {
    let kinds = [
        filter.references,
        filter.values,
        filter.other_footprint_fields,
        filter.footprint_text,
        filter.footprint_graphics,
        filter.footprint_dimensions,
        filter.board_text,
        filter.board_graphics,
        filter.board_dimensions,
    ];
    // Every kind while none is asked for; once one is, only those asked for.
    let default = !kinds.contains(&Some(true));
    let [
        references,
        values,
        other_fields,
        footprint_text,
        footprint_graphics,
        footprint_dimensions,
        board_text,
        board_graphics,
        board_dimensions,
    ] = kinds.map(|k| k.unwrap_or(default));
    let layer = filter
        .layer
        .as_deref()
        .map(|name| board_layer(board, "filter.layer", name))
        .transpose()?;
    let selected = match &filter.selected_items {
        None => None,
        Some(ids) if ids.is_empty() => Some(HashSet::new()),
        Some(ids) => Some(named(board, ids)?.into_iter().map(|(_, id)| id).collect()),
    };
    Ok(GraphicFilterRead {
        scope: Scope {
            references,
            values,
            other_fields,
            footprint_text,
            footprint_graphics,
            footprint_dimensions,
            board_text,
            board_graphics,
            board_dimensions,
        },
        layer,
        // An empty pattern filters nothing, as the dialog's empty box doesn't.
        reference: filter.reference.clone().filter(|p| !p.is_empty()),
        footprint: filter.footprint.clone().filter(|p| !p.is_empty()),
        selected,
    })
}

fn read_graphic_action(
    board: &Board,
    project: Option<&ProjectSettings>,
    set: &GraphicEdit,
) -> Result<GraphicAction, ApiError> {
    let values = match set {
        GraphicEdit::LayerDefaults(_) => {
            return Ok(GraphicAction::Defaults(Box::new(NewItemDefaults::of(
                board, project,
            ))));
        }
        GraphicEdit::Values(values) => values,
    };
    let GraphicValues {
        layer,
        visible,
        line_width,
        font,
        bold,
        italic,
        text_width,
        text_height,
        text_thickness,
        auto_thickness,
        keep_upright,
        center_on_footprint,
    } = values;
    let auto_thickness = auto_thickness.unwrap_or(false);
    // The thickness box is disabled while the automatic thickness is on.
    if auto_thickness && text_thickness.is_some() {
        return Err(ApiError::invalid(
            "set.text_thickness can't go with set.auto_thickness: true, which works the \
             thickness out from the size",
        ));
    }
    if font.as_deref().is_some_and(str::is_empty) {
        return Err(ApiError::invalid(
            "set.font: give a font's name, or KiCad Font for KiCad's own",
        ));
    }
    Ok(GraphicAction::Values(Specified {
        layer: layer
            .as_deref()
            .map(|name| board_layer(board, "set.layer", name))
            .transpose()?,
        visible: *visible,
        line_width: line_width
            .map(|mm| width("set.line_width", mm))
            .transpose()?,
        font: font.clone(),
        bold: *bold,
        italic: *italic,
        text_width: text_width
            .map(|mm| text_size("set.text_width", "Text width", mm))
            .transpose()?,
        text_height: text_height
            .map(|mm| text_size("set.text_height", "Text height", mm))
            .transpose()?,
        thickness: text_thickness
            .map(|mm| width("set.text_thickness", mm))
            .transpose()?,
        auto_thickness,
        keep_upright: *keep_upright,
        center: center_on_footprint.unwrap_or(false),
    }))
}

/// `WildCompareString( pattern, string, false )`: `*` matches any run, `?` any one character,
/// case ignored.
pub(crate) fn wild_compare(pattern: &str, string: &str) -> bool {
    let wild: Vec<char> = pattern.to_uppercase().chars().collect();
    let text: Vec<char> = string.to_uppercase().chars().collect();
    let (mut w, mut s) = (0, 0);
    let (mut mp, mut cp) = (0, 0);
    let at = |v: &[char], i: usize| v.get(i).copied();
    while s < text.len() && at(&wild, w) != Some('*') {
        if at(&wild, w) != Some(text[s]) && at(&wild, w) != Some('?') {
            return false;
        }
        w += 1;
        s += 1;
    }
    while s < text.len() {
        if at(&wild, w) == Some('*') {
            w += 1;
            if w == wild.len() {
                return true;
            }
            mp = w;
            cp = s + 1;
        } else if at(&wild, w) == Some(text[s]) || at(&wild, w) == Some('?') {
            w += 1;
            s += 1;
        } else {
            w = mp;
            s = cp;
            cp += 1;
        }
    }
    while at(&wild, w) == Some('*') {
        w += 1;
    }
    w == wild.len()
}

/// A footprint's reference.
pub(crate) fn reference_of(board: &Board, fp: &Footprint) -> String {
    fp.fields
        .iter()
        .find_map(|id| match board.item(id) {
            Some(BoardItem::Field(f)) if f.id == FieldId::Reference => {
                Some(f.text.text.text.clone())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// The layer an item is on (`GetLayer`).
fn graphic_layer(item: &BoardItem) -> Option<PcbLayerId> {
    match item {
        BoardItem::Shape(s) => Some(s.layer),
        BoardItem::Text(t) => Some(t.layer),
        BoardItem::Field(f) => Some(f.text.layer),
        BoardItem::TextBox(tb) => Some(tb.shape.layer),
        BoardItem::Barcode(b) => Some(b.layer),
        BoardItem::Dimension(d) => Some(d.text.layer),
        _ => None,
    }
}

/// What the edit works with besides the item.
struct GraphicContext<'a> {
    board: &'a Board,
    frame: &'a ResolvedFrame,
    filter: GraphicFilterRead,
    action: GraphicAction,
    /// For the footprints' boxes for "Center on footprint" (`GetCenter`: `GetBoundingBox(
    /// false )`, without text), as the board was before the edit.
    inspector: &'a Inspector,
    include_locked: bool,
    staged: StagedGraphicEdit,
}

/// Sets the property `name` on the item, if its table has the property and shows it now; an
/// item without it is left as it is.
fn set_prop(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    name: &str,
    value: Value,
    frame: &ResolvedFrame,
) -> Result<(), String> {
    let Some(desc) = table_of(item).iter().find(|d| d.name == name) else {
        return Ok(());
    };
    if !(desc.available)(board, id, item) {
        return Ok(());
    }
    let value = parse_value(desc, &value).map_err(|e| format!("{name}: {e}"))?;
    desc.apply(board, id, item, value, frame)
        .map_err(|e| match e {
            PropError::Unsupported(m) => m,
            e => format!("{name}: {e}"),
        })
}

/// KiCad's name for the stroke font.
const KICAD_FONT: &str = "KiCad Font";
/// Why a stroke-font text can't take an outline font.
const OUTLINE_LAYOUT: &str =
    "an outline font's glyphs can't be laid out until text layout is ported";

/// The face a text names: empty, `KiCad Font` or the legacy `Default Font` for the stroke font.
fn font_of(item: &BoardItem) -> Option<&str> {
    let text = match item {
        BoardItem::Text(t) => &t.text,
        BoardItem::Field(f) => &f.text.text,
        BoardItem::TextBox(tb) => &tb.text,
        BoardItem::Dimension(d) => &d.text.text,
        _ => return None,
    };
    Some(text.attributes.font_name.as_str())
}

/// The item with its text, if any, in the stroke font and without a render cache.
fn stroke_font_copy(item: &BoardItem) -> BoardItem {
    let mut copy = item.clone();
    let text = match &mut copy {
        BoardItem::Text(t) => &mut t.text,
        BoardItem::Field(f) => &mut f.text.text,
        BoardItem::TextBox(tb) => &mut tb.text,
        BoardItem::Dimension(d) => &mut d.text.text,
        _ => return copy,
    };
    text.attributes.font_name.clear();
    text.render_cache = None;
    copy
}

fn mm(iu: i32) -> Value {
    Value::from(f64::from(iu) / IU_PER_MM)
}

impl GraphicContext<'_> {
    /// `visitItem`: the item, if it passes the filters, goes through the action.
    fn visit(&mut self, id: &ItemId, parent: Option<(&ItemId, &Footprint)>) {
        let board = self.board;
        let Some(item) = board.item(id) else {
            return;
        };
        let filter = &self.filter;
        if let Some(named) = &filter.selected
            && !selected(board, id, named)
            && !parent.is_some_and(|(fp, _)| selected(board, fp, named))
        {
            return;
        }
        if filter.layer.is_some() && graphic_layer(item) != filter.layer {
            return;
        }
        if let Some((_, fp)) = parent {
            if let Some(pattern) = &filter.reference
                && !wild_compare(pattern, &reference_of(board, fp))
            {
                return;
            }
            if let Some(pattern) = &filter.footprint
                && !wild_compare(pattern, &fp.fpid.format())
            {
                return;
            }
        }
        let after = match self.process(id, item, parent) {
            Ok(after) => after,
            Err(reason) => {
                // Outline-font text the edit would leave as it is isn't skipped: tried as
                // stroke-font text, it comes out the same.
                let stroke = stroke_font_copy(item);
                if self
                    .process(id, &stroke, parent)
                    .is_ok_and(|after| after == stroke)
                {
                    return;
                }
                self.staged.skipped.push(SkippedItem {
                    id: id.to_string(),
                    reason,
                });
                return;
            }
        };
        if &after == item {
            return;
        }
        if !self.include_locked && is_locked(board, id, item, self.frame) {
            self.staged.skipped.push(SkippedItem {
                id: id.to_string(),
                reason: "it is locked; give include_locked: true to edit it".into(),
            });
            return;
        }
        self.staged.changes.push(Change {
            id: *id,
            before: Some(item.clone()),
            after: Some(after),
        });
    }

    /// `processItem`: the item as the action leaves it, or why it can't be changed.
    fn process(
        &self,
        id: &ItemId,
        item: &BoardItem,
        parent: Option<(&ItemId, &Footprint)>,
    ) -> Result<BoardItem, String> {
        let (board, frame) = (self.board, self.frame);
        let mut after = item.clone();
        let set = |after: &mut BoardItem, name: &str, value: Value| {
            set_prop(board, id, after, name, value, frame)
        };
        // `PCB_TEXT::SetTextSize` and `PCB_TEXTBOX::SetTextSize` store a footprint's text at
        // its library size: the board size over the footprint's scale.
        let (sx, sy) = parent.map_or((1.0, 1.0), |(_, fp)| {
            (fp.transform.scale_x.abs(), fp.transform.scale_y.abs())
        });
        let lib_w = |w: i32| mm(ki_round(f64::from(w) / sx));
        let lib_h = |h: i32| mm(ki_round(f64::from(h) / sy));
        let has_text = matches!(
            item,
            BoardItem::Text(_)
                | BoardItem::Field(_)
                | BoardItem::TextBox(_)
                | BoardItem::Dimension(_)
        );
        match &self.action {
            GraphicAction::Defaults(d) => {
                let Some(layer) = graphic_layer(item) else {
                    return Ok(after);
                };
                let class = LayerClass::of(layer) as usize;
                // `PCB_SHAPE::StyleFromSettings` sets the stroke as stored, and a text box's
                // runs it first.
                match &mut after {
                    BoardItem::Shape(s) => s.stroke.width = d.line_thickness[class],
                    BoardItem::TextBox(tb) => tb.shape.stroke.width = d.line_thickness[class],
                    _ => {}
                }
                if has_text {
                    // `PCB_TEXT::StyleFromSettings`; keep upright shows for footprint text.
                    let (w, h) = d.text_size[class];
                    set(&mut after, "Width", lib_w(w))?;
                    set(&mut after, "Height", lib_h(h))?;
                    set(&mut after, "Thickness", mm(d.text_thickness[class]))?;
                    set(&mut after, "Italic", Value::from(d.text_italic[class]))?;
                    set(
                        &mut after,
                        "Keep Upright",
                        Value::from(d.text_upright[class]),
                    )?;
                }
                if let BoardItem::Dimension(dim) = &mut after {
                    // `PCB_DIMENSION_BASE::StyleFromSettings`, then `Update`.
                    let text_set = dim.clone();
                    dim.line_thickness = d.line_thickness[class];
                    dim.set_units_mode(d.dimension_units_mode);
                    dim.units_format = d.dimension_units_format;
                    dim.precision = d.dimension_precision;
                    dim.suppress_zeroes = d.dimension_suppress_zeroes;
                    dim.text_position = d.dimension_text_position;
                    dim.keep_text_aligned = d.dimension_keep_text_aligned;
                    dim.update(parent.map(|(_, fp)| &fp.transform));
                    if *dim != text_set {
                        check_clearable(item).map_err(|e| e.to_string())?;
                    }
                }
                if let BoardItem::Barcode(_) = item {
                    set(&mut after, "Text Size", mm(d.text_size[class].1))?;
                }
            }
            GraphicAction::Values(v) => {
                if let Some(layer) = v.layer {
                    set(&mut after, "Layer", Value::from(layer.name()))?;
                }
                if has_text {
                    if let Some(w) = v.text_width {
                        set(&mut after, "Width", lib_w(w))?;
                    }
                    if let Some(h) = v.text_height {
                        set(&mut after, "Height", lib_h(h))?;
                    }
                    if v.auto_thickness {
                        set(&mut after, "Auto Thickness", Value::from(true))?;
                    } else if let Some(t) = v.thickness {
                        set(&mut after, "Thickness", mm(t))?;
                    }
                    if let Some(bold) = v.bold {
                        set(&mut after, "Bold", Value::from(bold))?;
                    }
                    if let Some(italic) = v.italic {
                        set(&mut after, "Italic", Value::from(italic))?;
                    }
                    if let Some(font) = &v.font {
                        // A stroke-font text given an outline font would need its glyphs laid
                        // out, as KiCad's save does.
                        if font != KICAD_FONT && font_of(&after).is_some_and(is_stroke_font_name) {
                            return Err(OUTLINE_LAYOUT.into());
                        }
                        set(&mut after, "Font", Value::from(font.as_str()))?;
                    }
                    if parent.is_some() {
                        if let Some(upright) = v.keep_upright {
                            set(&mut after, "Keep Upright", Value::from(upright))?;
                        }
                        if v.center && matches!(item, BoardItem::Text(_) | BoardItem::Field(_)) {
                            let centre = parent
                                .and_then(|(fp, _)| {
                                    item_box(board, fp, true, &boxes(board, self.inspector))
                                })
                                .map(|b| frame.to_frame(b.center()));
                            if let Some(p) = centre {
                                set(&mut after, "Position X", Value::from(p.x))?;
                                set(&mut after, "Position Y", Value::from(p.y))?;
                            }
                        }
                    }
                }
                if let BoardItem::Barcode(_) = item
                    && let Some(size) = v.text_height.or(v.text_width)
                {
                    set(&mut after, "Text Size", mm(size))?;
                }
                if let (BoardItem::Field(_), Some(visible)) = (item, v.visible) {
                    set(&mut after, "Visible", Value::from(visible))?;
                }
                if let Some(w) = v.line_width {
                    match &mut after {
                        BoardItem::Shape(_) => set(&mut after, "Line Width", mm(w))?,
                        BoardItem::TextBox(_) => set(&mut after, "Border Width", mm(w))?,
                        // `SetLineThickness`, without `Update`.
                        BoardItem::Dimension(dim) => dim.line_thickness = w,
                        _ => {}
                    }
                }
            }
        }
        Ok(after)
    }
}

/// The changes `edit_text_and_graphics` makes (`TransferDataFromWindow`), staged off the
/// board: each footprint's reference, value, other fields and drawings, then the board's
/// drawings, through the filters and the action. A locked item it would change is skipped
/// unless `include_locked`, and so is outline-font text whose glyphs the change would lay out
/// again.
pub fn stage_edit_text_and_graphics(
    board: &Board,
    inspector: &Inspector,
    project: Option<&ProjectSettings>,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<StagedGraphicEdit, ApiError> {
    let Command::EditTextAndGraphics {
        filter,
        set,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not edit_text_and_graphics",
            command.name()
        )));
    };
    let filter = read_graphic_filter(board, filter)?;
    let action = read_graphic_action(board, project, set)?;
    let mut cx = GraphicContext {
        board,
        frame,
        filter,
        action,
        inspector,
        include_locked: include_locked.unwrap_or(false),
        staged: StagedGraphicEdit::default(),
    };
    let items: Vec<ItemId> = board
        .children
        .iter()
        .filter_map(|child| match child {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .collect();
    for fp_id in &items {
        let Some(BoardItem::Footprint(fp)) = board.item(fp_id) else {
            continue;
        };
        let parent = Some((fp_id, &**fp));
        let field = |id: &ItemId| match board.item(id) {
            Some(BoardItem::Field(f)) => Some(f),
            _ => None,
        };
        let find = |which: FieldId| {
            fp.fields
                .iter()
                .find(|id| field(id).is_some_and(|f| f.id == which))
        };
        let scope = &cx.filter.scope;
        let (references, values, others) = (scope.references, scope.values, scope.other_fields);
        if references && let Some(id) = find(FieldId::Reference) {
            cx.visit(id, parent);
        }
        if values && let Some(id) = find(FieldId::Value) {
            cx.visit(id, parent);
        }
        for id in &fp.fields {
            let Some(f) = field(id) else { continue };
            if matches!(f.id, FieldId::Reference | FieldId::Value) {
                continue;
            }
            let text = f.text.text.text.as_str();
            if others || (references && text == "${REFERENCE}") || (values && text == "${VALUE}") {
                cx.visit(id, parent);
            }
        }
        for id in &fp.drawings {
            let scope = &cx.filter.scope;
            let visit = match board.item(id) {
                Some(BoardItem::Text(t)) => text_in_scope(scope, &t.text.text),
                Some(BoardItem::TextBox(tb)) => text_in_scope(scope, &tb.text.text),
                Some(BoardItem::Dimension(_)) => scope.footprint_dimensions,
                Some(BoardItem::Shape(_) | BoardItem::Barcode(_)) => scope.footprint_graphics,
                _ => false,
            };
            if visit {
                cx.visit(id, parent);
            }
        }
    }
    for id in &items {
        let scope = &cx.filter.scope;
        let visit = match board.item(id) {
            Some(BoardItem::Text(_) | BoardItem::TextBox(_)) => scope.board_text,
            Some(BoardItem::Dimension(_)) => scope.board_dimensions,
            Some(BoardItem::Shape(_) | BoardItem::Barcode(_)) => scope.board_graphics,
            _ => false,
        };
        if visit {
            cx.visit(id, None);
        }
    }
    Ok(cx.staged)
}

/// Whether a footprint's text or text box is in scope: footprint text, or a `${REFERENCE}` or
/// `${VALUE}` text with references or values.
fn text_in_scope(scope: &Scope, text: &str) -> bool {
    scope.footprint_text
        || (scope.references && text == "${REFERENCE}")
        || (scope.values && text == "${VALUE}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differential_pair_suffixes() {
        assert_eq!(dp_complement("USB_P").as_deref(), Some("USB_N"));
        assert_eq!(dp_complement("USB_N").as_deref(), Some("USB_P"));
        assert_eq!(dp_complement("CLK+").as_deref(), Some("CLK-"));
        assert_eq!(dp_complement("D0_P1").as_deref(), Some("D0_N1"));
        assert_eq!(dp_complement("LANE_N_2").as_deref(), Some("LANE_P_2"));
        assert_eq!(dp_complement("VCC_3"), None);
        assert_eq!(dp_complement("GND"), None);
        assert_eq!(dp_complement(""), None);
    }

    #[test]
    fn wildcards_ignore_case() {
        assert!(wild_compare("r*", "R12"));
        assert!(wild_compare("R?", "r1"));
        assert!(!wild_compare("R?", "R12"));
        assert!(wild_compare("*0805*", "Resistor_SMD:R_0805_2012Metric"));
        assert!(wild_compare("U*1", "U2_1"));
        assert!(!wild_compare("U*1", "U12"));
        assert!(wild_compare("*", ""));
        assert!(!wild_compare("R", ""));
    }
}
