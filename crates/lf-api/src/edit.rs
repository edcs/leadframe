// Ported from KiCad: pcbnew/widgets/pcb_properties_panel.cpp (PCB_PROPERTIES_PANEL::valueChanged: each selected item that has the property gets the value, as one commit), pcbnew/pad_utils.cpp (CheckPad as the pad dialog's OK runs it), pcbnew/tools/pcb_control.cpp (PCB_CONTROL::placeBoardItems: pasted items get new UUIDs and references to them follow, a pasted footprint loses its path, and a pasted zone's name is unique among the board's and the batch's), pcbnew/tools/drawing_tool.cpp (DRAWING_TOOL::Reset, DrawLine, PlaceText, PlaceVia's VIA_PLACER::CreateItem), pcbnew/router/pns_kicad_iface.cpp (PNS_KICAD_IFACE_BASE::ImportSizes), pcbnew/board_design_settings.cpp (GetCurrentTrackWidth, GetCurrentViaSize, GetCurrentViaDrill, the `defaults` parameters), common/netclass.cpp (the default net class's values), pcbnew/api/api_handler_board.cpp (API_HANDLER_BOARD::deleteItemsInternal: mandatory fields are immutable, a generator goes through its own Remove), pcbnew/tools/edit_tool.cpp (EDIT_TOOL::DeleteItems: a field is hidden), pcbnew/footprint.cpp (FOOTPRINT::UpdateFields: `remove_fields`), pcbnew/dialogs/dialog_footprint_properties.cpp (OnDeleteField: its refusal), pcbnew/pcb_field.cpp (PCB_FIELD::IsMandatory), pcbnew/board_commit.cpp (BOARD_COMMIT::Push, CHT_REMOVE: an item leaves its parent group, a footprint's child leaves its footprint), pcbnew/generators/pcb_via_stack.cpp and pcb_via_stitch.cpp (Remove takes the members with it), pcbnew/generators/pcb_tuning_pattern.cpp (Remove reroutes to the baseline), pcbnew/board_item.cpp (BOARD_ITEM::IsLocked: an item in a locked group is locked), pcbnew/footprint.cpp (FOOTPRINT::GetDynamicProperties: a footprint's user fields are its properties), pcbnew/dialogs/dialog_footprint_properties.cpp (OnAddField: a new field's settings; TransferDataFromWindow: the next field id and the name check; OnGridCellChanging: a name already in use), common/template_fieldnames.cpp (FieldNamesAreDuplicates), common/validators.cpp (FIELD_VALIDATOR), pcbnew/pcb_fields_grid_table.cpp (SetValue trims a name), common/widgets/properties_panel.cpp (a dynamic property yields to one of its name), common/gr_text.cpp (ClampTextPenSize) @ 97647cd
// Deliberate differences: the panel sets one property at a time; `set_properties` sets several, each item's in its table's order, and checks each changed pad once after all of its properties are set, as the pad dialog does on OK. A net the board lacks is refused, or added with `create_nets`. Locked items are refused unless the call says otherwise; `Locked` itself can always be set. `add_items` takes pasted text item by item, not as one clipboard: a group or generator member that none of the call's items has is dropped, as `resolveGroups` drops one the clipboard lacks, but a group, tuning pattern or via stack left with none is refused (KiCad pastes a ghost that its save drops; a via stitch is added empty, as KiCad saves it), and a constraint member none has is refused, as a commit can't give a constraint a member that names nothing. Each item's UUIDs are renamed on their own, so the same text twice is two items; a member naming a UUID that two of the call's items define is refused, as it can't say which. An item made by kind takes the layer it is given, or F.Cu for copper and F.SilkS for graphics, where the tools take the active layer; the current track width and via size are the default net class's, as with no size picked in the toolbar. A via given a net takes its net class's size, as the router places a via, where the Place Via tool would give a through via the current size. A text without printable characters is refused, as the text tool drops it. Outline-font text without its render cache is laid out by the commit (`crate::text_layout`), and is `unsupported` where the server has no font for it; a table cell in an outline font without its cache is `unsupported`, as table cells aren't laid out again. `delete_items` follows the API's `DeleteItems`, not the delete tool, so a group goes without its members. A field is hidden, as KiCad's delete does on the board (`EDIT_TOOL::DeleteItems`), not removed, unless `remove_fields` asks, which the API's `DeleteItems` has no way to; only the footprint properties dialog removes one in KiCad. A tuning pattern is `unsupported`, as its removal needs the router. `add_items` refuses a mandatory field's name in any case, whether or not the footprint has the field, and `ki_fp_filters`, which the reader drops; a thickness the dialog would clamp is refused; a `${REF:FIELD}` cross reference is kept as sent, where the dialog rewrites it to the footprint's id. A name that is a property of any item `set_properties` names keeps that meaning, and footprints' user fields of that name are skipped, where KiCad's panel shows no row for such a selection.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `set_properties`, `add_items` and `delete_items`: the changes that setting properties on
//! items, adding items or deleting them makes, staged on copies of the items, for one commit.

use std::collections::{BTreeMap, HashMap, HashSet};

use lf_board::effective_shape::board_net_settings;
use lf_board::footprint_defaults::ItemStyles;
use lf_board::net_settings::CompiledNetSettings;
use lf_board::outline_text::{needs_layout, text_of};
use lf_board::padstack::is_back_layer;
use lf_board::{
    Arc, Board, BoardChild, BoardItem, EdaText, Field, FieldId, FontResolver, Footprint,
    GeneratorKind, HorizAlign, ItemId, ItemTransform, Kiid, LAYER_CLASS_COUNT, LayerClass,
    NetClass, PcbLayerId, ProjectSettings, Shape, Text, Track, VertAlign, Via, ViaType,
};
use lf_commit::{Change, Commit};
use lf_geom::{Vector2I, iu_to_mm, ki_round, mm_to_iu};
use lf_inspect::{ResolvedFrame, pad_by_ref};
use lf_pcb_io::{ReadError, fill_footprint_embedded_data, item_from_node_in};
use lf_props::{
    Linked, PropError, PropValue, PropertyDesc, check_pad, footprint_children, kind_name,
    parse_value, ported, set_user_field, table_of, user_field_text, user_fields,
};
use lf_sexpr::Node;
use serde_json::Value;

