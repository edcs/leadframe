// Ported from KiCad: pcbnew/tools/edit_tool.cpp (EDIT_TOOL::Rotate, Flip, Mirror: the point each turns the selection about, and `FilterCollectorForLockedItems`, after which `RequestSelection` gives an empty selection if it took any item out), pcbnew/tools/edit_tool_move_fct.cpp (EDIT_TOOL::Move's translation of the selection), pcbnew/tools/edit_tool.cpp (EDIT_TOOL::MoveExact with the selection's reference point), pcbnew/tools/pcb_selection_tool.cpp (FilterCollectorForLockedItems, HasLockedDescendant, FilterCollectorForHierarchy), pcbnew/tools/edit_tool.cpp (EDIT_TOOL::Duplicate, CanDuplicateSelection), pcbnew/board_item.cpp (BOARD_ITEM::Duplicate, SetDuplicateGroup), pcbnew/footprint.cpp (FOOTPRINT::Duplicate), pcbnew/zone.cpp (ZONE::Duplicate), pcbnew/pcb_group.cpp (PCB_GROUP::DeepDuplicate, hasDuplicableMember), pcbnew/constraints/constraint_copy.cpp (CloneFullySelectedConstraints), pcbnew/tools/align_distribute_tool.cpp (getBoundingBox, ALIGN_DISTRIBUTE_TOOL::GetSelections, DistributeItems), pcbnew/tools/position_relative_tool.cpp (POSITION_RELATIVE_TOOL::PositionRelative, RelativeItemSelectionMove, moveSelectionBy), pcbnew/dialogs/dialog_position_relative.cpp (DIALOG_POSITION_RELATIVE::getAnchorPos, getTranslationInIU), pcbnew/tools/pcb_selection.cpp (PCB_SELECTION::GetTopLeftItem), pcbnew/tools/edit_tool_move_fct.cpp (EDIT_TOOL::Swap, SwapPadNets, ScheduleNetSwap, ValidateNetSwapLocks, PromptConnectedPadDecision), the items' SetPosition and SetLayer, pcbnew/tools/pcb_group_tool.cpp (PCB_GROUP_TOOL::Group, canGroupItem), pcbnew/board_item.cpp (BOARD_ITEM::IsGroupableType), common/tool/group_tool.cpp (GROUP_TOOL::Ungroup), pcbnew/tools/pcb_selection_tool.cpp (FilterCollectorForHierarchy's top-level group), pcbnew/tools/edit_tool.cpp (EDIT_TOOL::JustifyText), common/eda_text.cpp (EDA_TEXT::SetHorizJustify) @ 717864d
// Deliberate differences: a locked item (one in a locked group too, or a pad or field of a locked footprint), or a group holding one, refuses the call with `invalid_argument`, where the editor does nothing and shows a warning (`RequestSelection` gives an empty selection once `FilterCollectorForLockedItems` took anything out); `include_locked` is its Override locks. The centre is snapped to the grid the call gives, not the editor's; without one it isn't snapped. `move_items_to` moves the selection so its centre (a lone item's position) lands on the point, where KiCad's Move Exactly dialog takes an offset. A flip snaps its centre when the call gives a grid, which KiCad's doesn't. `duplicate_items` applies an offset where KiCad picks the copies up for a move, and refuses a footprint's field or drawing, a drill chart or map, a group with nothing to copy, and tuning patterns or via stitches on their own, where KiCad does nothing for them. A via stitch's via is moved or mirrored as itself, where KiCad's Mirror turns it into its stitch (`mirrorTargets`) and its Move regenerates the stitch after the via moves. `align_items` lines up on the extreme item, never one under the cursor; `include_locked` lets locked items move with the rest, which KiCad's Align has no setting for; and an unlocked group holding a locked item is refused, where Align moves it. `distribute_items` refuses a footprint's pad or other child that would move, where KiCad moves a pad inside its footprint. Align and Distribute refuse an item with no box, such as a tuning pattern. Their boxes are lf-board's ported ones (`item_box`) for tracks, arcs, vias, shapes, pads, footprints and groups; what those can't box (text, text boxes, zones, points, barcodes, tables, images, dimensions, and a footprint's ellipse, arced polygon or shape under a scaled transform) comes from the index, worked out from outlines and rounded outward, so it can be 1 nm off KiCad's, and a footprint's reference and value count as visible whatever the board's layer visibility. A footprint's child named with its footprint goes with it (`FilterCollectorForHierarchy`) for every command here but `align_items`, whose `GetSelections` runs no such filter: there it stays in the list as KiCad keeps it. In `align_items` a group member named with its group is dropped, where KiCad's skip checks only `GetParent()` and moves it twice; a pad whose footprint a named group holds is dropped, where KiCad moves the footprint twice; and "first named wins" for a pad named with its footprint is fixed by the order named, where KiCad's order follows pointer order. Two moves that would carry one item are refused with `invalid_argument`. `position_relative` takes the request frame's origin for the dialog's local origin, takes X and Y where the dialog also offers polar entry, and breaks a tie for the top-left item by the order named, where KiCad's goes by pointer order. `swap_positions` refuses a track (which KiCad's Swap leaves out), an arc, dimension or generator (whose `SetPosition` sets one point), a zone (whose `SetPosition` does nothing), a barcode (whose layer change rebuilds it) and a footprint's field or drawing, where KiCad drops, reshapes or keeps them; footprints that stand for pads join the end in the order named, where KiCad appends them in pointer order. `swap_pad_nets` refuses an item that isn't a pad, where `PadFilter` drops it, and answers the editor's question about unselected pads with its default, "Ignore Unselected Pads"; it checks locks in the order the changes are scheduled, where KiCad goes through a hash map. `group_items` refuses a footprint's child, a target or a constraint, and a call left with fewer than two items, where KiCad's Group leaves such items out or does nothing; it always takes an item's top-level group, as with no group entered. `ungroup` refuses an item that isn't a group (a generator included), where KiCad's Ungroup skips it or breaks up the generator; a group named on its own ungroups even inside another, as in a group the editor has entered. `group_items` checks no locks, as KiCad's Group doesn't; `ungroup` refuses a locked group unless `include_locked`, where KiCad's Ungroup checks no locks, as ungrouping deletes a locked item and unlocks its members; it also refuses a group inside a footprint. `justify_text` asks `IsLocked()` as KiCad does, so a field of a locked footprint isn't locked through it. `justify_text` checks locks after the hierarchy filter, as KiCad's handler does, and treats a group's member named alone as itself.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `move_items`, `move_items_to`, `rotate_items`, `flip_items`, `mirror_items`,
//! `duplicate_items`, `align_items`, `distribute_items`, `position_relative`,
//! `swap_positions`, `swap_pad_nets`, `justify_text`, `group_items` and `ungroup`: the edit
//! tool's move, turn, flip, mirror, duplicate, swaps and justification of a selection, the
//! align, distribute and position relative tools', and the group tool's, staged as changes for
//! one commit.

use std::collections::{HashMap, HashSet};

use lf_board::align_distribute::{Alignment, Distribution, align_moves, distribute_moves};
use lf_board::selection::{flip_point, item_position, modification_point, rotation_point};
use lf_board::{Board, BoardItem, GeneratorKind, HorizAlign, ItemId};
use lf_commit::{Change, Commit};
use lf_geom::{Box2I, EdaAngle, FlipDirection, Vector2I};
use lf_inspect::{Inspector, ResolvedFrame, pad_by_ref};

use crate::command::{About, Command};
use crate::dispatch::{board_error, connection_error, coordinate, framed_point, resolve};
use crate::edit::{
    Entry, Placing, Source, is_locked, kicad_is_locked, locked_group_of, locked_refusal,
    stage_entries,
};
use crate::error::ApiError;

