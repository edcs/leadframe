// Ported from KiCad: pcbnew/tools/edit_tool.cpp (EDIT_TOOL::copyToClipboard: `FilterCollectorForHierarchy`, then `SaveSelection` with the selection's reference point), pcbnew/tools/pcb_control.cpp (PCB_CONTROL::Paste for the board editor, PCB_CONTROL::pruneItemLayers, PCB_CONTROL::placeBoardItems, discardClashingDrillMaps), pcbnew/board.cpp (BOARD::MapNets), pcbnew/tools/board_reannotate_tool.cpp (BOARD_REANNOTATE_TOOL::ReannotateDuplicates), common/refdes_utils.cpp (GetRefDesPrefix, GetRefDesNumber), pcbnew/board_item.cpp, pcbnew/footprint.h and pcbnew/pcb_track.h (FitsEnabledLayers) @ 97647cd
// Deliberate differences: the copy's origin is the selection's centre (a lone item's position, `EDIT_TOOL::updateModificationPoint` without a grid) or the point the call gives, where KiCad's Copy takes the item anchor nearest the cursor (`BestDragOrigin`); KiCad's API copies with the origin at (0, 0). The copies come in the board's order, where KiCad's come in pointer order, which is the same for a board read from a file. A footprint's pad, field or drawing can't be copied on its own (`unsupported`), where KiCad copies a pad in a footprint of its own and a field as a text. Paste puts the origin at the call's point, where KiCad's paste follows the cursor until a click; `references` defaults to `unique` where Ctrl+V, and Paste Special as it opens, keep them. An item on layers the board lacks is refused, where KiCad leaves it out with a warning, and an item partly on such layers keeps them. Text that isn't KiCad's clipboard is refused, where KiCad pastes it as a text item. A pasted dimension keeps its text as the clipboard has it, where `placeBoardItems` calls `UpdateUnits`, which in automatic units takes the editor's units: Leadframe has no editor units. `angle` and `flip` turn and then flip the pasted items about the point, as R and then F do while KiCad's paste follows the cursor, F for a lone item. A bare `(footprint ...)` has its nets matched by name, new ones added, and takes `clear_nets`, as a board's items do, where KiCad's footprint branch calls no `MapNets` and hides "Clear net assignments".
// SPDX-License-Identifier: GPL-3.0-or-later

//! `copy_items` and `paste`: KiCad's clipboard text, written from a selection and pasted.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use lf_board::selection::{modification_point, selection};
use lf_board::{Board, BoardChild, BoardItem, FontResolver, ItemId, ItemTransform, PcbLayerId};
use lf_commit::Change;
use lf_geom::{Box2I, EdaAngle, FlipDirection, Vector2I};
use lf_inspect::{Inspector, ResolvedFrame};
use lf_pcb_io::WriteError;
use lf_pcb_io::clipboard::{parse_clipboard, save_selection};

use crate::actions::{boxes, named};
use crate::command::Command;
use crate::dispatch::framed_point;
use crate::edit::{Entry, Placing, Source, move_new, stage_entries, turn_new};
use crate::error::ApiError;
use crate::view::field_text;

/// The reference `Paste Special`'s "Remove annotations" gives every pasted footprint.
const DEFAULT_REF: &str = "REF**";

