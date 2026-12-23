// Ported from KiCad: pcbnew/dialogs/dialog_unused_pad_layers.cpp (DIALOG_UNUSED_PAD_LAYERS::updatePadsAndVias, onOK, onApply), pcbnew/tools/global_edit_tool.cpp (GLOBAL_EDIT_TOOL::RemoveUnusedPads: the selection, `FilterCollectorForHierarchy`), pcbnew/pcb_track.h (PCB_VIA::SetRemoveUnconnected, SetKeepStartEnd), pcbnew/pad.h (PAD::SetRemoveUnconnected, SetKeepTopBottom), pcbnew/board.cpp (BOARD::LayerDepth), include/layer_range.h (LAYER_RANGE::size) @ 717864d
// Deliberate differences: KiCad's dialog checks no locks and changes locked vias and pads; here a locked via, or a pad of a locked footprint, that the change would alter is left alone and listed in `skipped`, unless `include_locked`, which gives KiCad's result. The dialog opens with Vias and Pads unticked, so it changes nothing until one is ticked; here both are on until one of them is asked for, and then only those asked for. "Selected only" is the items named in `ids`, through Leadframe's selection (`lf_board::selection::selection`): a member of a group named alone stands for itself, as in a group the editor has entered, where with no group entered the editor selects the group and the dialog changes nothing for it. A named item that is neither a via, a pad nor a footprint is listed in `skipped`, where the dialog passes over it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `remove_unused_pads`: KiCad's Remove Unused Pads dialog, which sets whether vias and plated
//! through-hole pads keep copper on the layers where nothing connects to them.

use lf_board::padstack::UnconnectedLayerMode;
use lf_board::{Board, BoardChild, BoardItem, ItemId, PadAttrib, PcbLayerId, Via, ViaType};
use lf_commit::Change;
use lf_inspect::ResolvedFrame;

use crate::actions::named;
use crate::command::Command;
use crate::edit::kicad_is_locked;
use crate::error::ApiError;
use crate::result::SkippedItem;

/// What `remove_unused_pads` changes, and the items it leaves alone.
#[derive(Debug, Default)]
pub struct StagedUnusedPads {
    /// The changed vias and pads, in the dialog's order.
    pub changes: Vec<Change>,
    /// The items left alone, with the reason.
    pub skipped: Vec<SkippedItem>,
}

/// The dialog's button and its "Keep outside layers" box: the mode a via or pad is given.
fn mode_of(mode: &str) -> Result<UnconnectedLayerMode, ApiError> {
    match mode {
        // "Remove Unused Layers" with "Keep outside layers" ticked, as the dialog opens.
        "keep_start_end" => Ok(UnconnectedLayerMode::RemoveExceptStartAndEnd),
        "remove_all" => Ok(UnconnectedLayerMode::RemoveAll),
        // "Restore All Layers": `SetRemoveUnconnected( false )`.
        "restore" => Ok(UnconnectedLayerMode::KeepAll),
        other => Err(ApiError::invalid(format!(
            "mode {other:?}: it is \"keep_start_end\", \"remove_all\" or \"restore\""
        ))),
    }
}

/// `LAYER_RANGE( start, end, count ).size() - 1`: how many layer pairs apart two copper layers
/// are in the stack, F.Cu first and B.Cu last.
fn layer_depth(start: PcbLayerId, end: PcbLayerId, count: usize) -> i32 {
    let count = count.max(2) as i32;
    let ordinal = |layer: PcbLayerId| {
        if layer == PcbLayerId::F_CU {
            0
        } else if layer == PcbLayerId::B_CU {
            count - 1
        } else {
            layer.0 / 2 - 1
        }
    };
    (ordinal(start) - ordinal(end)).abs()
}

/// `viaHasPotentiallyUnusedLayers`.
fn via_has_unused_layers(board: &Board, via: &Via) -> bool {
    let count = board.layers.copper_layer_count();
    if via.via_type == ViaType::Through {
        return count > 2;
    }
    let (start, end) = (via.padstack.drill.start, via.padstack.drill.end);
    if start.0 < 0 || end.0 < 0 {
        return count > 2;
    }
    layer_depth(start, end, count) > 1
}

