// Ported from KiCad: pcbnew/widgets/pcb_properties_panel.cpp (PCB_PROPERTIES_PANEL::valueChanged: each selected item that has the property gets the value, as one commit), pcbnew/pad_utils.cpp (CheckPad as the pad dialog's OK runs it) @ 2608f6001b
// Deliberate differences: the panel sets one property at a time; `set_properties` sets several, each item's in its table's order, and checks each changed pad once after all of its properties are set, as the pad dialog does on OK. A net the board lacks is refused, or added with `create_nets`. Locked items are refused unless the call says otherwise; `Locked` itself can always be set.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `set_properties`: the changes that setting properties on items makes, staged on copies of
//! the items, for one commit.

use std::collections::{BTreeMap, HashSet};

use lf_board::{Board, BoardItem, ItemId};
use lf_commit::Change;
use lf_inspect::{ResolvedFrame, pad_by_ref};
use lf_props::{
    Linked, PropError, PropValue, PropertyDesc, check_pad, footprint_children, kind_name,
    parse_value, ported, table_of,
};
use serde_json::Value;

use crate::command::Command;
use crate::dispatch::{connection_error, resolve};
use crate::error::ApiError;
use crate::result::Skipped;

/// What a `set_properties` call would change.
#[derive(Debug, Default)]
pub struct Staged {
    /// The changed items, each from the board's state to its new one.
    pub changes: Vec<Change>,
    /// The nets the board lacks that the new states name, to be added by the commit.
    pub nets_added: Vec<String>,
    /// Each property an item doesn't have.
    pub skipped: Vec<Skipped>,
}

/// What a `set_properties` call asks for.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub ids: &'a [String],
    pub properties: &'a BTreeMap<String, Value>,
    pub create_nets: bool,
    pub include_locked: bool,
}

impl<'a> Request<'a> {
    /// The request of a `set_properties` command; `None` for any other command.
    pub fn of(command: &'a Command) -> Option<Request<'a>> {
        match command {
            Command::SetProperties {
                ids,
                properties,
                create_nets,
                include_locked,
            } => Some(Request {
                ids,
                properties,
                create_nets: create_nets.unwrap_or(false),
                include_locked: include_locked.unwrap_or(false),
            }),
            _ => None,
        }
    }
}

/// What setting one property needs besides the item: the board, the frame, the new states of
/// the items the call changed so far, and whether it may make nets.
struct Context<'a> {
    board: &'a mut Board,
    frame: &'a ResolvedFrame,
    work: Linked,
    create_nets: bool,
}

impl Context<'_> {
    /// Sets one property, adding the net it names when the call may make nets. Gives the net
    /// it added, if any.
    fn set(
        &mut self,
        id: &ItemId,
        item: &mut BoardItem,
        desc: &PropertyDesc,
        value: PropValue,
    ) -> Result<Option<String>, PropError> {
        let (board, frame, work) = (&mut *self.board, self.frame, &mut self.work);
        match desc.apply_linked(board, id, item, value.clone(), frame, work) {
            Err(PropError::UnknownNet(name))
                if self.create_nets && board.find_net(&name).is_none() =>
            {
                board.find_or_add_net(&name);
                desc.apply_linked(board, id, item, value, frame, work)?;
                Ok(Some(name))
            }
            result => result.map(|()| None),
        }
    }
}

/// The changes `set_properties` makes, staged on copies of the items: the board is left as it
/// was. Each item's properties are set in its table's order. A pad whose own properties changed
/// is then checked as the pad dialog checks it, and a footprint that moved, turned or changed
/// side takes its children with it.
pub fn stage_set_properties(
    board: &mut Board,
    request: Request,
    frame: &ResolvedFrame,
) -> Result<Staged, ApiError> {
    // A net made for the call goes on the board's list while it is staged, so the setters
    // find it, and comes off again: the commit adds it.
    let listed = board.nets.len();
    let staged = stage(board, request, frame);
    board.nets.truncate(listed);
    staged
}