use crate::command::{Command, NewItem};
use crate::dispatch::{board_error, connection_error, resolve};
use crate::error::ApiError;
use crate::result::Skipped;
use crate::text_layout::layout_refusal;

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

    // Every name is a ported property's, or a user field of one of the footprints named.
    let known: HashSet<&str> = ported().map(|d| d.name).collect();
    let users: HashSet<String> = targets
        .iter()
        .filter_map(|(_, id)| board.item(id))
        .flat_map(|item| user_fields(board, item))
        .map(|(name, _)| name)
        .collect();
    if let Some(name) = request
        .properties
        .keys()
        .find(|name| !known.contains(name.as_str()) && !users.contains(name.as_str()))
    {
        return Err(ApiError::invalid(format!(
            "no kind of item has a property named {name:?}; describe_properties lists them"
        )));
    }

    // A name that is a property of any target keeps that meaning for the whole call, so a
    // footprint's user field of the same name is skipped.
    let properties: HashSet<&str> = targets
        .iter()
        .filter_map(|(_, id)| board.item(id))
        .flat_map(|item| table_of(item).iter().map(|d| d.name))
        .collect();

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
        let mut users = user_fields(cx.board, &item);
        users.retain(|(name, _)| !properties.contains(name.as_str()));
        for name in request.properties.keys() {
            if !table.iter().any(|d| d.name == name) && !users.iter().any(|(n, _)| n == name) {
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
            // The trial run of the setter only matters for a locked item, so skip it otherwise.
            if locked
                && !request.include_locked
                && desc.name != "Locked"
                && (desc.available)(board, &id, &item)
                && changes(desc, board, &id, &item, &value, frame, &cx.work)
            {
                return Err(locked_refusal(
                    given,
                    &format!("{} can't change", desc.name),
                ));
            }
            cx.set(&id, &mut item, desc, value)
                .map_err(|e| refusal(given, desc.name, &item, e))?
                .into_iter()
                .for_each(|net| staged.nets_added.push(net));
        }
        for (name, field) in &users {
            let Some(raw) = request.properties.get(name) else {
                continue;
            };
            matched = true;
            let Value::String(text) = raw else {
                return Err(ApiError::invalid(format!("{given}: {name} takes text")));
            };
            if *text == user_field_text(cx.board, field, &cx.work) {
                continue;
            }
            if locked && !request.include_locked {
                return Err(locked_refusal(given, &format!("{name} can't change")));
            }
            set_user_field(cx.board, &item, name, text, &mut cx.work)
                .map_err(|e| refusal(given, name, &item, e))?;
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
    // Footprints whose place changed: their children's caches were dropped for the new place.
    let moved: HashSet<ItemId> = cx
        .work
        .iter()
        .filter(|(id, after)| match (board.item(id), after) {
            (Some(BoardItem::Footprint(old)), BoardItem::Footprint(new)) => {
                old.transform != new.transform || old.layer != new.layer
            }
            _ => false,
        })
        .map(|(id, _)| *id)
        .collect();
    staged.changes = cx
        .work
        .into_iter()
        .filter_map(|(id, mut after)| {
            let before = board.item(&id)?.clone();
            // A setter given the value the text has clears its cache all the same; nothing
            // changed, so the glyphs stay.
            let in_moved = board
                .index()
                .listed_by(&id)
                .iter()
                .any(|o| moved.contains(o));
            if !in_moved {
                keep_unchanged_cache(&before, &mut after);
            }
            (before != after).then_some(Change {
                id,
                before: Some(before),
                after: Some(after),
            })
        })
        .collect();
    Ok(staged)
}

/// Whether setting `value` would change anything: the setter runs on a copy of the item (the
/// footprint alone, its children are other items) and the copy is compared with the item, so a
/// change of any size counts. A setter that refuses the value counts as a change; setting it
/// for real gives the refusal. A property that changes other items too is tried on a copy of
/// the items changed so far, as it reads them first.
fn changes(
    desc: &PropertyDesc,
    board: &Board,
    id: &ItemId,
    item: &BoardItem,
    value: &PropValue,
    frame: &ResolvedFrame,
    work: &Linked,
) -> bool {
    let mut trial = item.clone();
    let mut linked = if desc.is_linked() {
        work.clone()
    } else {
        Linked::new()
    };
    match desc.apply_linked(board, id, &mut trial, value.clone(), frame, &mut linked) {
        Ok(()) => trial != *item || (desc.is_linked() && linked != *work),
        Err(_) => true,
    }
}

/// A property that can't be set, as the error the call gives, naming the item and the
/// property.
fn refusal(given: &str, property: &str, item: &BoardItem, e: PropError) -> ApiError {
    match e {
        PropError::NotShown => ApiError::invalid(format!(
            "{given}: {property} isn't shown for this {} now, so it can't be set",
            kind_name(item)
        )),
        PropError::ReadOnly => ApiError::invalid(format!("{given}: {property} is read-only")),
        PropError::BadValue(m) => ApiError::invalid(format!("{given}: {m}")),
        PropError::Unsupported(m) => ApiError::unsupported(format!("{given}: {m}")),
        PropError::UnknownNet(name) => ApiError::invalid(format!(
            "{given}: the board has no net named {name:?}; give create_nets: true to add it"
        )),
    }
}

/// The refusal of an edit to a locked item: `what` says what can't be done.
pub(crate) fn locked_refusal(given: &str, what: &str) -> ApiError {
    ApiError::invalid(format!(
        "{given} is locked, so {what}; unlock it first, or give include_locked: true"
    ))
}

/// `IsLocked()` as KiCad answers it: an item's own lock, or a locked group's or generator's at
/// any depth (`BOARD_ITEM::IsLocked` asks its parent group, which asks its own), and for a pad
/// also its footprint's (`PAD::IsLocked`). A footprint's field, text or drawing doesn't ask its
/// footprint. Every command that checks locks uses this one rule.
pub(crate) fn is_locked(
    board: &Board,
    id: &ItemId,
    item: &BoardItem,
    frame: &ResolvedFrame,
) -> bool {
    let own = table_of(item)
        .iter()
        .find(|d| d.name == "Locked")
        .is_some_and(|d| (d.get)(board, id, item, frame) == PropValue::Bool(true));
    if own || locked_group_of(board, id).is_some() {
        return true;
    }
    if !matches!(item, BoardItem::Pad(_)) {
        return false;
    }
    board.index().listed_by(id).iter().any(|owner| {
        board
            .item(owner)
            .is_some_and(|o| matches!(o, BoardItem::Footprint(fp) if fp.locked))
            || locked_group_of(board, owner).is_some()
    })
}

/// The nearest locked group or generator holding the item, through nested groups.
pub(crate) fn locked_group_of(board: &Board, id: &ItemId) -> Option<ItemId> {
    let index = board.index();
    let mut seen = HashSet::new();
    let mut stack: Vec<ItemId> = index.named_by_key(id).to_vec();
    while let Some(parent) = stack.pop() {
        if !seen.insert(parent) {
            continue;
        }
        let locked = match board.item(&parent) {
            Some(BoardItem::Group(g)) => g.locked,
            Some(BoardItem::Generator(g)) => g.locked,
            _ => continue,
        };
        if locked {
            return Some(parent);
        }
        stack.extend(index.named_by_key(&parent));
    }
    None
}

/// What a `delete_items` call asks for.
#[derive(Debug, Clone, Copy)]
pub struct DeleteRequest<'a> {
    pub ids: &'a [String],
    pub include_locked: bool,
    /// Take user fields off their footprints rather than hide them.
    pub remove_fields: bool,
}