/// What a transform command would change, and the named items a mirror leaves alone.
#[derive(Debug, Default)]
pub struct StagedTransform {
    /// The changed items, each from the board's state to its new one: zones and a footprint's
    /// children included.
    pub changes: Vec<Change>,
    /// The named items a mirror skips, in the order named.
    pub skipped: Vec<ItemId>,
}

/// Whether the command is one of the transforms this module stages.
pub fn is_transform(command: &Command) -> bool {
    matches!(
        command,
        Command::MoveItems { .. }
            | Command::MoveItemsTo { .. }
            | Command::RotateItems { .. }
            | Command::FlipItems { .. }
            | Command::MirrorItems { .. }
            | Command::AlignItems { .. }
            | Command::DistributeItems { .. }
            | Command::PositionRelative { .. }
            | Command::SwapPositions { .. }
    )
}

/// The items `ids` name, each with the text that named it: a UUID, a footprint reference or a
/// pad as `REF.PAD`.
fn named(board: &Board, ids: &[String]) -> Result<Vec<(String, ItemId)>, ApiError> {
    if ids.is_empty() {
        return Err(ApiError::invalid("give the items in ids"));
    }
    ids.iter()
        .map(|given| {
            let id = match pad_by_ref(board, given).map_err(|e| connection_error(&e))? {
                Some(pad) => pad,
                None => resolve(board, given)?,
            };
            Ok((given.clone(), id))
        })
        .collect()
}

/// Refuses the call if any named item is locked (in a locked group too, or a pad or field of a
/// locked footprint), or is a group or generator holding a locked item, as
/// `FilterCollectorForLockedItems` drops it for `IsLocked() || HasLockedDescendant()`. A
/// generator's member is checked as its generator, which the editor selects for it
/// (`FilterCollectorForHierarchy` runs first), and the message names both.
fn refuse_locked(
    board: &Board,
    named: &[(String, ItemId)],
    frame: &ResolvedFrame,
    what: &str,
) -> Result<(), ApiError> {
    refuse_locked_by(board, named, frame, what, is_locked)
}

/// What a lock check asks of one item.
type LockTest = fn(&Board, &ItemId, &BoardItem, &ResolvedFrame) -> bool;

/// [`refuse_locked`] with `locked` deciding whether an item is locked.
fn refuse_locked_by(
    board: &Board,
    named: &[(String, ItemId)],
    frame: &ResolvedFrame,
    what: &str,
    locked: LockTest,
) -> Result<(), ApiError> {
    for (given, named_id) in named {
        let id = &lf_board::selection::selected_item(board, named_id);
        let Some(item) = board.item(id) else { continue };
        // The subject of each message: the item named, or the pattern that stands for it.
        let subject = if id == named_id {
            given.clone()
        } else {
            format!("{given} is in the tuning pattern {id}, which")
        };
        if let Some(group) = locked_group_of(board, id) {
            return Err(ApiError::invalid(format!(
                "{subject} is in the locked group {}, so {what}; unlock the group first, or give \
                 include_locked: true",
                group_name(board, &group)
            )));
        }
        if locked(board, id, item, frame) {
            return Err(locked_refusal(&subject, what));
        }
        if let Some(inner) = locked_descendant(board, id, frame, locked) {
            return Err(ApiError::invalid(format!(
                "{subject} holds the locked item {inner}, so {what}; unlock it first, or give \
                 include_locked: true"
            )));
        }
    }
    Ok(())
}

/// A group's name, or its UUID when it has none.
fn group_name(board: &Board, id: &ItemId) -> String {
    match board.item(id) {
        Some(BoardItem::Group(g)) if !g.name.is_empty() => format!("{:?}", g.name),
        _ => id.to_string(),
    }
}

/// `PCB_SELECTION_TOOL::HasLockedDescendant`: a locked member of a group or generator, at any
/// depth, not counting a footprint's children.
fn locked_descendant(
    board: &Board,
    id: &ItemId,
    frame: &ResolvedFrame,
    locked: LockTest,
) -> Option<ItemId> {
    let mut seen = HashSet::from([*id]);
    let mut stack = match board.item(id) {
        Some(item @ (BoardItem::Group(_) | BoardItem::Generator(_))) => Board::member_uuids(item),
        _ => return None,
    };
    while let Some(member) = stack.pop() {
        if !seen.insert(member) {
            continue;
        }
        let Some(item) = board.item(&member) else {
            continue;
        };
        if locked(board, &member, item, frame) {
            return Some(member);
        }
        if matches!(item, BoardItem::Group(_) | BoardItem::Generator(_)) {
            stack.extend(Board::member_uuids(item));
        }
    }
    None
}

/// A grid in millimetres, as board units: finite and above zero.
fn grid_iu(grid: Option<f64>) -> Result<Option<i32>, ApiError> {
    let Some(mm) = grid else {
        return Ok(None);
    };
    let iu = coordinate("grid", mm)?;
    if iu <= 0 {
        return Err(ApiError::invalid(format!(
            "grid = {mm} mm: a grid is above 0 mm"
        )));
    }
    Ok(Some(iu))
}

/// The items' boxes, worked out on the board as it is.
fn boxes<'a>(board: &'a Board, inspector: &'a Inspector) -> impl Fn(&ItemId) -> Option<Box2I> + 'a {
    move |id| {
        inspector
            .fresh_bounding_box(board, id)
            .map(|[x0, y0, x1, y1]| {
                Box2I::new(
                    Vector2I::new(x0 as i32, y0 as i32),
                    Vector2I::new((x1 - x0) as i32, (y1 - y0) as i32),
                )
            })
    }
}

/// What a call's `about` names: KiCad's centre (worked out by `centre`), the first item's
/// position, or a point in the frame.
fn about_point(
    board: &Board,
    about: Option<&About>,
    named: &[(String, ItemId)],
    frame: &ResolvedFrame,
    boxes: &dyn Fn(&ItemId) -> Option<Box2I>,
    centre: impl FnOnce() -> Vector2I,
) -> Result<Vector2I, ApiError> {
    match about.unwrap_or(&About::Centre) {
        About::Centre => Ok(centre()),
        About::Anchor => {
            let (given, first) = &named[0];
            item_position(board, first, boxes)
                .ok_or_else(|| ApiError::invalid(format!("{given} has no position to turn about")))
        }
        About::Point { x, y } => framed_point(frame, *x, *y),
    }
}

/// The changes the copies make to the board's items.
fn changes_of(board: &Board, copies: Vec<(ItemId, BoardItem)>) -> Vec<Change> {
    copies
        .into_iter()
        .filter_map(|(id, after)| {
            let before = board.item(&id)?.clone();
            (before != after).then_some(Change {
                id,
                before: Some(before),
                after: Some(after),
            })
        })
        .collect()
}