/// The text `copy_items` gives: KiCad's clipboard text for the selection. The board is only
/// read.
pub fn copy_items(
    board: &Board,
    inspector: &Inspector,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<String, ApiError> {
    let Command::CopyItems { ids, x, y } = command else {
        return Err(ApiError::internal(format!(
            "{} is not copy_items",
            command.name()
        )));
    };
    if ids.is_empty() {
        return Err(ApiError::invalid("give the items to copy in ids"));
    }
    let named = named(board, ids)?;
    let keys: Vec<ItemId> = named.iter().map(|(_, id)| *id).collect();
    // `FilterCollectorForHierarchy`: a child named with its footprint, or a member with its
    // group, goes with it.
    let mut keys = selection(board, &keys);
    // A selection holds its items in pointer order (`SELECTION::Add`), which `SaveSelection`
    // copies them in: for a board read from a file, the file's order.
    let order: HashMap<ItemId, usize> = board
        .children
        .iter()
        .enumerate()
        .filter_map(|(at, child)| match child {
            BoardChild::Item(id) => Some((*id, at)),
            BoardChild::Raw(_) => None,
        })
        .collect();
    keys.sort_by_key(|k| order.get(k).copied().unwrap_or(usize::MAX));
    let index = board.index();
    for key in &keys {
        if let Some(owner) = index.listed_by(key).first() {
            let given = named
                .iter()
                .find(|(_, id)| id == key)
                .map_or_else(|| key.to_string(), |(g, _)| g.clone());
            let reference = match board.item(owner) {
                Some(BoardItem::Footprint(fp)) => field_text(board, fp, "Reference"),
                _ => owner.to_string(),
            };
            return Err(ApiError::unsupported(format!(
                "{given} belongs to the footprint {reference}, and copying a footprint's pad, \
                 field or drawing on its own isn't ported; copy the footprint"
            )));
        }
    }
    let origin = match (x, y) {
        (Some(x), Some(y)) => framed_point(frame, *x, *y)?,
        (None, None) => {
            let boxes = boxes(board, inspector);
            let boxes: &dyn Fn(&ItemId) -> Option<Box2I> = &boxes;
            modification_point(board, &keys, None, boxes)
        }
        _ => {
            return Err(ApiError::invalid(
                "give both x and y for the copy's origin, or neither",
            ));
        }
    };
    save_selection(board, &keys, origin).map_err(|e| match e {
        WriteError::NotTopLevel(_) => ApiError::unsupported(e.to_string()),
        WriteError::Unmovable(_) => ApiError::invalid(e.to_string()),
        _ => ApiError::internal(format!("the copy can't be written: {e}")),
    })
}

/// What a `paste` adds.
#[derive(Debug, Default)]
pub struct StagedPaste {
    /// Every new item, what each owns included, from absent to its state.
    pub changes: Vec<Change>,
    /// The nets the clipboard names that the board lacks, to be added by the commit.
    pub nets_added: Vec<String>,
    /// The key of each pasted item not in a pasted group, in the clipboard's order.
    pub added: Vec<ItemId>,
}

/// `PASTE_MODE`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PasteMode {
    Unique,
    Keep,
    Remove,
}

/// The items `paste` adds, staged off the board: the board is left as it was.
pub fn stage_paste(
    board: &mut Board,
    command: &Command,
    frame: &ResolvedFrame,
    fonts: Option<&dyn FontResolver>,
) -> Result<StagedPaste, ApiError> {
    // As for `add_items`: a net made for the call is on the board's list while it is staged,
    // and comes off again. The commit adds it.
    let listed = board.nets.len();
    let staged = stage(board, command, frame, fonts);
    board.nets.truncate(listed);
    staged
}