impl<'a> DeleteRequest<'a> {
    /// The request of a `delete_items` command; `None` for any other command.
    pub fn of(command: &'a Command) -> Option<DeleteRequest<'a>> {
        match command {
            Command::DeleteItems {
                ids,
                include_locked,
                remove_fields,
            } => Some(DeleteRequest {
                ids,
                include_locked: include_locked.unwrap_or(false),
                remove_fields: remove_fields.unwrap_or(false),
            }),
            _ => None,
        }
    }
}

/// The changes `delete_items` makes, staged off the board: the board is left as it was.
///
/// As `deleteItemsInternal` with `BOARD_COMMIT::Push`: each item goes with what it owns, and
/// leaves the groups and generators that list it (`parentGroup->RemoveItem`). A group stays
/// even when emptied, and so does a generator unless it `RequiresMembers` (a tuning pattern or
/// a microvia stack), which goes with its last member. A constraint naming it is left as it is, its member dangling. A pad or another
/// child of a footprint leaves its footprint, which is a change to the footprint
/// (`parentFP->Remove`). A field is hidden instead, as `EDIT_TOOL::DeleteItems` calls
/// `SetVisible( false )` on a `PCB_FIELD_T`, and so does `CHT_REMOVE`; one hidden already is
/// no change. With `remove_fields` a user field leaves its footprint, as the footprint
/// properties dialog's OK takes it off (`FOOTPRINT::UpdateFields`), and a mandatory one gets
/// that dialog's message. A footprint's mandatory fields (`PCB_FIELD::IsMandatory`: Reference,
/// Value, Datasheet and Description) are refused, as the API answers `IDS_IMMUTABLE`. A via
/// stack or via stitching area goes with its vias, as its `Remove` takes them; a tuning
/// pattern's `Remove` puts its tracks back on the baseline through the router, so it is
/// refused as unsupported. A net that loses its last item stays on the board.
pub fn stage_delete_items(
    board: &Board,
    request: DeleteRequest,
    frame: &ResolvedFrame,
) -> Result<Vec<Change>, ApiError> {
    if request.ids.is_empty() {
        return Err(ApiError::invalid("give the items to delete in ids"));
    }
    let mut named: Vec<(&str, ItemId)> = Vec::with_capacity(request.ids.len());
    for given in request.ids {
        let id = match pad_by_ref(board, given).map_err(|e| connection_error(&e))? {
            Some(pad) => pad,
            None => resolve(board, given)?,
        };
        if board.item(&id).is_none() {
            return Err(ApiError::not_found(format!("no item {given}")));
        }
        named.push((given, id));
    }
    let index = board.index();
    let asked: HashSet<ItemId> = named.iter().map(|(_, id)| *id).collect();
    let mut targets: Vec<ItemId> = Vec::with_capacity(named.len());
    let mut seen: HashSet<ItemId> = HashSet::new();
    for (given, id) in named {
        let Some(item) = board.item(&id) else {
            return Err(ApiError::not_found(format!("no item {given}")));
        };
        // A mandatory field named with its own footprint goes with the footprint, as KiCad
        // deletes the footprint.
        let owner_goes = index
            .listed_by(&id)
            .first()
            .is_some_and(|owner| asked.contains(owner));
        match item {
            BoardItem::Field(field)
                if field.is_mandatory() && !owner_goes && request.remove_fields =>
            {
                return Err(ApiError::invalid(format!(
                    "{given} is the footprint's {} field. {}",
                    field.name(),
                    mandatory_count(board, &id)
                )));
            }
            BoardItem::Field(field) if field.is_mandatory() && !owner_goes => {
                return Err(ApiError::invalid(format!(
                    "{given} is the footprint's {} field, which every footprint keeps, so it \
                     can't be deleted",
                    field.name()
                )));
            }
            BoardItem::Generator(g) if g.kind == GeneratorKind::TuningPattern => {
                return Err(ApiError::unsupported(format!(
                    "{given} is a tuning pattern, whose removal puts its tracks back on their \
                     baseline through the router, which isn't ported yet"
                )));
            }
            _ => {}
        }
        if !request.include_locked && is_locked(board, &id, item, frame) {
            return Err(locked_refusal(given, "it can't be deleted"));
        }
        if seen.insert(id) {
            targets.push(id);
        }
    }
    // `PCB_VIA_STACK::Remove` and `PCB_VIA_STITCH::Remove` take their vias with them.
    for at in 0..targets.len() {
        if let Some(BoardItem::Generator(g)) = board.item(&targets[at])
            && matches!(g.kind, GeneratorKind::ViaStack | GeneratorKind::ViaStitch)
        {
            for member in &g.members {
                if board.item(member).is_some() && seen.insert(*member) {
                    targets.push(*member);
                }
            }
        }
    }
    // A footprint's child leaves its footprint, unless the footprint goes too, taking it. A
    // field is hidden instead, unless the call removes fields.
    let hides =
        |id: &ItemId| !request.remove_fields && matches!(board.item(id), Some(BoardItem::Field(_)));
    let mut emptied: Vec<(ItemId, Vec<ItemId>)> = Vec::new();
    let mut hidden: Vec<Change> = Vec::new();
    for id in &targets {
        let Some(owner) = index.listed_by(id).first() else {
            continue;
        };
        if seen.contains(owner) {
            continue;
        }
        if hides(id)
            && let Some(BoardItem::Field(field)) = board.item(id)
        {
            if field.text.text.visible {
                let mut after = field.clone();
                after.text.text.visible = false;
                hidden.push(Change {
                    id: *id,
                    before: Some(BoardItem::Field(field.clone())),
                    after: Some(BoardItem::Field(after)),
                });
            }
            continue;
        }
        match emptied.iter_mut().find(|(o, _)| o == owner) {
            Some((_, children)) => children.push(*id),
            None => emptied.push((*owner, vec![*id])),
        }
    }
    let gone: Vec<ItemId> = targets
        .iter()
        .filter(|id| match index.listed_by(id).first() {
            Some(owner) => !seen.contains(owner) && !hides(id),
            None => true,
        })
        .copied()
        .collect();
    let mut changes = if gone.is_empty() {
        Vec::new()
    } else {
        // The commit records the places of the removed items once, on all of its changes.
        Commit::removal_changes(board, &gone)
            .map_err(|e| ApiError::internal(format!("the items can't be removed: {e}")))?
    };
    changes.extend(hidden);
    for (owner, children) in emptied {
        let Some(BoardItem::Footprint(fp)) = board.item(&owner) else {
            return Err(ApiError::internal(format!(
                "{owner} lists items but isn't a footprint"
            )));
        };
        let mut after = fp.clone();
        without_children(&mut after, &children);
        changes.push(Change {
            id: owner,
            before: Some(BoardItem::Footprint(fp.clone())),
            after: Some(BoardItem::Footprint(after)),
        });
    }
    Ok(changes)
}

/// `DIALOG_FOOTPRINT_PROPERTIES::OnDeleteField`'s refusal, counting the mandatory fields of the
/// footprint that holds `field`.
fn mandatory_count(board: &Board, field: &ItemId) -> String {
    let count = match board
        .index()
        .listed_by(field)
        .first()
        .and_then(|owner| board.item(owner))
    {
        Some(BoardItem::Footprint(fp)) => fp
            .fields
            .iter()
            .filter(|id| matches!(board.item(id), Some(BoardItem::Field(f)) if f.is_mandatory()))
            .count(),
        _ => 0,
    };
    format!("The first {count} fields are mandatory.")
}

/// `FOOTPRINT::Remove` for each of `children`: the footprint stops listing it.
fn without_children(fp: &mut Footprint, children: &[ItemId]) {
    for list in [
        &mut fp.fields,
        &mut fp.drawings,
        &mut fp.pads,
        &mut fp.zones,
        &mut fp.points,
        &mut fp.groups,
        &mut fp.constraints,
    ] {
        list.retain(|id| !children.contains(id));
    }
}

/// What an `add_items` call adds.
#[derive(Debug, Default)]
pub struct StagedAdd {
    /// Every new item, what each owns included, from absent to its state.
    pub changes: Vec<Change>,
    /// The nets the board lacks that the new items name, to be added by the commit.
    pub nets_added: Vec<String>,
    /// The key of each new item the call gave, in its order.
    pub added: Vec<ItemId>,
}

/// What an `add_items` call asks for.
#[derive(Debug, Clone, Copy)]
pub struct AddRequest<'a> {
    pub items: &'a [NewItem],
    pub create_nets: bool,
}

impl<'a> AddRequest<'a> {
    /// The request of an `add_items` command; `None` for any other command.
    pub fn of(command: &'a Command) -> Option<AddRequest<'a>> {
        match command {
            Command::AddItems { items, create_nets } => Some(AddRequest {
                items,
                create_nets: create_nets.unwrap_or(false),
            }),
            _ => None,
        }
    }
}

/// The message for an item that only a footprint can hold.
const IN_FOOTPRINT: &str = "items inside a footprint are made in the footprint editor";

/// The values KiCad's tools give a new item from the board's design settings.
#[derive(Debug, Clone, PartialEq)]
pub struct NewItemDefaults {
    /// `GetCurrentTrackWidth`.
    pub track_width: i32,
    /// `GetCurrentViaSize`.
    pub via_diameter: i32,
    /// `GetCurrentViaDrill`: the drill, or -1 when the class gives none.
    pub via_drill: i32,
    /// `m_LineThickness`, by [`LayerClass`].
    pub line_thickness: [i32; LAYER_CLASS_COUNT],
    /// `m_TextSize`, by [`LayerClass`]: width and height.
    pub text_size: [(i32, i32); LAYER_CLASS_COUNT],
    /// `m_TextThickness`.
    pub text_thickness: [i32; LAYER_CLASS_COUNT],
    /// `m_TextItalic`.
    pub text_italic: [bool; LAYER_CLASS_COUNT],
    /// `m_TextUpright`.
    pub text_upright: [bool; LAYER_CLASS_COUNT],
    /// `m_DimensionUnitsMode` (`DIM_UNITS_MODE`): inch, mils, mm, automatic.
    pub dimension_units_mode: i32,
    /// `m_DimensionPrecision` (`DIM_PRECISION`).
    pub dimension_precision: i32,
    /// `m_DimensionUnitsFormat` (`DIM_UNITS_FORMAT`).
    pub dimension_units_format: i32,
    /// `m_DimensionSuppressZeroes`.
    pub dimension_suppress_zeroes: bool,
    /// `m_DimensionTextPosition` (`DIM_TEXT_POSITION`).
    pub dimension_text_position: i32,
    /// `m_DimensionKeepTextAligned`.
    pub dimension_keep_text_aligned: bool,
    /// The project's net classes, for the width a track on a net takes.
    pub nets: CompiledNetSettings,
    /// `m_TrackMinWidth`.
    pub min_track_width: i32,
    /// `m_ViasMinSize` and `m_MinThroughDrill`.
    pub min_via: (i32, i32),
    /// `m_MicroViasMinSize` and `m_MicroViasMinDrill`.
    pub min_microvia: (i32, i32),
}

impl NewItemDefaults {
    /// The width the router gives a track on `net` (`PNS_KICAD_IFACE_BASE::ImportSizes` with
    /// the net class's width in use): the net's effective class's track width, but no less
    /// than the board's minimum. A track on no net takes the current track width.
    pub fn track_width_on(&self, net: Option<&str>) -> i32 {
        match net.filter(|n| !n.is_empty()) {
            Some(net) => self
                .nets
                .effective_class(net)
                .track_width
                .max(self.min_track_width),
            None => self.track_width,
        }
    }