/// The changes one transform command makes, staged off the board: the board is left as it
/// was. `frame` is the envelope's, for points and deltas.
pub fn stage_transform(
    board: &Board,
    inspector: &Inspector,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<StagedTransform, ApiError> {
    let boxes = boxes(board, inspector);
    let boxes: &dyn Fn(&ItemId) -> Option<Box2I> = &boxes;
    let check = |ids: &[String], include_locked: &Option<bool>, what: &str| {
        let named = named(board, ids)?;
        if !include_locked.unwrap_or(false) {
            refuse_locked(board, &named, frame, what)?;
        }
        let keys: Vec<ItemId> = named.iter().map(|(_, id)| *id).collect();
        // `FilterCollectorForHierarchy`: a member goes with its named group, not on its own,
        // so it isn't normalised as a named item would be.
        Ok::<_, ApiError>((named, lf_board::selection::selection(board, &keys)))
    };
    let mut staged = StagedTransform::default();
    match command {
        Command::MoveItems {
            ids,
            dx,
            dy,
            include_locked,
        } => {
            let (_, keys) = check(ids, include_locked, "it can't move")?;
            // A delta: only the Y sign of the frame applies, not its origin.
            let sign = if frame.frame().y_up { -1 } else { 1 };
            let offset = Vector2I::new(coordinate("dx", *dx)?, sign * coordinate("dy", *dy)?);
            let copies = board
                .moved_copies(&keys, offset)
                .map_err(|e| board_error(&e))?;
            staged.changes = changes_of(board, copies);
        }
        Command::MoveItemsTo {
            ids,
            x,
            y,
            include_locked,
        } => {
            let (_, keys) = check(ids, include_locked, "it can't move")?;
            let to = framed_point(frame, *x, *y)?;
            let from = modification_point(board, &keys, None, boxes);
            let offset = Vector2I::new(
                checked_delta("x", to.x, from.x)?,
                checked_delta("y", to.y, from.y)?,
            );
            let copies = board
                .moved_copies(&keys, offset)
                .map_err(|e| board_error(&e))?;
            staged.changes = changes_of(board, copies);
        }
        Command::RotateItems {
            ids,
            angle,
            about,
            grid,
            include_locked,
        } => {
            let (named, keys) = check(ids, include_locked, "it can't turn")?;
            if !angle.is_finite() {
                return Err(ApiError::invalid(format!("angle {angle} is not finite")));
            }
            let grid = grid_iu(*grid)?;
            let centre = about_point(board, about.as_ref(), &named, frame, boxes, || {
                rotation_point(board, &keys, grid, boxes)
            })?;
            let angle = EdaAngle::from_degrees(*angle);
            let copies = board
                .transformed_copies(&keys, lf_board::ItemTransform::Rotate { centre, angle })
                .map_err(|e| board_error(&e))?;
            staged.changes = changes_of(board, copies);
        }
        Command::FlipItems {
            ids,
            about,
            direction,
            grid,
            include_locked,
        } => {
            let (named, keys) = check(ids, include_locked, "it can't flip")?;
            let direction = match direction.as_deref() {
                None | Some("left_right") => FlipDirection::LeftRight,
                Some("top_bottom") => FlipDirection::TopBottom,
                Some(other) => {
                    return Err(ApiError::invalid(format!(
                        "direction {other:?}: a flip is \"left_right\" or \"top_bottom\""
                    )));
                }
            };
            let grid = grid_iu(*grid)?;
            let centre = about_point(board, about.as_ref(), &named, frame, boxes, || {
                let p = flip_point(board, &keys, boxes);
                grid.map_or(p, |g| lf_board::selection::snap_to_grid(board, p, g))
            })?;
            let copies = board
                .transformed_copies(&keys, lf_board::ItemTransform::Flip { centre, direction })
                .map_err(|e| board_error(&e))?;
            staged.changes = changes_of(board, copies);
        }
        Command::MirrorItems {
            ids,
            direction,
            about,
            grid,
            include_locked,
        } => {
            let (named, keys) = check(ids, include_locked, "it can't mirror")?;
            // `mirrorH` mirrors left to right about a vertical axis; `mirrorV` top to bottom.
            let direction = match direction.as_str() {
                "horizontal" => FlipDirection::LeftRight,
                "vertical" => FlipDirection::TopBottom,
                other => {
                    return Err(ApiError::invalid(format!(
                        "direction {other:?}: a mirror is \"horizontal\" or \"vertical\""
                    )));
                }
            };
            let grid = grid_iu(*grid)?;
            let centre = about_point(board, about.as_ref(), &named, frame, boxes, || {
                modification_point(board, &keys, grid, boxes)
            })?;
            let (copies, skipped) = board
                .mirrored_copies(&keys, centre, direction)
                .map_err(|e| board_error(&e))?;
            staged.changes = changes_of(board, copies);
            staged.skipped = skipped;
        }
        Command::AlignItems {
            ids,
            to,
            include_locked,
        } => {
            let to = Alignment::from_name(to).ok_or_else(|| {
                ApiError::invalid(format!(
                    "to {to:?}: an alignment is \"top\", \"bottom\", \"left\", \"right\", \
                     \"center_x\" or \"center_y\""
                ))
            })?;
            let moves = align(
                board,
                inspector,
                ids,
                to,
                include_locked.unwrap_or(false),
                frame,
            )?;
            staged.changes = moved_each(board, &moves)?;
        }
        Command::DistributeItems {
            ids,
            by,
            include_locked,
        } => {
            let by = Distribution::from_name(by).ok_or_else(|| {
                ApiError::invalid(format!(
                    "by {by:?}: a distribution is \"horizontal_centers\", \"horizontal_gaps\", \
                     \"vertical_centers\" or \"vertical_gaps\""
                ))
            })?;
            let (named, keys) = check(ids, include_locked, "it can't move")?;
            if keys.len() < 3 {
                return Ok(staged);
            }
            let names = given_names(board, &named);
            let mut placed = Vec::with_capacity(keys.len());
            for id in &keys {
                let given = names.get(id).map_or_else(|| id.to_string(), Clone::clone);
                placed.push((*id, arrange_box(board, inspector, &given, id)?));
            }
            let moves = distribute_moves(&placed, by);
            staged.changes = moved_each(board, &moves)?;
        }
        Command::PositionRelative {
            ids,
            reference,
            dx,
            dy,
            include_locked,
        } => {
            let (_, keys) = check(ids, include_locked, "it can't move")?;
            staged.changes =
                position_relative(board, inspector, &keys, reference, *dx, *dy, frame)?;
        }
        Command::SwapPositions {
            ids,
            include_locked,
        } => {
            staged.changes = swap_positions(
                board,
                inspector,
                ids,
                include_locked.unwrap_or(false),
                frame,
            )?;
        }
        other => {
            return Err(ApiError::internal(format!(
                "{} is not a transform",
                other.name()
            )));
        }
    }
    Ok(staged)
}

/// Each item's `GetPosition()`, a group's from its ported box.
fn exact_position(
    board: &Board,
    inspector: &Inspector,
    given: &str,
    id: &ItemId,
) -> Result<Vector2I, ApiError> {
    let other = boxes(board, inspector);
    let exact = |id: &ItemId| lf_board::item_box::item_box(board, id, false, &other);
    item_position(board, id, &exact)
        .ok_or_else(|| ApiError::invalid(format!("{given} has no position")))
}

/// `PCB_SELECTION::GetTopLeftItem`: the item with the least X, and of those the least Y; the
/// first named wins a tie.
fn top_left(
    board: &Board,
    inspector: &Inspector,
    items: impl Iterator<Item = ItemId>,
) -> Result<Option<Vector2I>, ApiError> {
    let mut best: Option<Vector2I> = None;
    for id in items {
        let p = exact_position(board, inspector, &id.to_string(), &id)?;
        if best.is_none_or(|b| p.x < b.x || (p.x == b.x && p.y < b.y)) {
            best = Some(p);
        }
    }
    Ok(best)
}

/// The moves of `position_relative` (`POSITION_RELATIVE_TOOL::PositionRelative`,
/// `RelativeItemSelectionMove` and `DIALOG_POSITION_RELATIVE::OnOkClick`): the anchor is the
/// top-left footprint's position, else the top-left pad's, else the top-left item's; the
/// selection moves so the anchor lands on the reference's point plus the offset. A pad moves
/// its footprint (`moveSelectionBy` without free pads), each footprint once.
fn position_relative(
    board: &Board,
    inspector: &Inspector,
    keys: &[ItemId],
    reference: &str,
    dx: f64,
    dy: f64,
    frame: &ResolvedFrame,
) -> Result<Vec<Change>, ApiError> {
    let at = match reference {
        // The local coordinates origin, which the request's frame stands for.
        "origin" => framed_point(frame, 0.0, 0.0)?,
        "grid_origin" => {
            let (x, y) = board.design_settings.grid_origin;
            Vector2I::new(x, y)
        }
        given => {
            let (_, id) = named(board, &[given.to_string()])?.remove(0);
            exact_position(board, inspector, given, &id)?
        }
    };
    // An offset: only the Y sign of the frame applies, not its origin.
    let sign = if frame.frame().y_up { -1 } else { 1 };
    let offset = Vector2I::new(coordinate("dx", dx)?, sign * coordinate("dy", dy)?);
    let is = |id: &ItemId, pad: bool| matches!(board.item(id), Some(BoardItem::Pad(_))) == pad;
    let footprints = keys
        .iter()
        .copied()
        .filter(|id| matches!(board.item(id), Some(BoardItem::Footprint(_))));
    let anchor = match top_left(board, inspector, footprints)? {
        Some(p) => Some(p),
        None => top_left(
            board,
            inspector,
            keys.iter().copied().filter(|id| is(id, true)),
        )?,
    };
    let anchor = match anchor {
        Some(p) => p,
        None => match top_left(board, inspector, keys.iter().copied())? {
            Some(p) => p,
            None => return Ok(Vec::new()),
        },
    };
    let delta = |axis: &str, to: i32, by: i32, from: i32| {
        i32::try_from(i64::from(to) + i64::from(by) - i64::from(from)).map_err(|_| {
            ApiError::invalid(format!(
                "the move along {axis} is beyond the board's coordinate range"
            ))
        })
    };
    let translation = Vector2I::new(
        delta("x", at.x, offset.x, anchor.x)?,
        delta("y", at.y, offset.y, anchor.y)?,
    );
    let index = board.index();
    let mut movers: Vec<ItemId> = Vec::with_capacity(keys.len());
    for id in keys {
        let mover = match (board.item(id), index.listed_by(id).first()) {
            (Some(BoardItem::Pad(_)), Some(fp)) => *fp,
            _ => *id,
        };
        if !movers.contains(&mover) {
            movers.push(mover);
        }
    }
    let copies = board
        .moved_copies(&movers, translation)
        .map_err(|e| board_error(&e))?;
    Ok(changes_of(board, copies))
}

/// Whether `EDIT_TOOL::Swap` can place an item: one whose `SetPosition` moves all of it.
/// A track is left out by the tool itself; an arc's, a dimension's and a generator's
/// `SetPosition` set only one point, a zone's does nothing, and a barcode's layer change
/// rebuilds it, which isn't ported.
fn swap_takes(item: &BoardItem) -> bool {
    matches!(
        item,
        BoardItem::Footprint(_)
            | BoardItem::Via(_)
            | BoardItem::Shape(_)
            | BoardItem::TextBox(_)
            | BoardItem::Text(_)
            | BoardItem::Target(_)
            | BoardItem::Point(_)
            | BoardItem::ReferenceImage(_)
            | BoardItem::Table(_)
            | BoardItem::Group(_)
    )
}

/// `GetLayer()` of the kinds Swap trades layers for.
fn swap_layer(item: &BoardItem) -> Option<lf_board::PcbLayerId> {
    Some(match item {
        // `PCB_VIA::GetLayer`: its drill's start.
        BoardItem::Via(via) => via.padstack.drill.start,
        BoardItem::Shape(shape) => shape.layer,
        BoardItem::TextBox(tb) => tb.shape.layer,
        BoardItem::Text(text) => text.layer,
        BoardItem::Target(target) => target.layer,
        BoardItem::Point(point) => point.layer,
        BoardItem::ReferenceImage(image) => image.layer,
        BoardItem::Table(table) => table.layer,
        _ => return None,
    })
}

/// `SetLayer` of the kinds Swap trades layers for. A shape (a text box too) off copper loses
/// its net (`PCB_SHAPE::SetLayer`); a via's drill starts there (`PCB_VIA::SetLayer`).
fn set_swap_layer(item: &mut BoardItem, layer: lf_board::PcbLayerId) {
    match item {
        BoardItem::Via(via) => via.padstack.drill.start = layer,
        BoardItem::Shape(shape) => {
            shape.layer = layer;
            if !layer.is_copper() {
                shape.net = None;
            }
        }
        BoardItem::TextBox(tb) => {
            tb.shape.layer = layer;
            if !layer.is_copper() {
                tb.shape.net = None;
            }
        }
        BoardItem::Text(text) => text.layer = layer,
        BoardItem::Target(target) => target.layer = layer,
        BoardItem::Point(point) => point.layer = layer,
        BoardItem::ReferenceImage(image) => image.layer = layer,
        BoardItem::Table(table) => table.set_layer(layer),
        _ => {}
    }
}

/// The changes `swap_positions` makes (`EDIT_TOOL::Swap`): the selection as the tool takes it
/// (`FilterCollectorForHierarchy`, then a pad given to its footprint), in the order named;
/// each pair in turn, the first with the second, the second with the third and so on, trades
/// positions, and two footprints also trade sides and orientations, two other items of one
/// kind (not groups) their layers. Fewer than two items change nothing.
fn swap_positions(
    board: &Board,
    inspector: &Inspector,
    ids: &[String],
    include_locked: bool,
    frame: &ResolvedFrame,
) -> Result<Vec<Change>, ApiError> {
    let named = named(board, ids)?;
    let index = board.index();
    let mut names = given_names(board, &named);
    for (given, id) in &named {
        if let (Some(BoardItem::Pad(_)), Some(fp)) = (board.item(id), index.listed_by(id).first()) {
            names.entry(*fp).or_insert_with(|| given.clone());
        }
    }
    let raw: Vec<ItemId> = named.iter().map(|(_, id)| *id).collect();
    let selection = lf_board::selection::selection_with_pads_promoted(board, &raw);
    let name = |id: &ItemId| names.get(id).map_or_else(|| id.to_string(), Clone::clone);
    let mut chosen = Vec::with_capacity(selection.len());
    for id in &selection {
        let Some(item) = board.item(id) else { continue };
        let given = name(id);
        if let Some(owner) = index.listed_by(id).first() {
            let reference = match board.item(owner) {
                Some(BoardItem::Footprint(fp)) => crate::view::field_text(board, fp, "Reference"),
                _ => owner.to_string(),
            };
            return Err(ApiError::invalid(format!(
                "{given} belongs to the footprint {reference}, which moves it; name the \
                 footprint"
            )));
        }
        if matches!(item, BoardItem::Track(_)) {
            return Err(ApiError::invalid(format!(
                "{given} is a track, which the editor's Swap leaves out"
            )));
        }
        if !swap_takes(item) {
            return Err(ApiError::invalid(format!(
                "{given} is a {}, which Swap can't put in another item's place",
                lf_inspect::kind_name(item)
            )));
        }
        chosen.push((given, *id));
    }
    if !include_locked {
        refuse_locked(board, &chosen, frame, "it can't move")?;
    }
    if selection.len() < 2 {
        return Ok(Vec::new());
    }
    let mut position: HashMap<ItemId, Vector2I> = HashMap::new();
    for (given, id) in &chosen {
        position.insert(*id, exact_position(board, inspector, given, id)?);
    }
    let mut scratch = board.clone();
    // `SetPosition`: each of these kinds moves all of itself by the difference.
    let set_position = |scratch: &mut Board, id: &ItemId, from: Vector2I, to: Vector2I| {
        let offset = Vector2I::new(
            checked_delta("x", to.x, from.x)?,
            checked_delta("y", to.y, from.y)?,
        );
        for (key, item) in scratch
            .moved_copies(std::slice::from_ref(id), offset)
            .map_err(|e| board_error(&e))?
        {
            scratch.replace_item(&key, item);
        }
        Ok::<_, ApiError>(())
    };
    for pair in selection.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (a_pos, b_pos) = (position[&a], position[&b]);
        set_position(&mut scratch, &a, a_pos, b_pos)?;
        set_position(&mut scratch, &b, b_pos, a_pos)?;
        position.insert(a, b_pos);
        position.insert(b, a_pos);
        match (scratch.item(&a), scratch.item(&b)) {
            (Some(BoardItem::Footprint(fa)), Some(BoardItem::Footprint(fb))) => {
                let (a_angle, b_angle) = (fa.orientation(), fb.orientation());
                if fa.is_flipped() != fb.is_flipped() {
                    scratch
                        .flip_footprint(&a, b_pos, FlipDirection::TopBottom)
                        .map_err(|e| board_error(&e))?;
                    scratch
                        .flip_footprint(&b, a_pos, FlipDirection::TopBottom)
                        .map_err(|e| board_error(&e))?;
                }
                scratch
                    .set_footprint_orientation(&a, b_angle)
                    .map_err(|e| board_error(&e))?;
                scratch
                    .set_footprint_orientation(&b, a_angle)
                    .map_err(|e| board_error(&e))?;
            }
            (Some(ia), Some(ib)) if std::mem::discriminant(ia) == std::mem::discriminant(ib) => {
                if let (Some(la), Some(lb)) = (swap_layer(ia), swap_layer(ib)) {
                    scratch.edit_item(&a, |item| set_swap_layer(item, lb));
                    scratch.edit_item(&b, |item| set_swap_layer(item, la));
                }
            }
            _ => {}
        }
    }
    // Everything the swaps can reach: the items, the members of groups, footprints' children.
    let mut reached = Vec::new();
    for id in board
        .items_to_move(&selection)
        .map_err(|e| board_error(&e))?
    {
        reached.push(id);
        if let Some(item @ BoardItem::Footprint(_)) = board.item(&id) {
            reached.extend(Board::referenced_ids(item));
        }
    }
    let copies = reached
        .into_iter()
        .filter_map(|id| scratch.item(&id).map(|item| (id, item.clone())))
        .collect();
    Ok(changes_of(board, copies))
}

