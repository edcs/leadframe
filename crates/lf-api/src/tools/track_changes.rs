// Ported from KiCad: pcbnew/tools/edit_tool.cpp (EDIT_TOOL::ChangeTrackWidth, ChangeTrackLayer: their selection filter, tracks, arcs and vias only, then `FilterCollectorForLockedItems`, after which `RequestSelection` gives an empty selection if it took any item out), pcbnew/tools/pcb_control.cpp (PCB_CONTROL::LayerNext, LayerPrev), pcbnew/board_design_settings.cpp (GetCurrentTrackWidth, GetCurrentViaSize, GetCurrentViaDrill), pcbnew/pcb_track.cpp (PCB_VIA::SetSizeFromRules) @ 717864d
// Deliberate differences: a locked track, arc or via (one in a locked group too) refuses the call with `invalid_argument`, where the editor does nothing and shows a warning; `include_locked` is its Override locks. KiCad moves the tracks to the layer after or before the editor's active layer; Leadframe has no active layer, so it takes the layer of the first named track or arc. Every copper layer counts as visible, as with no project's local settings, where LayerNext and LayerPrev pass over hidden ones. The current sizes are those with no size picked in the toolbar, the default net class's (index 0), as `add_items` reads them; a custom size or a predefined one picked in the editor isn't known. A microvia's net class size is pinned to the board's micro-via minimums, as the implicit rules give them, without custom rules (`.kicad_dru`). The selection is the items named in `ids`, through Leadframe's selection (`lf_board::selection::selection`); a named item that isn't a track, arc or via is listed in `skipped`, where the filter drops it unseen.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `change_track_width` and `change_track_layer`: KiCad's Change Track Width action, which
//! gives the selected tracks and vias Board Setup's current sizes, and its Change Track Layer
//! actions, which move the selected tracks to the next or previous copper layer.

use std::collections::HashSet;

use lf_board::padstack::PadstackMode;
use lf_board::project::ProjectSettings;
use lf_board::{Board, BoardItem, ItemId, PcbLayerId, ViaType};
use lf_commit::Change;
use lf_inspect::{Inspector, ResolvedFrame};

use crate::actions::{named, refuse_locked};
use crate::command::Command;
use crate::edit::NewItemDefaults;
use crate::error::ApiError;
use crate::tools::global_edit::{Classes, Minimums, microvia_size};

/// What a track tool changes, and the named items it passes over.
#[derive(Debug, Default)]
pub struct StagedTrackChange {
    /// The changed tracks, arcs and vias, in the order named.
    pub changes: Vec<Change>,
    /// The named items that aren't tracks, arcs or vias, as given.
    pub skipped: Vec<String>,
    /// The layer `change_track_layer` moved the tracks to, if it named any.
    pub layer: Option<PcbLayerId>,
}

/// The selection the tool works on: the named tracks, arcs and vias, each once in the order
/// named, and the other named items as given. A locked one refuses the call unless
/// `include_locked`, as `RequestSelection` comes back empty once `FilterCollectorForLockedItems`
/// took anything out.
fn tracks_named(
    board: &Board,
    ids: &[String],
    include_locked: bool,
    frame: &ResolvedFrame,
    what: &str,
) -> Result<(Vec<ItemId>, Vec<String>), ApiError> {
    let named = named(board, ids)?;
    let raw: Vec<ItemId> = named.iter().map(|(_, id)| *id).collect();
    let selected: HashSet<ItemId> = lf_board::selection::selection(board, &raw)
        .into_iter()
        .collect();
    let mut seen = HashSet::new();
    let mut tracks = Vec::new();
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    for (given, id) in named {
        let id = lf_board::selection::selected_item(board, &id);
        if !selected.contains(&id) || !seen.insert(id) {
            continue;
        }
        match board.item(&id) {
            Some(BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_)) => {
                tracks.push(id);
                kept.push((given, id));
            }
            _ => skipped.push(given),
        }
    }
    if !include_locked {
        refuse_locked(board, &kept, frame, what)?;
    }
    Ok((tracks, skipped))
}