    /// The diameter and hole the router gives a via on `net` (`ImportSizes` with the net
    /// class's via size in use): the net's effective class's via diameter and hole, each no
    /// less than the board's minimum, or for a microvia its microvia diameter and hole, no
    /// less than the microvia minimums. A via on no net takes the current via size.
    pub fn via_size_on(&self, net: Option<&str>, micro: bool) -> (i32, i32) {
        let Some(net) = net.filter(|n| !n.is_empty()) else {
            return (self.via_diameter, self.via_drill);
        };
        let class = self.nets.effective_class(net);
        if micro {
            (
                class.microvia_diameter.max(self.min_microvia.0),
                class.microvia_drill.max(self.min_microvia.1),
            )
        } else {
            (
                class.via_diameter.max(self.min_via.0),
                class.via_drill.max(self.min_via.1),
            )
        }
    }

    /// The defaults of a board and its project. With no size picked in the toolbar (the
    /// headless index 0), the current track width and via size are the default net class's
    /// (`GetCurrentTrackWidth`, `GetCurrentViaSize`, `GetCurrentViaDrill`), the project's when
    /// it has one, with `NETCLASS`'s defaults for a value it leaves unset. The line widths and
    /// text styles are the project's `board.design_settings.defaults`, and the board's own
    /// (the `BOARD_DESIGN_SETTINGS` constructor's, or a legacy file's `setup`) for any it lacks.
    pub fn of(board: &Board, project: Option<&ProjectSettings>) -> NewItemDefaults {
        let nets = match project {
            Some(p) => CompiledNetSettings::new(p.net_settings.clone()),
            None => CompiledNetSettings::new(board_net_settings(board)),
        };
        let class: &NetClass = match project {
            Some(p) => p.net_settings.default_netclass(),
            None => &board.design_settings.net_settings.default_netclass,
        };
        // `DEFAULT_TRACK_WIDTH`, `DEFAULT_VIA_DIAMETER` and `DEFAULT_VIA_DRILL` in netclass.cpp.
        let drill = class.via_drill.unwrap_or_else(|| mm_to_iu(0.3));
        let styles = ItemStyles::of(board, project);
        let min = crate::tools::global_edit::Minimums::of(board, project);
        NewItemDefaults {
            track_width: class.track_width.unwrap_or_else(|| mm_to_iu(0.2)),
            via_diameter: class.via_diameter.unwrap_or_else(|| mm_to_iu(0.6)),
            via_drill: if drill > 0 { drill } else { -1 },
            line_thickness: styles.line_thickness,
            text_size: styles.text_size,
            text_thickness: styles.text_thickness,
            text_italic: styles.text_italic,
            text_upright: styles.text_upright,
            dimension_units_mode: styles.dimension_units_mode,
            dimension_precision: styles.dimension_precision,
            dimension_units_format: styles.dimension_units_format,
            dimension_suppress_zeroes: styles.dimension_suppress_zeroes,
            dimension_text_position: styles.dimension_text_position,
            dimension_keep_text_aligned: styles.dimension_keep_text_aligned,
            min_track_width: min.track,
            min_via: (min.via, min.drill),
            min_microvia: (min.microvia, min.microvia_drill),
            nets,
        }
    }
}

/// A new UUID, as `KIID()` makes one: random, version 4.
pub(crate) fn fresh_kiid() -> Result<Kiid, ApiError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| ApiError::internal(format!("no random source for a new UUID: {e}")))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(Kiid::from_bytes(bytes))
}

/// The items `add_items` adds, staged off the board: the board is left as it was.
pub fn stage_add_items(
    board: &mut Board,
    request: AddRequest,
    defaults: &NewItemDefaults,
    frame: &ResolvedFrame,
    fonts: Option<&dyn FontResolver>,
) -> Result<StagedAdd, ApiError> {
    // As for `set_properties`: a net made for the call is on the board's list while it is
    // staged, and comes off again. The commit adds it.
    let listed = board.nets.len();
    let staged = stage_add(board, request, defaults, frame, fonts);
    board.nets.truncate(listed);
    staged
}

fn stage_add(
    board: &mut Board,
    request: AddRequest,
    defaults: &NewItemDefaults,
    frame: &ResolvedFrame,
    fonts: Option<&dyn FontResolver>,
) -> Result<StagedAdd, ApiError> {
    if request.items.is_empty() {
        return Err(ApiError::invalid("give the items to add in items"));
    }
    let mut entries = Vec::with_capacity(request.items.len());
    // The fields to add to footprints, with their places in the call.
    let mut fields = Vec::new();
    for (n, item) in request.items.iter().enumerate() {
        let given = format!("items[{n}]");
        let source = match item {
            NewItem::Sexpr { sexpr } => {
                let node = lf_sexpr::parse(sexpr)
                    .map_err(|e| ApiError::invalid(format!("{given}: {e}")))?;
                if matches!(
                    node.head(),
                    Some("pad" | "property" | "fp_text" | "table_cell")
                ) {
                    return Err(ApiError::invalid(format!("{given}: {IN_FOOTPRINT}")));
                }
                Source::Text(node)
            }
            NewItem::Kind {
                kind,
                parent,
                properties,
            } => match (kind.as_str(), parent) {
                ("field", Some(parent)) => {
                    fields.push(NewField {
                        at: n,
                        given,
                        parent,
                        properties,
                    });
                    continue;
                }
                ("field", None) => {
                    return Err(ApiError::invalid(format!(
                        "{given}: a field needs its footprint in parent"
                    )));
                }
                (_, Some(_)) => {
                    return Err(ApiError::invalid(format!(
                        "{given}: only a field takes a parent"
                    )));
                }
                (_, None) => Source::Kind { kind, properties },
            },
        };
        entries.push(Entry {
            given,
            source,
            board_zone_names_only: false,
        });
    }
    let how = Placing {
        create_nets: request.create_nets,
        keep_paths: false,
        fonts,
        check_text: true,
    };
    let mut staged = stage_entries(board, entries, how, Some(defaults), frame)?;
    if !fields.is_empty() {
        let (changes, added) = stage_fields(board, &fields, defaults, frame, fonts)?;
        staged.changes.extend(changes);
        for (field, id) in fields.iter().zip(added) {
            staged.added.insert(field.at, id);
        }
    }
    Ok(staged)
}

/// A user field `add_items` adds to a footprint.
struct NewField<'a> {
    /// Its place among the call's items.
    at: usize,
    given: String,
    parent: &'a str,
    properties: &'a BTreeMap<String, Value>,
}