/// The changes `swap_pad_nets` makes (`EDIT_TOOL::SwapPadNets`): each pad, in the order named,
/// takes the next one's net, the last the first's; the tracks, arcs, vias, pads and shapes the
/// connectivity engine joins to a pad on its net (zones left out) take the pad's new net, but
/// pads not named keep theirs, as the editor's question defaults to ("Ignore Unselected
/// Pads"). Copper that would take two nets refuses the call, as does a locked item whose net
/// would change, unless `include_locked`. Fewer than two pads, or pads all on one net, change
/// nothing.
pub fn stage_swap_pad_nets(
    board: &Board,
    connectivity: &lf_connectivity::Connectivity,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<Vec<Change>, ApiError> {
    let Command::SwapPadNets {
        ids,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not swap_pad_nets",
            command.name()
        )));
    };
    // `PadFilter`: only pads; the selection holds each once.
    let mut pads: Vec<(String, ItemId)> = Vec::new();
    for (given, id) in named(board, ids)? {
        if !matches!(board.item(&id), Some(BoardItem::Pad(_))) {
            return Err(ApiError::invalid(format!(
                "{given} is not a pad; swap_pad_nets takes pads, as REF.PAD"
            )));
        }
        if !pads.iter().any(|(_, p)| *p == id) {
            pads.push((given, id));
        }
    }
    let net = |id: &ItemId| board.item(id).and_then(BoardItem::net).map(str::to_string);
    let original: Vec<Option<String>> = pads.iter().map(|(_, id)| net(id)).collect();
    if pads.len() < 2 || original.iter().all(|n| *n == original[0]) {
        return Ok(Vec::new());
    }
    let new_net = |i: usize| original[(i + 1) % pads.len()].clone();
    // `ScheduleNetSwap`: one new net per item, in the order first scheduled.
    let mut scheduled: Vec<(ItemId, Option<String>)> = Vec::new();
    let mut schedule =
        |id: ItemId, to: Option<String>| match scheduled.iter().find(|(i, _)| *i == id) {
            Some((_, already)) if *already != to => Err(ApiError::invalid(
                "copper joined to these pads would take two different nets, so the editor \
                 doesn't swap them",
            )),
            Some(_) => Ok(()),
            None => {
                scheduled.push((id, to));
                Ok(())
            }
        };
    for (i, (_, id)) in pads.iter().enumerate() {
        schedule(*id, new_net(i))?;
    }
    for (i, (_, id)) in pads.iter().enumerate() {
        for other in connectivity.connected_on_net(id) {
            let Some(item) = board.item(&other) else {
                continue;
            };
            if !matches!(
                item,
                BoardItem::Track(_)
                    | BoardItem::Arc(_)
                    | BoardItem::Via(_)
                    | BoardItem::Pad(_)
                    | BoardItem::Shape(_)
            ) || net(&other) != original[i]
            {
                continue;
            }
            schedule(other, new_net(i))?;
        }
    }
    let named_pad = |id: &ItemId| pads.iter().find(|(_, p)| p == id).map(|(g, _)| g.clone());
    let mut changes = Vec::new();
    for (id, to) in scheduled {
        let Some(item) = board.item(&id) else {
            continue;
        };
        if item.net().map(str::to_string) == to {
            continue;
        }
        let given = named_pad(&id);
        // Pads not named keep their nets.
        if matches!(item, BoardItem::Pad(_)) && given.is_none() {
            continue;
        }
        if !include_locked.unwrap_or(false) && is_locked(board, &id, item, frame) {
            let subject = given.unwrap_or_else(|| id.to_string());
            return Err(locked_refusal(&subject, "its net can't change"));
        }
        let mut after = item.clone();
        after.set_net(to);
        changes.push(Change {
            id,
            before: Some(item.clone()),
            after: Some(after),
        });
    }
    Ok(changes)
}

