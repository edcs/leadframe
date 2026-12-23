// Ported from KiCad: pcbnew/dialogs/dialog_global_edit_tracks_and_vias.cpp (DIALOG_GLOBAL_EDIT_TRACKS_AND_VIAS::TransferDataFromWindow, visitItem, processItem, buildFilterLists), pcbnew/edit_track_width.cpp (PCB_EDIT_FRAME::SetTrackSegmentWidth), pcbnew/pcb_track.cpp (PCB_TRACK::GetWidthConstraint, PCB_VIA::GetWidthConstraint, GetDrillConstraint, SetSizeFromRules), pcbnew/drc/drc_engine.cpp (DRC_ENGINE::loadImplicitRules: the board setup, micro-via and net class track width, diff pair width, via diameter and hole size rules; MatchDpSuffix), pcbnew/pcbexpr_functions.cpp (inDiffPairFunc), pcbnew/board_design_settings.cpp (GetCurrentTrackWidth, GetCurrentViaSize, GetCurrentViaDrill, the `rules.min_*` parameters), common/netclass.cpp (ContainsNetclassWithName, the default class values), common/project/net_settings.cpp (makeEffectiveNetclass, addMissingDefaults), pcbnew/dialogs/panel_setup_tracks_and_vias.cpp (the predefined via sizes' ValidateViaParameters) @ 717864d
// Deliberate differences: KiCad's dialog checks no locks and edits locked tracks and vias; here a locked item (one in a locked group or generator too) that the edit would change is left alone and listed in `skipped`, unless `include_locked`, which gives KiCad's result. The dialog offers only the board's predefined track widths and via sizes; the command takes any width, or any via size and drill, of at least 0.001 mm, with the drill under the size, as the predefined sizes' validation asks; as each predefined via size does, `via_size` and `via_drill` come together. "Selected items only" is the items named in `selected_items`, with the members of groups and generators named. Custom rules (`.kicad_dru`) and tuning profile rules aren't read: the net class path takes the net class's values pinned to the board setup minimums, as KiCad's implicit rules give them. The net class filter compares class names exactly, where `ContainsNetclassWithName` uses `wxString::Matches`, so a class whose name holds `*` or `?` would match as a pattern there. The via annular rings and via protection features settings aren't offered. A net or class the board lacks is refused, where the dialog's lists can't name one.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `edit_tracks_and_vias`: KiCad's Edit Track & Via Properties dialog, which sets the width and
//! layer of tracks and the size of vias across the board, or sets them to their net classes'
//! values.

use std::collections::HashSet;

use lf_board::project::{NetClass, ProjectSettings};
use lf_board::{Board, BoardChild, BoardItem, ItemId, PcbLayerId, Via, ViaType};
use lf_commit::Change;
use lf_geom::mm_to_iu;
use lf_inspect::{Inspector, ResolvedFrame};
use serde_json::Value;

use crate::actions::named;
use crate::command::{Command, TrackEdit, TrackFilter, TrackValues};
use crate::dispatch::coordinate;
use crate::edit::kicad_is_locked;
use crate::error::ApiError;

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
struct Minimums {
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
    fn of(board: &Board, project: Option<&ProjectSettings>) -> Minimums {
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
struct ClassValues {
    track_width: i32,
    diff_pair_width: i32,
    via_diameter: i32,
    via_drill: i32,
    microvia_diameter: i32,
    microvia_drill: i32,
}

/// The net classes: each net's classes from the query index, their values from the project.
struct Classes<'a> {
    inspector: &'a Inspector,
    /// The default class: the project's, else the board's.
    default: &'a NetClass,
}

impl<'a> Classes<'a> {
    fn new(board: &'a Board, inspector: &'a Inspector) -> Classes<'a> {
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
    fn values(&self, net: &str) -> ClassValues {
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
fn microvia_size(values: &ClassValues, min: &Minimums) -> (i32, i32) {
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
        if !include_locked.unwrap_or(false) && kicad_is_locked(board, id, item, frame) {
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
}