/// The fields added as the footprint dialog's Add Field and OK add them. Gives the changes and
/// each field's id. The board is left as it was: the fields are on it while they are staged, so
/// the setters find their footprints and a later field sees an earlier one's name.
fn stage_fields(
    board: &mut Board,
    fields: &[NewField],
    defaults: &NewItemDefaults,
    frame: &ResolvedFrame,
    fonts: Option<&dyn FontResolver>,
) -> Result<(Vec<Change>, Vec<ItemId>), ApiError> {
    // Each footprint a field went in, as it was, and the fields put on the board.
    let mut parents: Vec<(ItemId, BoardItem)> = Vec::new();
    let mut added: Vec<ItemId> = Vec::new();
    let result = fields.iter().try_for_each(|field| {
        let given = &field.given;
        let parent = resolve(board, field.parent)?;
        let Some(before @ BoardItem::Footprint(_)) = board.item(&parent) else {
            return Err(ApiError::invalid(format!(
                "{given}: {} isn't a footprint",
                field.parent
            )));
        };
        if !parents.iter().any(|(id, _)| *id == parent) {
            parents.push((parent, before.clone()));
        }
        add_field(board, &parent, field, &mut added, defaults, frame, fonts)
    });
    let changes = result.map(|()| {
        let new = added.iter().map(|id| Change {
            id: *id,
            before: None,
            after: board.item(id).cloned(),
        });
        let changed = parents.iter().map(|(id, before)| Change {
            id: *id,
            before: Some(before.clone()),
            after: board.item(id).cloned(),
        });
        new.chain(changed).collect()
    });
    for (id, before) in parents {
        board.replace_item(&id, before);
    }
    for id in &added {
        board.remove_owned_item(id);
    }
    Ok((changes?, added))
}

/// Puts one new field on the board, in the footprint `parent`: `OnAddField`'s field (hidden, on
/// the fabrication layer of the footprint's side, at its anchor, with the board's text styles
/// for that layer), then given its properties, and checked as the dialog's OK checks it.
fn add_field(
    board: &mut Board,
    parent: &ItemId,
    field: &NewField,
    added: &mut Vec<ItemId>,
    defaults: &NewItemDefaults,
    frame: &ResolvedFrame,
    fonts: Option<&dyn FontResolver>,
) -> Result<(), ApiError> {
    let given = &field.given;
    let Some(BoardItem::Footprint(fp)) = board.item(parent) else {
        return Err(ApiError::internal(format!("{given}: no footprint")));
    };
    let name = field_name(given, field.properties.get("Name"))?;
    let mut ordinal = 42;
    let mut taken = RESERVED_FIELD_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(&name));
    for id in &fp.fields {
        if let Some(BoardItem::Field(other)) = board.item(id) {
            ordinal = ordinal.max(other.ordinal + 1);
            taken |= other.name() == name;
        }
    }
    if taken || name == "ki_fp_filters" {
        return Err(ApiError::invalid(format!(
            "{given}: Field name '{name}' already in use."
        )));
    }
    let back = fp.layer == PcbLayerId::B_CU;
    let layer = if back {
        PcbLayerId::B_FAB
    } else {
        PcbLayerId::F_FAB
    };
    let class = LayerClass::of(layer) as usize;
    let mut text = Text::new_in_footprint(back);
    text.layer = layer;
    text.text.visible = false;
    let (w, h) = defaults.text_size[class];
    let attributes = &mut text.text.attributes;
    attributes.size = Vector2I::new(w, h);
    attributes.stroke_width = defaults.text_thickness[class];
    attributes.italic = defaults.text_italic[class];
    attributes.keep_upright = defaults.text_upright[class];
    attributes.mirrored = is_back_layer(layer);

    let id = fresh_kiid()?;
    text.uuid = Some(id);
    let mut item = BoardItem::Field(Box::new(Field {
        text,
        id: FieldId::User,
        name,
        ordinal,
    }));
    let mut after = fp.clone();
    after.fields.push(id);
    board
        .add_owned_item(id, item.clone())
        .map_err(|e| board_error(&e))?;
    // Listed at once, so the caller takes it off again whatever fails below.
    added.push(id);
    board.replace_item(parent, BoardItem::Footprint(after));

    let table = table_of(&item);
    if let Some(unknown) = field
        .properties
        .keys()
        .find(|n| *n != "Name" && !table.iter().any(|d| d.name == n.as_str()))
    {
        return Err(ApiError::invalid(format!(
            "{given}: a field has no property {unknown:?}; describe_properties lists them"
        )));
    }
    let mut cx = Context {
        board,
        frame,
        work: Linked::new(),
        create_nets: false,
    };
    for desc in table {
        let Some(raw) = field.properties.get(desc.name) else {
            continue;
        };
        let value = parse_value(desc, raw).map_err(|e| refusal(given, desc.name, &item, e))?;
        cx.set(&id, &mut item, desc, value)
            .map_err(|e| refusal(given, desc.name, &item, e))?;
        // The next property reads the field as this one left it.
        cx.board.replace_item(&id, item.clone());
    }
    if let BoardItem::Field(f) = &item {
        let attributes = &f.text.text.attributes;
        let shortest = attributes.size.x.abs().min(attributes.size.y.abs());
        // `ClampTextPenSize`.
        let widest = ki_round(f64::from(shortest) * 0.25);
        if attributes.stroke_width > widest {
            return Err(ApiError::invalid(format!(
                "{given}: Text thickness is too large for the text size. It will be clamped at \
                 {} mm.",
                iu_to_mm(widest)
            )));
        }
    }
    if let Some(reason) = layout_refusal(None, &item, fonts, &cx.board.embedded_files) {
        return Err(ApiError::unsupported(format!("{given}: {reason}")));
    }
    Ok(())
}

/// A new field's name as KiCad's fields grid takes it: its `FIELD_VALIDATOR` refuses a line
/// break or a tab, and `SetValue` trims the rest.
fn field_name(given: &str, raw: Option<&Value>) -> Result<String, ApiError> {
    let name = match raw {
        Some(Value::String(name)) => name.as_str(),
        None => "",
        Some(_) => return Err(ApiError::invalid(format!("{given}: Name takes text"))),
    };
    let bad: Vec<&str> = [
        ('\r', "carriage return"),
        ('\n', "line feed"),
        ('\t', "tab"),
    ]
    .into_iter()
    .filter_map(|(c, called)| name.contains(c).then_some(called))
    .collect();
    if !bad.is_empty() {
        // `GetFieldValidationErrorMessage` joins two with "or" and three with commas.
        let joint = if bad.len() == 2 { " or " } else { ", " };
        return Err(ApiError::invalid(format!(
            "{given}: The field cannot contain {} character(s).",
            bad.join(joint)
        )));
    }
    // `wxString::Trim`: the ASCII white space at either end.
    let name = name.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b');
    if name.is_empty() {
        return Err(ApiError::invalid(format!(
            "{given}: Fields must have a name."
        )));
    }
    Ok(name.to_string())
}

/// The names KiCad's dialog keeps for its mandatory fields (`MANDATORY_FIELDS`), whatever their
/// case.
const RESERVED_FIELD_NAMES: [&str; 5] = [
    "Reference",
    "Value",
    "Footprint",
    "Datasheet",
    "Description",
];

/// One item to add, with how errors name it.
pub(crate) struct Entry<'a> {
    pub given: String,
    pub source: Source<'a>,
    /// A named zone's new name avoids only the names of the board's zones, not those given
    /// earlier in the call, as `ZONE::Duplicate` names a zone that has no commit to look in.
    pub board_zone_names_only: bool,
}

/// An item to add: its text, parsed, or a kind to make with properties.
pub(crate) enum Source<'a> {
    Text(Node),
    Kind {
        kind: &'a str,
        properties: &'a BTreeMap<String, Value>,
    },
}

/// What differs between a paste and a duplicate.
#[derive(Clone, Copy)]
pub(crate) struct Placing<'f> {
    /// Add a net the board lacks, rather than refuse it.
    pub create_nets: bool,
    /// Keep a footprint's `path`, as `Duplicate` does; a paste clears it.
    pub keep_paths: bool,
    /// The font lookup outline-font text is laid out with, `None` without one. An item with
    /// outline-font text and no render cache is refused when there is no lookup or it finds
    /// no font for the text's face.
    pub fonts: Option<&'f dyn FontResolver>,
    /// Refuse that text here. `exchange_footprints` doesn't: it checks the changes it makes
    /// from the items, as it may give their text the board's font in place of the library's.
    pub check_text: bool,
}