/// The box Align and Distribute go by (`getBoundingBox`): a footprint's without its text, any
/// other item's `GetBoundingBox`. Refused for an item with none, such as a generator.
fn arrange_box(
    board: &Board,
    inspector: &Inspector,
    given: &str,
    id: &ItemId,
) -> Result<Box2I, ApiError> {
    // The ported boxes where lf-board has them (`item_box`); the index for the rest.
    let boxes = boxes(board, inspector);
    lf_board::item_box::item_box(board, id, true, &boxes)
        .ok_or_else(|| ApiError::invalid(format!("{given} has no box to line up by")))
}

/// The text that named each selected item, by the item the selection holds for it.
fn given_names(board: &Board, named: &[(String, ItemId)]) -> HashMap<ItemId, String> {
    let mut names = HashMap::new();
    for (given, id) in named {
        names
            .entry(lf_board::selection::selected_item(board, id))
            .or_insert_with(|| given.clone());
    }
    names
}

/// The moves `align_items` makes (`ALIGN_DISTRIBUTE_TOOL::GetSelections` and the Align
/// functions): a pad stands for its footprint with the pad's own box, each item once, the first
/// time it comes, so a pad named before its footprint gives the footprint the pad's box; a
/// locked item, unless `include_locked`, is aligned to and never moves. A footprint's child
/// selected through a parent (its footprint, or a group above it or its footprint, is named)
/// stays in the list, and can be the target, but stays put; a pad whose footprint a named group
/// holds is dropped. Fewer than two items make no moves.
fn align(
    board: &Board,
    inspector: &Inspector,
    ids: &[String],
    to: Alignment,
    include_locked: bool,
    frame: &ResolvedFrame,
) -> Result<Vec<(ItemId, Vector2I)>, ApiError> {
    let named = named(board, ids)?;
    let names = given_names(board, &named);
    let keys: Vec<ItemId> = named.iter().map(|(_, id)| *id).collect();
    // `GetSelections` runs no hierarchy filter: a child named with its footprint stays in the
    // list, and can be the target, but doesn't move (`GetParent()->IsSelected()`).
    let kept = lf_board::selection::selection_keeping_children(board, &keys);
    let selected: HashSet<ItemId> = kept.iter().copied().collect();
    let index = board.index();
    // Selected through a parent: its footprint is named, or a group or generator above it or
    // above its footprint is (`highlightInternal` marks everything under a selected group).
    let through_parent = |id: &ItemId| {
        let mut seen = HashSet::new();
        let mut stack: Vec<ItemId> = index.named_by_key(id).to_vec();
        stack.extend(index.listed_by(id));
        while let Some(parent) = stack.pop() {
            if !seen.insert(parent) {
                continue;
            }
            if selected.contains(&parent) {
                return true;
            }
            stack.extend(index.named_by_key(&parent));
            stack.extend(index.listed_by(&parent));
        }
        false
    };
    let mut items = Vec::new();
    let mut locked = Vec::new();
    let mut listed = HashSet::new();
    let mut stays = HashSet::new();
    for id in &kept {
        let Some(item) = board.item(id) else { continue };
        let given = names.get(id).map_or_else(|| id.to_string(), Clone::clone);
        let owner = index.listed_by(id).first().copied();
        let (listed_id, bbox, is_locked) = match (item, owner) {
            (BoardItem::Pad(_), Some(fp_id)) => {
                let Some(fp_item @ BoardItem::Footprint(fp)) = board.item(&fp_id) else {
                    continue;
                };
                // A footprint a named group already carries isn't promoted again, where
                // KiCad would move it twice.
                if !selected.contains(&fp_id) && through_parent(&fp_id) {
                    continue;
                }
                let bbox = lf_board::bounding_box::bounding_box(board, item, Some(fp)).ok_or_else(
                    || ApiError::invalid(format!("{given} has no box to line up by")),
                )?;
                (fp_id, bbox, is_locked(board, &fp_id, fp_item, frame))
            }
            _ => {
                if through_parent(id) {
                    stays.insert(*id);
                }
                (
                    *id,
                    arrange_box(board, inspector, &given, id)?,
                    is_locked(board, id, item, frame),
                )
            }
        };
        if !listed.insert(listed_id) {
            continue;
        }
        if is_locked && !include_locked {
            locked.push((listed_id, bbox));
        } else {
            items.push((listed_id, bbox));
        }
    }
    if items.len() + locked.len() < 2 {
        return Ok(Vec::new());
    }
    if !include_locked {
        for (id, _) in &items {
            if let Some(inner) = locked_descendant(board, id, frame, is_locked) {
                let given = names.get(id).map_or_else(|| id.to_string(), Clone::clone);
                return Err(ApiError::invalid(format!(
                    "{given} holds the locked item {inner}, so it can't move; unlock it first, or \
                     give include_locked: true"
                )));
            }
        }
    }
    Ok(align_moves(&items, &locked, to)
        .into_iter()
        .filter(|(id, d)| !stays.contains(id) && *d != Vector2I::default())
        .collect())
}