/// The dialog's change for one via or pad (`SetRemoveUnconnected`, then `SetKeepStartEnd` or
/// `SetKeepTopBottom` when removing); `None` when it isn't one the dialog changes.
fn changed(board: &Board, item: &BoardItem, mode: UnconnectedLayerMode) -> Option<BoardItem> {
    let mut after = item.clone();
    match &mut after {
        BoardItem::Via(via) if via_has_unused_layers(board, via) => {
            via.padstack.unconnected_layer_mode = mode;
        }
        // `padHasPotentiallyUnusedLayers`.
        BoardItem::Pad(pad) if pad.attribute() == PadAttrib::Pth => {
            pad.padstack.unconnected_layer_mode = mode;
        }
        _ => return None,
    }
    Some(after)
}

/// Gathers the dialog's changes, leaving locked items alone unless asked.
struct Stager<'a> {
    board: &'a Board,
    frame: &'a ResolvedFrame,
    mode: UnconnectedLayerMode,
    include_locked: bool,
    staged: StagedUnusedPads,
}

impl Stager<'_> {
    fn visit(&mut self, id: &ItemId) {
        let Some(item) = self.board.item(id) else {
            return;
        };
        let Some(after) = changed(self.board, item, self.mode) else {
            return;
        };
        if &after == item {
            return;
        }
        if !self.include_locked && kicad_is_locked(self.board, id, item, self.frame) {
            let reason = match item {
                BoardItem::Pad(_) => "its footprint is locked",
                _ => "locked",
            };
            self.staged.skipped.push(SkippedItem {
                id: id.to_string(),
                reason: reason.to_string(),
            });
            return;
        }
        self.staged.changes.push(Change {
            id: *id,
            before: Some(item.clone()),
            after: Some(after),
        });
    }

    fn visit_pads(&mut self, footprint: &ItemId) {
        if let Some(BoardItem::Footprint(fp)) = self.board.item(footprint) {
            for pad in &fp.pads {
                self.visit(pad);
            }
        }
    }
}

/// The changes `remove_unused_pads` makes (`updatePadsAndVias`), staged off the board.
pub fn stage_remove_unused_pads(
    board: &Board,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<StagedUnusedPads, ApiError> {
    let Command::RemoveUnusedPads {
        ids,
        vias,
        pads,
        mode,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not remove_unused_pads",
            command.name()
        )));
    };
    let mode = mode_of(mode)?;
    let both = *vias != Some(true) && *pads != Some(true);
    let (vias, pads) = (vias.unwrap_or(both), pads.unwrap_or(both));
    let mut stager = Stager {
        board,
        frame,
        mode,
        include_locked: include_locked.unwrap_or(false),
        staged: StagedUnusedPads::default(),
    };
    match ids {
        // "Selected only": each selected item in turn.
        Some(ids) => {
            let named = named(board, ids)?;
            let raw: Vec<ItemId> = named.iter().map(|(_, id)| *id).collect();
            for id in lf_board::selection::selection(board, &raw) {
                match board.item(&id) {
                    Some(BoardItem::Via(_)) => {
                        if vias {
                            stager.visit(&id);
                        }
                    }
                    Some(BoardItem::Footprint(_)) => {
                        if pads {
                            stager.visit_pads(&id);
                        }
                    }
                    Some(BoardItem::Pad(_)) => {
                        if pads {
                            stager.visit(&id);
                        }
                    }
                    _ => stager.staged.skipped.push(SkippedItem {
                        id: id.to_string(),
                        reason: "not a via, pad or footprint".to_string(),
                    }),
                }
            }
        }
        // The whole board: every footprint's pads, then every via.
        None => {
            let top: Vec<ItemId> = board
                .children
                .iter()
                .filter_map(|c| match c {
                    BoardChild::Item(id) => Some(*id),
                    _ => None,
                })
                .collect();
            if pads {
                for id in &top {
                    if matches!(board.item(id), Some(BoardItem::Footprint(_))) {
                        stager.visit_pads(id);
                    }
                }
            }
            if vias {
                for id in &top {
                    if matches!(board.item(id), Some(BoardItem::Via(_))) {
                        stager.visit(id);
                    }
                }
            }
        }
    }
    Ok(stager.staged)
}