/// The items `entries` stand for, staged off the board: the board is left as it was, but for
/// nets made for the call, which the caller takes off again.
pub(crate) fn stage_entries(
    board: &mut Board,
    mut entries: Vec<Entry>,
    how: Placing,
    defaults: Option<&NewItemDefaults>,
    frame: &ResolvedFrame,
) -> Result<StagedAdd, ApiError> {
    // The pasted texts, each read once. Each then gets new UUIDs of its own, so two copies of
    // one text are two items, and an item that names another of the call's items by UUID (a
    // group's member) names its new UUID.
    let mut own: Vec<Renamed> = Vec::with_capacity(entries.len());
    for entry in &mut entries {
        let mut renamed = Renamed::new();
        if let Source::Text(node) = &mut entry.source {
            new_uuids(node, &mut renamed)?;
        }
        own.push(renamed);
    }
    // Each old UUID with the new UUID of the one item that defines it, or `None` when two or
    // more of the call's items do.
    let mut call: Renamed = Renamed::new();
    for renamed in &own {
        for (old, new) in renamed {
            call.entry(old.clone())
                .and_modify(|seen| *seen = None)
                .or_insert(*new);
        }
    }
    for (n, entry) in entries.iter_mut().enumerate() {
        if let Source::Text(node) = &mut entry.source {
            let names = Names {
                own: &own[n],
                call: &call,
                keep_paths: how.keep_paths,
            };
            rename_members(node, &names)
                .map_err(|e| ApiError::invalid(format!("{}: {e}", entry.given)))?;
        }
    }
    // Zone names already taken, read only when a named zone is added.
    let mut zone_names: Option<HashSet<String>> = None;
    // The board's own zone names, for a zone that looks only at those.
    let mut board_names: Option<HashSet<String>> = None;

    let mut staged = StagedAdd::default();
    let mut cx = Context {
        board,
        frame,
        work: Linked::new(),
        create_nets: how.create_nets,
    };
    let mut keys: HashSet<ItemId> = HashSet::new();
    for (n, entry) in entries.iter().enumerate() {
        let given = &entry.given;
        let tree = match &entry.source {
            Source::Text(node) => {
                let tree = item_from_node_in(cx.board, node, Some(fresh_kiid()?)).map_err(|e| {
                    match e {
                        // The reader drops a tuning pattern or via stack whose text lists no
                        // members, as KiCad's parser does.
                        ReadError::Untyped(head) if head == "generated" => {
                            ApiError::invalid(format!("{given}: {GHOST}"))
                        }
                        e => ApiError::invalid(format!("{given}: {e}")),
                    }
                })?;
                for name in tree.net_refs() {
                    if name.is_empty() || cx.board.find_net(name).is_some() {
                        continue;
                    }
                    if !how.create_nets {
                        return Err(ApiError::invalid(format!(
                            "{given}: the board has no net named {name:?}; give create_nets: \
                             true to add it"
                        )));
                    }
                    cx.board.find_or_add_net(name);
                    staged.nets_added.push(name.clone());
                }
                tree.into_items()
            }
            Source::Kind { kind, properties } => {
                let defaults = defaults.ok_or_else(|| {
                    ApiError::internal(format!("{given}: no defaults to make it"))
                })?;
                let id = fresh_kiid()?;
                let item = new_of_kind(&mut cx, given, &id, kind, properties, defaults)?;
                staged.nets_added.extend(item.1);
                vec![(id, item.0)]
            }
        };
        if matches!(
            tree.first(),
            Some((_, BoardItem::Pad(_) | BoardItem::Field(_)))
        ) {
            return Err(ApiError::invalid(format!("{given}: {IN_FOOTPRINT}")));
        }
        for (at, (id, mut item)) in tree.into_iter().enumerate() {
            if at == 0 {
                match &mut item {
                    // `placeBoardItems`: a pasted zone doesn't reuse a name already on the board
                    // or handed out earlier in this call (`BOARD::MakeUniqueZoneName`).
                    BoardItem::Zone(zone) if !zone.name.is_empty() => {
                        let on_board =
                            board_names.get_or_insert_with(|| board_zone_names(cx.board));
                        let name = if entry.board_zone_names_only {
                            unique_zone_name(&zone.name, on_board)
                        } else {
                            let taken = zone_names.get_or_insert_with(|| on_board.clone());
                            unique_zone_name(&zone.name, taken)
                        };
                        zone_names
                            .get_or_insert_with(|| on_board.clone())
                            .insert(name.clone());
                        zone.name = name;
                    }
                    // As `ItemTree::insert_into`: the board file holds an embedded file's data
                    // once, so a footprint's file of the same name as the board's takes its data.
                    BoardItem::Footprint(fp) => {
                        fill_footprint_embedded_data(&cx.board.embedded_files, fp);
                    }
                    _ => {}
                }
            }
            if table_cell_without_cache(&item) {
                return Err(ApiError::unsupported(format!(
                    "{given}: a table cell in an outline font needs its render cache, as \
                     table cells aren't laid out again"
                )));
            }
            if how.check_text
                && let Some(reason) =
                    layout_refusal(None, &item, how.fonts, &cx.board.embedded_files)
            {
                return Err(ApiError::unsupported(format!("{given}: {reason}")));
            }
            // A key another item holds, as its key or as its UUID, can't be written for a
            // second item. Every UUID the text gives is replaced by a random one and the keys
            // made up for items without one start from a random seed, so no input does this.
            let index = cx.board.index();
            if cx.board.item(&id).is_some()
                || !index.with_file_uuid(&id).is_empty()
                || !keys.insert(id)
            {
                return Err(ApiError::internal(format!(
                    "{given}: the new UUID {id} is in use"
                )));
            }
            // Every item is written with its own UUID, as `ResetUuid` gives one.
            item.set_file_uuid(Some(id));
            if staged.added.len() == n {
                staged.added.push(id);
            }
            staged.changes.push(Change {
                id,
                before: None,
                after: Some(item),
            });
        }
    }
    Ok(staged)
}

/// Moves new items, staged as `changes`, by `offset`, as the move tool moves what a duplicate
/// or paste selected: every top-level new item, a group's members with it, each once.
pub(crate) fn move_new(
    board: &Board,
    changes: &mut [Change],
    offset: Vector2I,
) -> Result<(), ApiError> {
    if offset == Vector2I::default() {
        return Ok(());
    }
    let (scratch, tops) = new_alone(board, changes)?;
    let moved = scratch
        .moved_copies(&tops, offset)
        .map_err(|e| board_error(&e))?;
    take_copies(changes, moved);
    Ok(())
}

/// Turns and flips new items, staged as `changes`, by `turns` in order, as the move tool's
/// Rotate and Flip do to what a paste holds.
pub(crate) fn turn_new(
    board: &Board,
    changes: &mut [Change],
    turns: &[ItemTransform],
) -> Result<(), ApiError> {
    if turns.is_empty() {
        return Ok(());
    }
    let (scratch, tops) = new_alone(board, changes)?;
    let turned = scratch
        .previewed_copies(&tops, turns, Vector2I::default())
        .map_err(|e| board_error(&e))?;
    take_copies(changes, turned);
    Ok(())
}