/// The changes of moving each item by its own offset, as the tool's `Move` of each in turn.
/// Two moves that would both carry one item are refused, naming the two items moved.
fn moved_each(board: &Board, moves: &[(ItemId, Vector2I)]) -> Result<Vec<Change>, ApiError> {
    let mut copies: Vec<(ItemId, BoardItem)> = Vec::new();
    let mut moved_by: HashMap<ItemId, ItemId> = HashMap::new();
    for (id, offset) in moves {
        for (key, item) in board
            .moved_copies(std::slice::from_ref(id), *offset)
            .map_err(|e| board_error(&e))?
        {
            if let Some(first) = moved_by.insert(key, *id) {
                return Err(ApiError::invalid(format!(
                    "{first} and {id} would both move {key}; name one of them"
                )));
            }
            copies.push((key, item));
        }
    }
    Ok(changes_of(board, copies))
}

/// `to - from` as a move along one axis, if it fits the coordinate range.
fn checked_delta(axis: &str, to: i32, from: i32) -> Result<i32, ApiError> {
    i32::try_from(i64::from(to) - i64::from(from)).map_err(|_| {
        ApiError::invalid(format!(
            "the move along {axis} is beyond the board's coordinate range"
        ))
    })
}

/// What `duplicate_items` would change: the copies, what they own, and the groups they join.
#[derive(Debug, Default)]
pub struct StagedDuplicate {
    pub changes: Vec<Change>,
    /// The key of each copy, in the order the originals were named.
    pub added: Vec<ItemId>,
}

/// The items the editor's Duplicate copies for `ids`: a pad stands for its footprint
/// (`FilterCollectorForFreePads` with promotion), any other child of a footprint is refused,
/// and a member of a named group goes with its group (`FilterCollectorForHierarchy`).
fn duplicated_selection(
    board: &Board,
    ids: &[String],
    include_locked: bool,
    frame: &ResolvedFrame,
) -> Result<Vec<(String, ItemId)>, ApiError> {
    let index = board.index();
    let named = named(board, ids)?;
    // `FilterCollectorForHierarchy`: a child of a footprint that is named too (or held by a
    // named group) goes with it, so it is neither copied on its own nor refused.
    let raw: Vec<ItemId> = named.iter().map(|(_, id)| *id).collect();
    let kept: HashSet<ItemId> = lf_board::selection::selection(board, &raw)
        .into_iter()
        .collect();
    let mut promoted = Vec::new();
    for (given, id) in named {
        if !index.listed_by(&id).is_empty() && !kept.contains(&id) {
            continue;
        }
        let Some(owner) = index.listed_by(&id).first().copied() else {
            promoted.push((given, id));
            continue;
        };
        if !matches!(board.item(&id), Some(BoardItem::Pad(_))) {
            let reference = match board.item(&owner) {
                Some(BoardItem::Footprint(fp)) => crate::view::field_text(board, fp, "Reference"),
                _ => owner.to_string(),
            };
            return Err(ApiError::invalid(format!(
                "{given} belongs to the footprint {reference}, and the editor duplicates \
                 nothing for it; name the footprint or one of its pads"
            )));
        }
        promoted.push((given, owner));
    }
    if !include_locked {
        refuse_locked(board, &promoted, frame, "it can't be duplicated")?;
    }
    for (_, id) in &mut promoted {
        *id = lf_board::selection::selected_item(board, id);
    }
    let keys: Vec<ItemId> = promoted.iter().map(|(_, id)| *id).collect();
    let kept = lf_board::selection::selection(board, &keys);
    Ok(kept
        .into_iter()
        .filter_map(|id| {
            promoted
                .iter()
                .find(|(_, k)| *k == id)
                .map(|(given, _)| (given.clone(), id))
        })
        .collect())
}

/// `hasDuplicableMember`: whether a group holds anything `DeepDuplicate` copies.
fn has_duplicable_member(board: &Board, id: &ItemId, seen: &mut HashSet<ItemId>) -> bool {
    if !seen.insert(*id) {
        return false;
    }
    let Some(BoardItem::Group(group)) = board.item(id) else {
        return false;
    };
    group.members.iter().any(|m| match board.item(m) {
        None | Some(BoardItem::DrillMap(_)) => false,
        Some(BoardItem::Group(_)) => has_duplicable_member(board, m, seen),
        Some(_) => true,
    })
}