/// The changes `change_track_width` makes (`ChangeTrackWidth`), staged off the board.
pub fn stage_change_track_width(
    board: &Board,
    inspector: &Inspector,
    project: Option<&ProjectSettings>,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<StagedTrackChange, ApiError> {
    let Command::ChangeTrackWidth {
        ids,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not change_track_width",
            command.name()
        )));
    };
    let (tracks, skipped) = tracks_named(
        board,
        ids,
        include_locked.unwrap_or(false),
        frame,
        "its width can't change",
    )?;
    let current = NewItemDefaults::of(board, project);
    let classes = Classes::new(board, inspector, project);
    let min = Minimums::of(board, project);
    let mut changes = Vec::new();
    for id in tracks {
        let Some(item) = board.item(&id) else {
            continue;
        };
        let mut after = item.clone();
        match &mut after {
            BoardItem::Via(via) => {
                let (width, drill) = if via.via_type == ViaType::Microvia {
                    // `SetSizeFromRules` with the net class's microvia size.
                    microvia_size(&classes.values(via.net.as_deref().unwrap_or("")), &min)
                } else {
                    (current.via_diameter, current.via_drill)
                };
                via.set_drill(drill);
                via.padstack.set_mode(PadstackMode::Normal);
                // `PADSTACK::ALL_LAYERS` is F.Cu.
                via.set_width(PcbLayerId::F_CU, width);
            }
            BoardItem::Track(t) => t.width = current.track_width,
            BoardItem::Arc(a) => a.track.width = current.track_width,
            _ => continue,
        }
        if &after != item {
            changes.push(Change {
                id,
                before: Some(item.clone()),
                after: Some(after),
            });
        }
    }
    Ok(StagedTrackChange {
        changes,
        skipped,
        layer: None,
    })
}

/// `PCB_CONTROL::LayerNext` (or `LayerPrev`) from `active`: the copper layer after (or before)
/// it in the stack, wrapping round. A layer off the copper stack goes to B.Cu (or F.Cu).
fn layer_after(board: &Board, active: PcbLayerId, next: bool) -> PcbLayerId {
    if !active.is_copper() {
        return if next {
            PcbLayerId::B_CU
        } else {
            PcbLayerId::F_CU
        };
    }
    // `LSET::AllCuMask( GetCopperLayerCount() ).UIOrder()`.
    let count = board.layers.copper_layer_count().clamp(2, 32);
    let mut stack = vec![PcbLayerId::F_CU];
    stack.extend((0..count - 2).map(|n| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n as i32)));
    stack.push(PcbLayerId::B_CU);
    let Some(at) = stack.iter().position(|l| *l == active) else {
        return active;
    };
    let len = stack.len();
    if next {
        stack[(at + 1) % len]
    } else {
        stack[(at + len - 1) % len]
    }
}

/// The changes `change_track_layer` makes (`ChangeTrackLayer`), staged off the board.
pub fn stage_change_track_layer(
    board: &Board,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<StagedTrackChange, ApiError> {
    let Command::ChangeTrackLayer {
        ids,
        direction,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not change_track_layer",
            command.name()
        )));
    };
    let next = match direction.as_str() {
        "next" => true,
        "previous" => false,
        other => {
            return Err(ApiError::invalid(format!(
                "direction {other:?}: it is \"next\" or \"previous\""
            )));
        }
    };
    let (tracks, skipped) = tracks_named(
        board,
        ids,
        include_locked.unwrap_or(false),
        frame,
        "its layer can't change",
    )?;
    let layer_of = |id: &ItemId| match board.item(id) {
        Some(BoardItem::Track(t)) => Some(t.layer),
        Some(BoardItem::Arc(a)) => Some(a.track.layer),
        _ => None,
    };
    // The active layer: the first named track's.
    let Some(active) = tracks.iter().find_map(layer_of) else {
        return Ok(StagedTrackChange {
            changes: Vec::new(),
            skipped,
            layer: None,
        });
    };
    let layer = layer_after(board, active, next);
    // `newLayer == origLayer`: a layer off the stack doesn't move, and neither does anything.
    if layer == active {
        return Ok(StagedTrackChange {
            changes: Vec::new(),
            skipped,
            layer: None,
        });
    }
    let mut changes = Vec::new();
    for id in tracks {
        let Some(item) = board.item(&id) else {
            continue;
        };
        let mut after = item.clone();
        match &mut after {
            BoardItem::Track(t) => t.layer = layer,
            BoardItem::Arc(a) => a.track.layer = layer,
            _ => continue,
        }
        if &after != item {
            changes.push(Change {
                id,
                before: Some(item.clone()),
                after: Some(after),
            });
        }
    }
    Ok(StagedTrackChange {
        changes,
        skipped,
        layer: Some(layer),
    })
}