/// The new items on a board of their own, so the move tool can take them, and the top-level
/// ones among them.
fn new_alone(board: &Board, changes: &[Change]) -> Result<(Board, Vec<ItemId>), ApiError> {
    let mut scratch = Board::new(board.header.clone());
    scratch.layers = board.layers.clone();
    let owned: HashSet<ItemId> = changes
        .iter()
        .filter_map(|c| c.after.as_ref())
        .flat_map(Board::referenced_ids)
        .collect();
    for top_level in [true, false] {
        for change in changes.iter() {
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
    // Every top-level item, as KiCad's move takes every item it selected: a generator whose
    // own move leaves its members behind still has them moved. Each moves once.
    let tops: Vec<ItemId> = changes
        .iter()
        .filter(|c| c.after.is_some() && !owned.contains(&c.id))
        .map(|c| c.id)
        .collect();
    Ok((scratch, tops))
}

/// Gives each change the state its item has among `copies`.
fn take_copies(changes: &mut [Change], copies: Vec<(ItemId, BoardItem)>) {
    let copies: HashMap<ItemId, BoardItem> = copies.into_iter().collect();
    for change in changes.iter_mut() {
        if let Some(item) = copies.get(&change.id) {
            change.after = Some(item.clone());
        }
    }
}

/// Old UUIDs, as text in their usual form, with the new UUID each takes: `None` for one given
/// by more than one item, which a member can't name.
type Renamed = HashMap<String, Option<Kiid>>;

/// A UUID's text in its usual form, so a member names it however it is spelled.
fn uuid_key(text: &str) -> String {
    Kiid::parse(text).map_or_else(|| text.to_string(), |k| k.to_string())
}

/// `ResetUuid` for one pasted item and everything in it: every `(uuid ...)` and
/// `(tstamp ...)` gets a new UUID of its own, even one the text gives twice. Notes in `renamed`
/// the new UUID of each old one.
fn new_uuids(node: &mut Node, renamed: &mut Renamed) -> Result<(), ApiError> {
    let uuid = matches!(node.head(), Some("uuid" | "tstamp"));
    if let Node::List(children) = node {
        if uuid {
            if let Some(old) = children.get(1).and_then(atom).map(uuid_key) {
                let new = fresh_kiid()?;
                renamed
                    .entry(old)
                    .and_modify(|seen| *seen = None)
                    .or_insert(Some(new));
                children[1] = Node::Str(new.to_string());
            }
            return Ok(());
        }
        for child in children {
            new_uuids(child, renamed)?;
        }
    }
    Ok(())
}

/// Why a tuning pattern or via stack with no members in the call is refused, whether its
/// members were dropped or its text listed none.
const GHOST: &str = "a tuning pattern or via stack with none of its members in the call is a ghost \
                     that KiCad doesn't keep";

/// Whether a `generated` item's children say `(type via_stitch)`.
fn is_via_stitch(children: &[Node]) -> bool {
    children
        .iter()
        .find(|c| c.head() == Some("type"))
        .and_then(|c| c.children().first())
        .and_then(atom)
        == Some("via_stitch")
}

/// The new UUIDs a member of one pasted item can name: its own item's first, then those of
/// the call's other items.
struct Names<'a> {
    own: &'a Renamed,
    call: &'a Renamed,
    /// Keep a footprint's `path`.
    keep_paths: bool,
}

impl Names<'_> {
    /// The new UUID of the item `old` names. `Ok(None)` when no item of the call has it.
    fn of(&self, old: &str) -> Result<Option<Kiid>, String> {
        let key = uuid_key(old);
        match self.own.get(&key).or_else(|| self.call.get(&key)) {
            Some(Some(new)) => Ok(Some(*new)),
            Some(None) => Err(format!(
                "a member names {old:?}, which more than one of the items has; give each item \
                 its own UUID"
            )),
            None => Ok(None),
        }
    }
}

fn atom(node: &Node) -> Option<&str> {
    match node {
        Node::Str(s) | Node::Symbol(s) | Node::Number(s) => Some(s),
        Node::List(_) => None,
    }
}

/// `placeBoardItems` for one pasted item, after its UUIDs are new: each member a group,
/// generator or constraint names becomes the new UUID of that item (`RemapKIIDs`). A
/// footprint's `path` goes (`SetPath( KIID_PATH() )`).
fn rename_members(node: &mut Node, names: &Names) -> Result<(), String> {
    let head = node.head().map(str::to_string);
    let Node::List(children) = node else {
        return Ok(());
    };
    match head.as_deref() {
        Some("uuid" | "tstamp") => return Ok(()),
        Some("members") => {
            let mut kept = vec![children[0].clone()];
            for member in children.drain(1..) {
                match &member {
                    // A group's or a generator's member: one no item of the call has is
                    // dropped, as `resolveGroups` drops one the clipboard lacks.
                    Node::Str(_) | Node::Symbol(_) | Node::Number(_) => {
                        if let Some(new) = names.of(atom(&member).unwrap_or(""))? {
                            kept.push(Node::Str(new.to_string()));
                        }
                    }
                    // A constraint's `(member "uuid" anchor ...)`.
                    Node::List(parts) => {
                        let old = parts.get(1).and_then(atom).unwrap_or("");
                        let Some(new) = names.of(old)? else {
                            return Err(format!(
                                "a constraint names {old:?}, which none of the items has"
                            ));
                        };
                        let mut parts = parts.clone();
                        parts[1] = Node::Str(new.to_string());
                        kept.push(Node::List(parts));
                    }
                }
            }
            *children = kept;
            return Ok(());
        }
        Some("footprint") if !names.keep_paths => children.retain(|c| c.head() != Some("path")),
        _ => {}
    }
    let members = |children: &[Node]| {
        children
            .iter()
            .filter(|c| c.head() == Some("members"))
            .map(|c| c.children().len())
            .sum::<usize>()
    };
    let had = members(children);
    for child in children.iter_mut() {
        rename_members(child, names)?;
    }
    // A tuning pattern or via stack is made of its members: with all of them outside the
    // call, KiCad pastes a ghost that its save drops, so there is nothing to add. A group with
    // all of them outside would be added empty, which a save doesn't write.
    if had > 0 && members(children) == 0 {
        match head.as_deref() {
            // A via stitch is added empty, as KiCad pastes it and saves it.
            Some("generated") if !is_via_stitch(children) => return Err(GHOST.to_string()),
            Some("group") => {
                return Err("a group needs at least one member in the same call".to_string());
            }
            _ => {}
        }
    }
    Ok(())
}