/// The texts of an item and, for a group or generator, of each member `DeepDuplicate` copies,
/// through nested groups, as items to add. Notes in `scope` the UUIDs KiCad's map of copies
/// holds, for the constraints that go with them.
fn push_texts(
    board: &Board,
    given: &str,
    id: &ItemId,
    in_group: bool,
    entries: &mut Vec<Entry<'static>>,
    scope: &mut HashSet<lf_board::Kiid>,
) -> Result<(), ApiError> {
    let Some(item) = board.item(id) else {
        return Ok(());
    };
    let text = lf_pcb_io::item_to_sexpr_in_transport(board, id)
        .map_err(|e| ApiError::internal(format!("{given}: {e}")))?;
    let node = lf_sexpr::parse(&text).map_err(|e| ApiError::internal(format!("{given}: {e}")))?;
    // `DeepDuplicate` duplicates a member with no commit, so a zone in a group takes a name
    // only the board's zones don't have.
    entries.push(Entry {
        given: given.to_string(),
        source: Source::Text(node),
        board_zone_names_only: in_group,
    });
    let uuid_of = |key: &ItemId| {
        board
            .item(key)
            .and_then(BoardItem::file_uuid)
            .unwrap_or(*key)
    };
    scope.insert(uuid_of(id));
    let members = match item {
        BoardItem::Group(g) => g.members.clone(),
        BoardItem::Generator(g) => g.members.clone(),
        _ => return Ok(()),
    };
    for member in &members {
        match board.item(member) {
            None | Some(BoardItem::DrillMap(_)) => continue,
            Some(BoardItem::Group(_))
                if !has_duplicable_member(board, member, &mut HashSet::new()) =>
            {
                continue;
            }
            Some(BoardItem::Group(_) | BoardItem::Generator(_)) => {
                push_texts(board, given, member, true, entries, scope)?;
            }
            Some(inner) => {
                push_texts(board, given, member, true, entries, scope)?;
                // The map pairs a member's children too, so a constraint on a grouped
                // footprint's pad comes along.
                for child in Board::referenced_ids(inner) {
                    scope.insert(uuid_of(&child));
                }
            }
        }
    }
    Ok(())
}

/// The changes `duplicate_items` makes, staged off the board: the board is left as it was.
pub fn stage_duplicate(
    board: &mut Board,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<StagedDuplicate, ApiError> {
    let Command::DuplicateItems {
        ids,
        dx,
        dy,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not duplicate_items",
            command.name()
        )));
    };
    // A delta: only the Y sign of the frame applies, not its origin.
    let sign = if frame.frame().y_up { -1 } else { 1 };
    let offset = Vector2I::new(coordinate("dx", *dx)?, sign * coordinate("dy", *dy)?);
    let selection = duplicated_selection(board, ids, include_locked.unwrap_or(false), frame)?;
    // `CanDuplicateSelection`: a tuning pattern or via stitch doesn't go on its own.
    if selection.iter().all(|(_, id)| {
        matches!(board.item(id), Some(BoardItem::Generator(g)) if g.kind != GeneratorKind::ViaStack)
    }) {
        return Err(ApiError::invalid(
            "only tuning patterns or via stitches are named (a tuning pattern's track stands for \
             its pattern), and the editor duplicates none of them without other items",
        ));
    }

    let mut entries: Vec<Entry<'static>> = Vec::new();
    let mut tops: Vec<usize> = Vec::with_capacity(selection.len());
    let mut scope = HashSet::new();
    for (given, id) in &selection {
        match board.item(id) {
            Some(BoardItem::DrillChart(_) | BoardItem::DrillMap(_)) => {
                return Err(ApiError::invalid(format!(
                    "{given} is a drill chart or drill map, which the editor doesn't duplicate"
                )));
            }
            Some(BoardItem::Constraint(_)) => {
                return Err(ApiError::invalid(format!(
                    "{given} is a constraint: it is duplicated with all of its members"
                )));
            }
            Some(BoardItem::Group(_)) if !has_duplicable_member(board, id, &mut HashSet::new()) => {
                return Err(ApiError::invalid(format!(
                    "{given} is a group with nothing the editor duplicates"
                )));
            }
            _ => {}
        }
        tops.push(entries.len());
        push_texts(board, given, id, false, &mut entries, &mut scope)?;
    }
    // `CloneFullySelectedConstraints`: a board constraint whose members are all copied is
    // copied too, naming the copies.
    for child in &board.children {
        let lf_board::BoardChild::Item(key) = child else {
            continue;
        };
        let Some(BoardItem::Constraint(c)) = board.item(key) else {
            continue;
        };
        if !c.members.is_empty() && c.members.iter().all(|m| scope.contains(&m.item)) {
            let given = format!("the constraint {key}");
            push_texts(board, &given, key, false, &mut entries, &mut HashSet::new())?;
        }
    }

    let how = Placing {
        create_nets: false,
        keep_paths: true,
    };
    let staged = stage_entries(board, entries, how, None, frame)?;
    let added: Vec<ItemId> = tops.iter().map(|&at| staged.added[at]).collect();
    let mut changes = staged.changes;

    if offset != Vector2I::default() {
        // The copies on a board of their own, so the move tool's `Move` can take them.
        let mut scratch = Board::new(board.header.clone());
        let owned: HashSet<ItemId> = changes
            .iter()
            .filter_map(|c| c.after.as_ref())
            .flat_map(Board::referenced_ids)
            .collect();
        for top_level in [true, false] {
            for change in &changes {
                let Some(item) = &change.after else { continue };
                if owned.contains(&change.id) == top_level {
                    continue;
                }
                let put = if top_level {
                    scratch.add_item(change.id, item.clone())
                } else {
                    scratch.add_owned_item(change.id, item.clone())
                };
                put.map_err(|e| board_error(&e))?;
            }
        }
        // Every top-level copy, as KiCad's move takes every item it selected: a generator whose
        // own move leaves its members behind still has them moved. Each moves once.
        let tops: Vec<ItemId> = changes
            .iter()
            .filter(|c| c.after.is_some() && !owned.contains(&c.id))
            .map(|c| c.id)
            .collect();
        let moved: std::collections::HashMap<ItemId, BoardItem> = scratch
            .moved_copies(&tops, offset)
            .map_err(|e| board_error(&e))?
            .into_iter()
            .collect();
        for change in &mut changes {
            if let Some(item) = moved.get(&change.id) {
                change.after = Some(item.clone());
            }
        }
    }

    // `SetDuplicateGroup`: each copy joins its original's group.
    let mut joined: Vec<(ItemId, BoardItem)> = Vec::new();
    for ((_, id), copy) in selection.iter().zip(&added) {
        let Some(parent) = board.index().named_by_key(id).first().copied() else {
            continue;
        };
        let at = match joined.iter().position(|(p, _)| *p == parent) {
            Some(at) => at,
            None => {
                let Some(item) = board.item(&parent) else {
                    continue;
                };
                joined.push((parent, item.clone()));
                joined.len() - 1
            }
        };
        match &mut joined[at].1 {
            BoardItem::Group(g) => g.members.push(*copy),
            BoardItem::Generator(g) => g.members.push(*copy),
            _ => {}
        }
    }
    for (id, after) in joined {
        changes.push(Change {
            id,
            before: board.item(&id).cloned(),
            after: Some(after),
        });
    }
    Ok(StagedDuplicate { changes, added })
}

/// What `group_items` makes: its changes and the new group's key.
#[derive(Debug)]
pub struct StagedGroup {
    /// The new group, and each group or generator an item leaves for it.
    pub changes: Vec<Change>,
    /// The new group's key.
    pub group: ItemId,
}

/// The item the editor selects for `id` with no group entered (`FilterCollectorForHierarchy`):
/// its top-level group or generator, through nested ones, unless its own generator lets its
/// children be selected on their own (`ChildrenAreIndividuallySelectable`: a via stitch's).
fn top_level_holder(board: &Board, id: &ItemId) -> ItemId {
    let index = board.index();
    let holder = |id: &ItemId| {
        index.named_by_key(id).iter().copied().find(|p| {
            matches!(
                board.item(p),
                Some(BoardItem::Group(_) | BoardItem::Generator(_))
            )
        })
    };
    if let Some(parent) = holder(id)
        && matches!(board.item(&parent), Some(BoardItem::Generator(g)) if g.kind == GeneratorKind::ViaStitch)
    {
        return *id;
    }
    let mut top = *id;
    let mut seen = HashSet::from([top]);
    while let Some(parent) = holder(&top) {
        if !seen.insert(parent) {
            break;
        }
        top = parent;
    }
    top
}