fn stage(
    board: &mut Board,
    command: &Command,
    frame: &ResolvedFrame,
    fonts: Option<&dyn FontResolver>,
) -> Result<StagedPaste, ApiError> {
    let Command::Paste {
        text,
        x,
        y,
        references,
        clear_nets,
        angle,
        flip,
    } = command
    else {
        return Err(ApiError::internal(format!(
            "{} is not paste",
            command.name()
        )));
    };
    let mode = match references.as_deref() {
        None | Some("unique") => PasteMode::Unique,
        Some("keep") => PasteMode::Keep,
        Some("remove") => PasteMode::Remove,
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "references is {other:?}; it is \"unique\", \"keep\" or \"remove\""
            )));
        }
    };
    let to = framed_point(frame, *x, *y)?;
    let mut clip = parse_clipboard(text).map_err(|e| {
        ApiError::invalid(format!(
            "the text isn't KiCad's clipboard text, `(kicad_pcb ...)` or `(footprint ...)`: {e}"
        ))
    })?;

    refuse_missing_layers(board, &clip)?;
    if clear_nets.unwrap_or(false) {
        // Paste Special's "Clear nets": every connected item takes the orphaned net.
        let keys: Vec<ItemId> = clip.items().map(|(k, _)| *k).collect();
        for key in keys {
            clip.edit_item(&key, clear_net);
        }
    }
    // `BOARD::MapNets` happens as the items are read against the board: a net is matched by
    // name, and one the board lacks is added.

    let mut entries: Vec<Entry<'static>> = Vec::with_capacity(clip.children.len());
    for child in &clip.children {
        let node = match child {
            BoardChild::Item(id) => {
                let text = lf_pcb_io::item_to_sexpr_in(&clip, id)
                    .map_err(|e| ApiError::internal(format!("a pasted item: {e}")))?;
                // An item KiCad writes nothing for, such as an empty group, isn't pasted.
                if text.is_empty() {
                    continue;
                }
                lf_sexpr::parse(&text)
                    .map_err(|e| ApiError::internal(format!("a pasted item: {e}")))?
            }
            BoardChild::Raw(node) => node.clone(),
        };
        entries.push(Entry {
            given: format!("the clipboard's item {}", entries.len()),
            source: Source::Text(node),
            board_zone_names_only: false,
        });
    }
    if entries.is_empty() {
        return Err(ApiError::invalid("the clipboard text holds no items"));
    }
    let how = Placing {
        create_nets: true,
        keep_paths: false,
        fonts,
        check_text: true,
    };
    let staged = stage_entries(board, entries, how, None, frame)?;
    let mut changes = staged.changes;

    // Before the turns: a tie between duplicates goes by position, and KiCad reannotates where
    // the items are before they move.
    match mode {
        PasteMode::Remove => {
            for fp in pasted_footprints(&changes) {
                set_reference(&mut changes, &fp, DEFAULT_REF);
            }
        }
        PasteMode::Unique => reannotate_duplicates(board, &mut changes),
        PasteMode::Keep => {}
    }

    // The interactive move's Rotate and Flip, made while the copy's origin is still (0, 0).
    // Before the drill maps are compared, as a flip moves one to another layer.
    let centre = Vector2I::default();
    let mut turns = Vec::new();
    if let Some(degrees) = angle {
        if !degrees.is_finite() {
            return Err(ApiError::invalid("angle must be a finite number"));
        }
        let angle = EdaAngle::from_degrees(*degrees);
        turns.push(ItemTransform::Rotate { centre, angle });
    }
    if flip.unwrap_or(false) {
        let direction = FlipDirection::LeftRight;
        turns.push(ItemTransform::Flip { centre, direction });
    }
    turn_new(board, &mut changes, &turns)?;

    if discard_clashing_drill_maps(board, &mut changes) {
        // KiCad reverts the paste: nothing changes.
        return Ok(StagedPaste::default());
    }

    // The interactive move: the copy's origin, (0, 0) in the clipboard, goes to the point.
    move_new(board, &mut changes, to)?;

    // `itemsToSel`: the items not held by a pasted group.
    let held: HashSet<ItemId> = changes
        .iter()
        .filter_map(|c| c.after.as_ref())
        .flat_map(Board::member_uuids)
        .collect();
    let kept: HashSet<ItemId> = changes.iter().map(|c| c.id).collect();
    let added = staged
        .added
        .into_iter()
        .filter(|id| kept.contains(id) && !held.contains(id))
        .collect();
    Ok(StagedPaste {
        changes,
        nets_added: staged.nets_added,
        added,
    })
}

/// `discardClashingDrillMaps`: a layer holds one drill map, so a pasted map on a layer that
/// has one, on the board or earlier in the paste, is dropped, and so is a pasted group it
/// leaves empty, and the group that held that one. True when maps were dropped and nothing is
/// left to add, where KiCad reverts the paste.
fn discard_clashing_drill_maps(board: &Board, changes: &mut Vec<Change>) -> bool {
    let mut layers: HashSet<PcbLayerId> = board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::DrillMap(map) => Some(map.layer),
            _ => None,
        })
        .collect();
    let mut clashing: Vec<ItemId> = Vec::new();
    for change in changes.iter() {
        if let (None, Some(BoardItem::DrillMap(map))) = (&change.before, &change.after)
            && !layers.insert(map.layer)
        {
            clashing.push(change.id);
        }
    }
    if clashing.is_empty() {
        return false;
    }
    for map in clashing {
        let mut gone = map;
        loop {
            changes.retain(|c| c.id != gone);
            // The pasted group or generator that held it lets it go.
            let parent = changes.iter_mut().find(|c| {
                c.before.is_none()
                    && match &c.after {
                        Some(BoardItem::Group(g)) => g.members.contains(&gone),
                        Some(BoardItem::Generator(g)) => g.members.contains(&gone),
                        _ => false,
                    }
            });
            let Some(parent) = parent else { break };
            let emptied = match &mut parent.after {
                Some(BoardItem::Group(g)) => {
                    g.members.retain(|m| *m != gone);
                    g.members.is_empty()
                }
                Some(BoardItem::Generator(g)) => {
                    g.members.retain(|m| *m != gone);
                    false
                }
                _ => false,
            };
            // `Nested empty groups are saved as dangling member references`.
            if !emptied {
                break;
            }
            gone = parent.id;
        }
    }
    !changes
        .iter()
        .any(|c| c.before.is_none() && c.after.is_some())
}