fn stage(board: &mut Board, request: Request, frame: &ResolvedFrame) -> Result<Staged, ApiError> {
    let known: HashSet<&str> = ported().map(|d| d.name).collect();
    if let Some(name) = request
        .properties
        .keys()
        .find(|name| !known.contains(name.as_str()))
    {
        return Err(ApiError::invalid(format!(
            "no kind of item has a property named {name:?}; describe_properties lists them"
        )));
    }
    if request.ids.is_empty() {
        return Err(ApiError::invalid("give the items to set in ids"));
    }
    if request.properties.is_empty() {
        return Err(ApiError::invalid(
            "give the properties to set in properties",
        ));
    }
    let mut targets: Vec<(&str, ItemId)> = Vec::with_capacity(request.ids.len());
    for given in request.ids {
        let id = match pad_by_ref(board, given).map_err(|e| connection_error(&e))? {
            Some(pad) => pad,
            None => resolve(board, given)?,
        };
        if !targets.iter().any(|(_, t)| *t == id) {
            targets.push((given, id));
        }
    }

    let mut staged = Staged::default();
    // `work` holds the new state of every item the call changes so far, the item being set
    // aside.
    let mut cx = Context {
        board,
        frame,
        work: Linked::new(),
        create_nets: request.create_nets,
    };
    let mut matched = false;
    for (given, id) in targets {
        let Some(original) = cx.board.item(&id).cloned() else {
            return Err(ApiError::not_found(format!("no item {given}")));
        };
        let mut item = cx.work.remove(&id).unwrap_or_else(|| original.clone());
        // The item before its own properties are set: a footprint set earlier in the call may
        // have moved it already.
        let unset = item.clone();
        let table = table_of(&item);
        for name in request.properties.keys() {
            if !table.iter().any(|d| d.name == name) {
                staged.skipped.push(Skipped {
                    id: id.to_string(),
                    property: name.clone(),
                });
            }
        }
        let locked = is_locked(cx.board, &id, &original, frame);
        for desc in table {
            let Some(raw) = request.properties.get(desc.name) else {
                continue;
            };
            matched = true;
            let refused = |e: PropError| refusal(given, desc.name, &item, e);
            let value = parse_value(desc, raw).map_err(refused)?;
            let board = &*cx.board;
            let changing = (desc.available)(board, &id, &item)
                && value.display() != (desc.get)(board, &id, &item, frame).display();
            if changing && locked && !request.include_locked && desc.name != "Locked" {
                return Err(ApiError::invalid(format!(
                    "{given} is locked, so {} can't change; unlock it first, or give \
                     include_locked: true",
                    desc.name
                )));
            }
            cx.set(&id, &mut item, desc, value)
                .map_err(|e| refusal(given, desc.name, &item, e))?
                .into_iter()
                .for_each(|net| staged.nets_added.push(net));
        }
        // As the pad dialog checks the pad it edits: only a pad whose own properties changed.
        if item != unset && matches!(item, BoardItem::Pad(_)) {
            check_pad(cx.board, &id, &item)
                .map_err(|e| ApiError::invalid(format!("{given}: {e}")))?;
        }
        if let (BoardItem::Footprint(old), BoardItem::Footprint(new)) = (&original, &item)
            && (old.position() != new.position()
                || old.orientation() != new.orientation()
                || old.layer != new.layer)
        {
            footprint_children(cx.board, &id, &item, &mut cx.work)
                .map_err(|e| ApiError::invalid(format!("{given}: {e}")))?;
        }
        cx.work.insert(id, item);
    }
    if !matched {
        let names: Vec<&str> = request.properties.keys().map(String::as_str).collect();
        return Err(ApiError::invalid(format!(
            "none of the items has any of the properties {}",
            names.join(", ")
        )));
    }
    let board = &*cx.board;
    staged.changes = cx
        .work
        .into_iter()
        .filter_map(|(id, after)| {
            let before = board.item(&id)?.clone();
            (before != after).then_some(Change {
                id,
                before: Some(before),
                after: Some(after),
            })
        })
        .collect();
    Ok(staged)
}

/// A property that can't be set, as the error the call gives, naming the item and the
/// property.
fn refusal(given: &str, property: &str, item: &BoardItem, e: PropError) -> ApiError {
    ApiError::invalid(match e {
        PropError::NotShown => format!(
            "{given}: {property} isn't shown for this {} now, so it can't be set",
            kind_name(item)
        ),
        PropError::ReadOnly => format!("{given}: {property} is read-only"),
        PropError::BadValue(m) | PropError::Unsupported(m) => format!("{given}: {m}"),
        PropError::UnknownNet(name) => format!(
            "{given}: the board has no net named {name:?}; give create_nets: true to add it"
        ),
    })
}

/// Whether an item is locked, or belongs to a locked footprint.
fn is_locked(board: &Board, id: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> bool {
    let own = table_of(item)
        .iter()
        .find(|d| d.name == "Locked")
        .is_some_and(|d| (d.get)(board, id, item, frame) == PropValue::Bool(true));
    if own {
        return true;
    }
    if !matches!(item, BoardItem::Pad(_) | BoardItem::Field(_)) {
        return false;
    }
    board.index().listed_by(id).iter().any(|owner| {
        board
            .item(owner)
            .is_some_and(|o| matches!(o, BoardItem::Footprint(fp) if fp.locked))
    })
}