/// The changes `group_items` makes (`PCB_GROUP_TOOL::Group`), staged off the board. The
/// selection is the tool's: an item stands for its top-level group, and `canGroupItem` takes
/// out a footprint's child and a kind that can't be grouped (`IsGroupableType`), which
/// Leadframe refuses. Locked items are grouped too, and lock the new group. An item still in
/// a group (a via stitch's via) leaves it, as `AddItem` takes it from its old group.
pub fn stage_group_items(
    board: &Board,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<StagedGroup, ApiError> {
    let Command::GroupItems { ids, name, .. } = command else {
        return Err(ApiError::internal(format!(
            "{} is not group_items",
            command.name()
        )));
    };
    let index = board.index();
    let mut picked: Vec<ItemId> = Vec::new();
    for (given, id) in named(board, ids)? {
        let Some(item) = board.item(&id) else {
            return Err(ApiError::not_found(format!("no item {given}")));
        };
        if let Some(owner) = index.listed_by(&id).first() {
            let reference = match board.item(owner) {
                Some(BoardItem::Footprint(fp)) => crate::view::field_text(board, fp, "Reference"),
                _ => owner.to_string(),
            };
            return Err(ApiError::invalid(format!(
                "{given} belongs to the footprint {reference}, and a footprint's items can't be \
                 grouped apart from it; name the footprint"
            )));
        }
        if matches!(item, BoardItem::Target(_) | BoardItem::Constraint(_)) {
            return Err(ApiError::invalid(format!(
                "{given} is a {}, which can't be grouped",
                crate::view::kind_name(item)
            )));
        }
        let top = top_level_holder(board, &id);
        if !picked.contains(&top) {
            picked.push(top);
        }
    }
    if picked.len() < 2 {
        return Err(ApiError::invalid(
            "a group needs at least two items, and these name one (an item in a group stands \
             for its top-level group)",
        ));
    }
    let locked = picked.iter().any(|id| {
        board
            .item(id)
            .is_some_and(|item| is_locked(board, id, item, frame))
    });
    // `existingGroup->RemoveItem`, through `AddItem`.
    let mut left: Vec<(ItemId, BoardItem)> = Vec::new();
    for id in &picked {
        for parent in index.named_by_key(id) {
            let at = match left.iter().position(|(p, _)| p == parent) {
                Some(at) => at,
                None => match board.item(parent) {
                    Some(item @ (BoardItem::Group(_) | BoardItem::Generator(_))) => {
                        left.push((*parent, item.clone()));
                        left.len() - 1
                    }
                    _ => continue,
                },
            };
            match &mut left[at].1 {
                BoardItem::Group(g) => g.members.retain(|m| m != id),
                BoardItem::Generator(g) => g.members.retain(|m| m != id),
                _ => {}
            }
        }
    }
    let key = crate::edit::fresh_kiid()?;
    let group = lf_board::Group {
        uuid: Some(key),
        name: name.clone().unwrap_or_default(),
        locked,
        members: picked,
        ..lf_board::Group::default()
    };
    let mut changes: Vec<Change> = left
        .into_iter()
        .map(|(id, after)| Change {
            id,
            before: board.item(&id).cloned(),
            after: Some(after),
        })
        .collect();
    changes.push(Change {
        id: key,
        before: None,
        after: Some(BoardItem::Group(Box::new(group))),
    });
    Ok(StagedGroup {
        changes,
        group: key,
    })
}

/// The changes `ungroup` makes (`GROUP_TOOL::Ungroup`), staged off the board: each group is
/// removed and its members stay where they are, in no group; a group inside another leaves
/// it, and its members don't join the outer one. The tool takes the selection as it is and
/// checks no locks; a locked group is refused here unless `include_locked`, as ungrouping
/// deletes it and unlocks its members. A name that isn't a group, or a group inside a
/// footprint, is refused, where the tool skips it.
pub fn stage_ungroup(
    board: &Board,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<Vec<Change>, ApiError> {
    let Command::Ungroup {
        ids,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not ungroup",
            command.name()
        )));
    };
    if ids.is_empty() {
        return Err(ApiError::invalid("give the groups in ids"));
    }
    let mut groups: Vec<ItemId> = Vec::with_capacity(ids.len());
    for given in ids {
        let id = crate::dispatch::resolve_group(board, given)?;
        if let Some(owner) = board.index().listed_by(&id).first() {
            let reference = match board.item(owner) {
                Some(BoardItem::Footprint(fp)) => crate::view::field_text(board, fp, "Reference"),
                _ => owner.to_string(),
            };
            return Err(ApiError::invalid(format!(
                "{given} is a group inside the footprint {reference}, which the board editor \
                 doesn't ungroup"
            )));
        }
        // Ungrouping removes the group and unlocks what its lock held.
        if !include_locked.unwrap_or(false)
            && let Some(item) = board.item(&id)
            && is_locked(board, &id, item, frame)
        {
            return Err(locked_refusal(given, "it can't be ungrouped"));
        }
        if !groups.contains(&id) {
            groups.push(id);
        }
    }
    Commit::removal_changes(board, &groups)
        .map_err(|e| ApiError::internal(format!("the groups can't be removed: {e}")))
}

/// The changes `justify_text` makes (`EDIT_TOOL::JustifyText`), staged off the board. The
/// selection is the handler's: `FilterCollectorForHierarchy`, then the locked filter, which
/// refuses the call. Each text, field or text box takes the justification and keeps its
/// position (`SetHorizJustify`); anything else is left alone. An outline-font text loses its
/// render cache, as `ClearRenderCache` drops it.
pub fn stage_justify_text(
    board: &Board,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<Vec<Change>, ApiError> {
    let Command::JustifyText {
        ids,
        justify,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not justify_text",
            command.name()
        )));
    };
    let align = match justify.as_str() {
        "left" => HorizAlign::Left,
        "center" => HorizAlign::Center,
        "right" => HorizAlign::Right,
        other => {
            return Err(ApiError::invalid(format!(
                "justify {other:?}: it is \"left\", \"center\" or \"right\""
            )));
        }
    };
    let named = named(board, ids)?;
    let keys: Vec<ItemId> = named.iter().map(|(_, id)| *id).collect();
    let kept = lf_board::selection::selection(board, &keys);
    if !include_locked.unwrap_or(false) {
        // The locked filter runs on what the hierarchy filter kept.
        let kept_named: Vec<(String, ItemId)> = named
            .into_iter()
            .filter(|(_, id)| kept.contains(&lf_board::selection::selected_item(board, id)))
            .collect();
        // `FilterCollectorForLockedItems` asks `IsLocked()`, which a footprint's field answers
        // without its footprint.
        refuse_locked_by(
            board,
            &kept_named,
            frame,
            "it can't be justified",
            kicad_is_locked,
        )?;
    }
    let mut changes = Vec::new();
    for id in kept {
        let Some(before) = board.item(&id) else {
            continue;
        };
        let mut after = before.clone();
        let text = match &mut after {
            BoardItem::Text(t) => &mut t.text,
            BoardItem::Field(f) => &mut f.text.text,
            BoardItem::TextBox(tb) => &mut tb.text,
            _ => continue,
        };
        if text.attributes.h_align == align {
            continue;
        }
        text.attributes.h_align = align;
        text.render_cache = None;
        changes.push(Change {
            id,
            before: Some(before.clone()),
            after: Some(after),
        });
    }
    Ok(changes)
}
