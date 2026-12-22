// Ported from KiCad: pcbnew/tools/edit_tool.cpp (EDIT_TOOL::Rotate, Flip, Mirror: the point each turns the selection about, and the locked items `FilterCollectorForLockedItems` takes out of the selection), pcbnew/tools/edit_tool_move_fct.cpp (EDIT_TOOL::Move's translation of the selection), pcbnew/tools/edit_tool.cpp (EDIT_TOOL::MoveExact with the selection's reference point), pcbnew/tools/pcb_selection_tool.cpp (FilterCollectorForLockedItems, HasLockedDescendant, FilterCollectorForHierarchy) @ 717864d
// Deliberate differences: the edit tool drops locked items from the selection and goes on with the rest; here a locked item (one in a locked group too, or a pad or field of a locked footprint), or a group holding one, refuses the whole call unless it says `include_locked`, so an agent never turns half of what it named. The centre is snapped to the grid the call gives, not the editor's; without one it isn't snapped. `move_items_to` moves the selection so its centre (a lone item's position) lands on the point, where KiCad's Move Exactly dialog takes an offset. A flip snaps its centre when the call gives a grid, which KiCad's doesn't.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `move_items`, `move_items_to`, `rotate_items`, `flip_items` and `mirror_items`: the edit
//! tool's move, turn, flip and mirror of a selection, staged as changes for one commit.

use std::collections::HashSet;

use lf_board::selection::{flip_point, item_position, modification_point, rotation_point};
use lf_board::{Board, BoardItem, ItemId};
use lf_commit::Change;
use lf_geom::{Box2I, EdaAngle, FlipDirection, Vector2I};
use lf_inspect::{Inspector, ResolvedFrame, pad_by_ref};

use crate::command::{About, Command};
use crate::dispatch::{board_error, connection_error, coordinate, framed_point, resolve};
use crate::edit::{is_locked, locked_group_of, locked_refusal};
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
/// `FilterCollectorForLockedItems` drops it for `IsLocked() || HasLockedDescendant()`.
fn refuse_locked(
    board: &Board,
    named: &[(String, ItemId)],
    frame: &ResolvedFrame,
    what: &str,
) -> Result<(), ApiError> {
    for (given, id) in named {
        let Some(item) = board.item(id) else { continue };
        if let Some(group) = locked_group_of(board, id) {
            return Err(ApiError::invalid(format!(
                "{given} is in the locked group {}, so {what}; unlock the group first, or give \
                 include_locked: true",
                group_name(board, &group)
            )));
        }
        if is_locked(board, id, item, frame) {
            return Err(locked_refusal(given, what));
        }
        if let Some(inner) = locked_descendant(board, id, frame) {
            return Err(ApiError::invalid(format!(
                "{given} holds the locked item {inner}, so {what}; unlock it first, or give \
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
fn locked_descendant(board: &Board, id: &ItemId, frame: &ResolvedFrame) -> Option<ItemId> {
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
        if is_locked(board, &member, item, frame) {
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
        other => {
            return Err(ApiError::internal(format!(
                "{} is not a transform",
                other.name()
            )));
        }
    }
    Ok(staged)
}

/// `to - from` as a move along one axis, if it fits the coordinate range.
fn checked_delta(axis: &str, to: i32, from: i32) -> Result<i32, ApiError> {
    i32::try_from(i64::from(to) - i64::from(from)).map_err(|_| {
        ApiError::invalid(format!(
            "the move along {axis} is beyond the board's coordinate range"
        ))
    })
}