/// `pruneItemLayers` as a refusal: an item that doesn't fit the board's layers
/// (`FitsEnabledLayers`) can't be pasted. A footprint fits on either outer copper layer, a
/// group always, a via when both its end layers are enabled, anything else when one of its
/// layers is.
fn refuse_missing_layers(board: &Board, clip: &Board) -> Result<(), ApiError> {
    let enabled = |layer: PcbLayerId| board.layers.is_enabled(layer);
    for child in &clip.children {
        let BoardChild::Item(id) = child else {
            continue;
        };
        let Some(item) = clip.item(id) else { continue };
        let fits = match item {
            BoardItem::Footprint(fp) => {
                fp.layer == PcbLayerId::F_CU || fp.layer == PcbLayerId::B_CU
            }
            BoardItem::Group(_) | BoardItem::Generator(_) | BoardItem::Constraint(_) => true,
            BoardItem::Via(via) => {
                let (start, end) = (via.padstack.drill.start, via.padstack.drill.end);
                Board::layer_seq(clip.item_layer_set(id))
                    .into_iter()
                    .any(enabled)
                    && enabled(start)
                    && enabled(end)
            }
            _ => Board::layer_seq(clip.item_layer_set(id))
                .into_iter()
                .any(enabled),
        };
        if !fits {
            let layers: Vec<String> = Board::layer_seq(clip.item_layer_set(id))
                .into_iter()
                .map(|l| l.standard_name())
                .collect();
            return Err(ApiError::invalid(format!(
                "a pasted {} is on {}, which the board doesn't have; KiCad leaves such items out",
                crate::view::kind_name(item),
                if layers.is_empty() {
                    "no layer".to_string()
                } else {
                    layers.join(", ")
                }
            )));
        }
    }
    Ok(())
}

/// `SetNet( NETINFO_LIST::OrphanedItem() )` for a connected item.
pub(crate) fn clear_net(item: &mut BoardItem) {
    match item {
        BoardItem::Track(t) => t.net = None,
        BoardItem::Arc(a) => a.track.net = None,
        BoardItem::Via(v) => v.net = None,
        BoardItem::Pad(p) => p.net = None,
        BoardItem::Zone(z) => z.net = None,
        BoardItem::Shape(s) => s.net = None,
        _ => {}
    }
}

/// The new footprints among the changes.
fn pasted_footprints(changes: &[Change]) -> Vec<ItemId> {
    changes
        .iter()
        .filter(|c| c.before.is_none() && matches!(c.after, Some(BoardItem::Footprint(_))))
        .map(|c| c.id)
        .collect()
}

/// The Reference field of the new footprint `fp`, by its place among the changes.
fn reference_at(changes: &[Change], at: &HashMap<ItemId, usize>, fp: &ItemId) -> Option<usize> {
    let Some(BoardItem::Footprint(footprint)) = at.get(fp).and_then(|&i| changes[i].after.as_ref())
    else {
        return None;
    };
    footprint.fields.iter().find_map(|f| {
        let i = *at.get(f)?;
        match &changes[i].after {
            Some(BoardItem::Field(field)) if field.name() == "Reference" => Some(i),
            _ => None,
        }
    })
}