/// The names of the board's zones, as `BOARD::GetUniqueZoneName` looks them up.
fn board_zone_names(board: &Board) -> HashSet<String> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => match board.item(id) {
                Some(BoardItem::Zone(zone)) if !zone.name.is_empty() => Some(zone.name.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// `BOARD::MakeUniqueZoneName`: `base` when no zone has it, else `root_1`, `root_2`, and so on,
/// where `root` is `base` without a trailing `_<digits>`.
fn unique_zone_name(base: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    let root = match base.rsplit_once('_') {
        Some((root, suffix))
            if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) =>
        {
            root
        }
        _ => base,
    };
    (1..)
        .map(|i| format!("{root}_{i}"))
        .find(|name| !taken.contains(name))
        .unwrap_or_else(|| base.to_string())
}

/// The kinds `add_items` makes from properties.
const KINDS_BY_PROPERTIES: [&str; 5] = ["track", "arc", "via", "shape", "text"];

/// A new item of `kind`, as KiCad's tools make one, given `properties` in its table's order.
/// Gives the item and the nets the call adds for it.
fn new_of_kind(
    cx: &mut Context,
    given: &str,
    id: &ItemId,
    kind: &str,
    properties: &BTreeMap<String, Value>,
    defaults: &NewItemDefaults,
) -> Result<(BoardItem, Vec<String>), ApiError> {
    let copper = match kind {
        "track" | "arc" | "via" => true,
        "shape" | "text" => false,
        "pad" | "field" => return Err(ApiError::invalid(format!("{given}: {IN_FOOTPRINT}"))),
        other => {
            return Err(ApiError::invalid(format!(
                "{given}: a {other:?} can't be made from properties; give its sexpr, or one \
                 of the kinds {}",
                KINDS_BY_PROPERTIES.join(", ")
            )));
        }
    };
    let known: HashSet<&str> = lf_props::properties_of(kind)
        .iter()
        .map(|d| d.name)
        .collect();
    if let Some(name) = properties.keys().find(|n| !known.contains(n.as_str())) {
        return Err(ApiError::invalid(format!(
            "{given}: a {kind} has no property {name:?}; describe_properties lists them"
        )));
    }
    // A missing `Layer` is F.Cu for copper and F.SilkS for graphics. A given one is set first,
    // so the defaults are the layer's own, as the tools take the active layer's.
    let mut nets = Vec::new();
    let layer = if copper {
        PcbLayerId::F_CU
    } else {
        PcbLayerId::F_SILKS
    };
    let mut item = made(kind, layer, defaults);
    if let Some(raw) = properties.get("Layer")
        && let Some(desc) = table_of(&item).iter().find(|d| d.name == "Layer")
    {
        let value = parse_value(desc, raw).map_err(|e| refusal(given, desc.name, &item, e))?;
        nets.extend(
            cx.set(id, &mut item, desc, value)
                .map_err(|e| refusal(given, desc.name, &item, e))?,
        );
        let layer = item_layer(&item);
        item = made(kind, layer, defaults);
    }
    for desc in table_of(&item) {
        let Some(raw) = properties.get(desc.name) else {
            continue;
        };
        let value = parse_value(desc, raw).map_err(|e| refusal(given, desc.name, &item, e))?;
        nets.extend(
            cx.set(id, &mut item, desc, value)
                .map_err(|e| refusal(given, desc.name, &item, e))?,
        );
    }
    // The router draws a track on a net at its net class's width, unless a width is given.
    if !properties.contains_key("Width") {
        match &mut item {
            BoardItem::Track(t) if t.net.is_some() => {
                t.width = defaults.track_width_on(t.net.as_deref());
            }
            BoardItem::Arc(a) if a.track.net.is_some() => {
                a.track.width = defaults.track_width_on(a.track.net.as_deref());
            }
            _ => {}
        }
    }
    // Likewise a via on a net takes its net class's via size, or microvia size for a microvia,
    // for whichever of its diameter and hole isn't given.
    if let BoardItem::Via(via) = &mut item
        && via.net.is_some()
    {
        let micro = via.via_type == ViaType::Microvia;
        let (diameter, hole) = defaults.via_size_on(via.net.as_deref(), micro);
        if !properties.contains_key("Diameter") {
            // `PADSTACK::ALL_LAYERS` is F.Cu.
            via.set_width(PcbLayerId::F_CU, diameter);
        }
        if !properties.contains_key("Hole") {
            via.set_drill(hole);
        }
    }
    // The text tool drops a text with nothing to print (`NoPrintableChars`).
    if let BoardItem::Text(text) = &item
        && text.text.text.trim().is_empty()
    {
        return Err(ApiError::invalid(format!(
            "{given}: a text needs a Text with something to print"
        )));
    }
    Ok((item, nets))
}

/// The layer a kind's item is on: a via's top layer, or its own.
fn item_layer(item: &BoardItem) -> PcbLayerId {
    match item {
        BoardItem::Track(t) => t.layer,
        BoardItem::Arc(a) => a.track.layer,
        BoardItem::Via(v) => v.layer(),
        BoardItem::Shape(s) => s.layer,
        BoardItem::Text(t) => t.layer,
        _ => PcbLayerId::F_CU,
    }
}

/// A new item of one of [`KINDS_BY_PROPERTIES`] on `layer`, with the board's defaults.
fn made(kind: &str, layer: PcbLayerId, defaults: &NewItemDefaults) -> BoardItem {
    let class = LayerClass::of(layer) as usize;
    match kind {
        // `PCB_TRACK( board )`, then the router's width: `ImportSizes` takes
        // `GetCurrentTrackWidth` when no rule or existing track gives one.
        "track" => BoardItem::Track(Track {
            width: defaults.track_width,
            layer,
            ..Track::default()
        }),
        // `PCB_ARC( board )`, with the router's width as for a track.
        "arc" => BoardItem::Arc(Arc {
            track: Track {
                width: defaults.track_width,
                layer,
                ..Track::default()
            },
            mid: Vector2I::default(),
        }),
        // `PCB_VIA( board )`, then `VIA_PLACER::CreateItem`: no net, the current via type
        // (through), F.Cu to B.Cu, a normal pad stack, `GetCurrentViaSize` and
        // `GetCurrentViaDrill`.
        "via" => {
            let mut via = Via::default();
            via.set_width(PcbLayerId::F_CU, defaults.via_diameter);
            via.set_drill(defaults.via_drill);
            BoardItem::Via(Box::new(via))
        }
        // `PCB_SHAPE( board )` as `DrawLine` makes it, a segment, with the stroke
        // `DRAWING_TOOL::Reset` takes: `GetLineThickness( layer )` and the default style.
        "shape" => {
            let mut shape = Shape {
                layer,
                ..Shape::default()
            };
            shape.stroke.width = defaults.line_thickness[class];
            BoardItem::Shape(Box::new(shape))
        }
        // `PCB_TEXT( board )`, then `PlaceText`'s attributes: `GetTextSize`,
        // `GetTextThickness`, `GetTextItalic` and `GetTextUpright` of the layer, mirrored on a
        // back layer, aligned left and to the bottom.
        _ => {
            let (w, h) = defaults.text_size[class];
            let mut text = EdaText::default();
            let attributes = &mut text.attributes;
            attributes.size = Vector2I::new(w, h);
            attributes.stroke_width = defaults.text_thickness[class];
            attributes.italic = defaults.text_italic[class];
            attributes.keep_upright = defaults.text_upright[class];
            attributes.mirrored = is_back_layer(layer);
            attributes.h_align = HorizAlign::Left;
            attributes.v_align = VertAlign::Bottom;
            BoardItem::Text(Box::new(Text {
                text,
                layer,
                ..Text::default()
            }))
        }
    }
}

/// Whether the item is a table with a cell in an outline font without the glyphs a board file
/// caches for it. Other text is laid out as it is added (see `crate::text_layout`); table cells
/// keep the glyphs they are given.
fn table_cell_without_cache(item: &BoardItem) -> bool {
    match item {
        BoardItem::Table(t) => t.cells.iter().any(|c| needs_layout(&c.text_box.text)),
        _ => false,
    }
}

/// The face of the outline-font text without a render cache that `item` holds, if any: text a
/// commit would lay out.
/// Gives `after` the render cache of `before` when its text lost it and nothing else in the
/// text changed.
fn keep_unchanged_cache(before: &BoardItem, after: &mut BoardItem) {
    let Some(old) = text_of(before) else {
        return;
    };
    let cache = old.render_cache.clone();
    let same = text_of(after).is_some_and(|new| {
        new.render_cache.is_none()
            && cache.is_some()
            && new.text == old.text
            && new.attributes == old.attributes
            && new.pos == old.pos
            && new.visible == old.visible
    });
    if same && let Some(new) = lf_board::outline_text::text_of_mut(after) {
        new.render_cache = cache;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field refused after it went on the board comes off again with the others of its call.
    #[test]
    fn a_refused_field_leaves_the_board_as_it_was() {
        // Read when the test runs: a build without the vendored KiCad still compiles.
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"
        );
        let Ok(text) = std::fs::read_to_string(path) else {
            println!("skipped: no vendored KiCad at {path}");
            return;
        };
        let text = text.as_str();
        let mut board = lf_pcb_io::read_board(text).unwrap();
        let count = board.items_unordered().count();
        let items: Vec<NewItem> = serde_json::from_value(serde_json::json!([
            {"kind": "field", "parent": "U2", "properties": {"Name": "A"}},
            {"kind": "field", "parent": "U2", "properties": {"Name": "B", "Nope": 1}},
        ]))
        .unwrap();
        let request = AddRequest {
            items: &items,
            create_nets: false,
        };
        let defaults = NewItemDefaults::of(&board, None);
        let frame = lf_inspect::Frame::default().resolve(&board);
        assert!(stage_add_items(&mut board, request, &defaults, &frame, None).is_err());
        assert_eq!(board.items_unordered().count(), count);
        let write = lf_pcb_io::write_board(&board).unwrap();
        assert_eq!(
            write,
            lf_pcb_io::write_board(&lf_pcb_io::read_board(text).unwrap()).unwrap()
        );
    }
}