fn set_reference(changes: &mut [Change], fp: &ItemId, reference: &str) {
    let at: HashMap<ItemId, usize> = changes.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    if let Some(i) = reference_at(changes, &at, fp)
        && let Some(BoardItem::Field(field)) = &mut changes[i].after
    {
        // `SetReference` through `SetText`, which clears the render cache.
        field.text.text.text = reference.to_string();
        field.text.text.render_cache = None;
    }
}

/// `BOARD_REANNOTATE_TOOL::ReannotateDuplicates` for the pasted footprints: in order of
/// reference (`StrNumCmp`, ignoring case), then bottom to top and left to right, each whose
/// reference another footprint has takes the next number after its own that none has.
fn reannotate_duplicates(board: &Board, changes: &mut [Change]) {
    let at: HashMap<ItemId, usize> = changes.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    // The designators on the board, each with the footprints that have it.
    let mut used: HashMap<String, Vec<ItemId>> = HashMap::new();
    for (id, fp) in board.footprints() {
        used.entry(field_text(board, fp, "Reference"))
            .or_default()
            .push(*id);
    }
    let reference = |changes: &[Change], i: usize| match &changes[i].after {
        Some(BoardItem::Field(f)) => f.text.text.text.clone(),
        _ => String::new(),
    };
    let position = |changes: &[Change], fp: &ItemId| match at.get(fp).map(|&i| &changes[i].after) {
        Some(Some(BoardItem::Footprint(f))) => f.position(),
        _ => Vector2I::default(),
    };
    let mut pasted: Vec<(ItemId, usize, String, Vector2I)> = pasted_footprints(changes)
        .into_iter()
        .filter_map(|fp| {
            let field = reference_at(changes, &at, &fp)?;
            Some((fp, field, reference(changes, field), position(changes, &fp)))
        })
        .collect();
    pasted.sort_by(|a, b| {
        str_num_cmp_no_case(&a.2, &b.2).then_with(|| {
            if a.3.y == b.3.y {
                if a.3.x == b.3.x {
                    a.0.cmp(&b.0)
                } else {
                    a.3.x.cmp(&b.3.x)
                }
            } else {
                b.3.y.cmp(&a.3.y)
            }
        })
    });
    for (fp, field, mut current, _) in pasted {
        let stem = ref_des_prefix(&current).to_string();
        let mut value = ref_des_number(&current);
        let mut duplicate = false;
        while let Some(holders) = used.get(&current) {
            if holders.iter().any(|h| *h != fp) {
                duplicate = true;
            }
            if !duplicate {
                break;
            }
            value = if value < 0 { 1 } else { value + 1 };
            current = format!("{stem}{value}");
        }
        if duplicate {
            used.entry(current.clone()).or_default().push(fp);
            if let Some(BoardItem::Field(f)) = &mut changes[field].after {
                f.text.text.text = current;
                f.text.text.render_cache = None;
            }
        }
    }
}

/// `StrNumCmp` with `CMP_T::IGNORE_CASE`.
pub(crate) fn str_num_cmp_no_case(a: &str, b: &str) -> Ordering {
    lf_pcb_io::str_num_cmp(&a.to_uppercase(), &b.to_uppercase())
}

/// `UTIL::GetRefDesPrefix`: the reference without its trailing digits and question marks.
fn ref_des_prefix(reference: &str) -> &str {
    reference.trim_end_matches(|c: char| c == '?' || c.is_ascii_digit())
}

/// `UTIL::GetRefDesNumber`: the number from the first digit to the end, or -1 when there is
/// none or the rest isn't all digits.
fn ref_des_number(reference: &str) -> i32 {
    let Some(first) = reference.find(|c: char| c.is_ascii_digit()) else {
        return -1;
    };
    reference[first..].parse::<i64>().map_or(-1, |n| n as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ref_des_parts() {
        assert_eq!(ref_des_prefix("R12"), "R");
        assert_eq!(ref_des_prefix("U?"), "U");
        assert_eq!(ref_des_prefix("REF**"), "REF**");
        assert_eq!(ref_des_number("R12"), 12);
        assert_eq!(ref_des_number("R"), -1);
        assert_eq!(ref_des_number("R1A"), -1);
    }
}
