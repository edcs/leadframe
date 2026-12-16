// Ported from KiCad: common/commit.cpp, pcbnew/board_commit.cpp @ 2608f6001b
// Deliberate differences: COMMIT stages items by pointer and BOARD_COMMIT pushes them through the editor frame, the view and the connectivity; here a commit is a list of before and after states of arena items, applied to the board model alone. KiCad's undo list (PICKED_ITEMS_LIST) becomes the inverse commit. A footprint's pads and children are changes of their own, as the arena holds them as separate items.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{HashMap, HashSet};
use std::fmt;

use lf_board::{Board, BoardChild, BoardItem, ItemId, Kiid};

/// Who made a commit. In JSON it is tagged by `kind`: `{"kind": "agent", "client": "..."}`.
#[derive(
    Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Origin {
    /// An agent, named by its client.
    Agent { client: String },
    /// A browser, named by its client.
    Browser { client: String },
    /// The server itself.
    #[default]
    Server,
}

/// The change of one arena item: absent before and present after is an add, the reverse is a
/// remove, and both present is a modify.
///
/// A commit built by hand from removes reverts with the removed top-level items at the end of
/// `Board::children`; only [`Commit::remove`] records the original position.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub id: ItemId,
    pub before: Option<BoardItem>,
    pub after: Option<BoardItem>,
}

/// A set of changes that apply together.
#[derive(Debug, Clone, PartialEq)]
pub struct Commit {
    pub message: String,
    pub origin: Origin,
    pub changes: Vec<Change>,
    /// Where each removed top-level item sat in `Board::children`, so a revert puts it back
    /// there. Filled by [`Commit::remove`]; an item without an entry goes to the end.
    positions: Vec<(ItemId, usize)>,
}

/// Why a commit was refused. The board is unchanged in every case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitError {
    /// Two changes name the same item.
    DuplicateChange { id: ItemId },
    /// A change has neither a before nor an after.
    EmptyChange { id: ItemId },
    /// A change's `before` is not what the board holds now (or the item is absent, or present
    /// when `before` is `None`).
    StaleBefore { id: ItemId },
    /// A builder was asked for an item the board doesn't have.
    NoSuchItem { id: ItemId },
    /// `owner` lists `id` as something it owns, and the board has no such item afterwards.
    MissingReference { owner: ItemId, id: ItemId },
    /// `id` was owned by `former_owner`, which no longer lists it, and nothing else does.
    Orphaned { id: ItemId, former_owner: ItemId },
    /// A pad or field that no footprint lists.
    NoOwner { id: ItemId },
    /// Two items list `id`.
    DoubleOwner { id: ItemId },
    /// A group, generator or constraint names a member UUID no item has.
    DanglingMember { item: ItemId, uuid: Kiid },
    /// A removed item is still named as a member by `by`.
    StillReferenced { id: ItemId, by: ItemId },
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommitError::DuplicateChange { id } => write!(f, "two changes name item {id}"),
            CommitError::EmptyChange { id } => {
                write!(
                    f,
                    "the change of item {id} has neither a before nor an after"
                )
            }
            CommitError::StaleBefore { id } => {
                write!(
                    f,
                    "item {id} is not as the commit expects; the board has changed"
                )
            }
            CommitError::NoSuchItem { id } => write!(f, "no item with id {id}"),
            CommitError::MissingReference { owner, id } => {
                write!(f, "item {owner} lists item {id}, which would not exist")
            }
            CommitError::Orphaned { id, former_owner } => write!(
                f,
                "item {id} would be left without an owner when item {former_owner} stops listing it"
            ),
            CommitError::NoOwner { id } => write!(f, "item {id} needs an owner and has none"),
            CommitError::DoubleOwner { id } => write!(f, "item {id} would have two owners"),
            CommitError::DanglingMember { item, uuid } => {
                write!(f, "item {item} names member {uuid}, which no item has")
            }
            CommitError::StillReferenced { id, by } => {
                write!(f, "item {id} is still a member of item {by}")
            }
        }
    }
}

impl std::error::Error for CommitError {}

impl Commit {
    /// A commit from changes built by hand. It records no positions: reverting a removal puts
    /// the item at the end of `Board::children`. Use [`Commit::remove`] to keep the original
    /// place.
    pub fn new(message: impl Into<String>, origin: Origin, changes: Vec<Change>) -> Commit {
        Commit {
            message: message.into(),
            origin,
            changes,
            positions: Vec::new(),
        }
    }

    pub fn with_message(mut self, message: impl Into<String>) -> Commit {
        self.message = message.into();
        self
    }

    pub fn with_origin(mut self, origin: Origin) -> Commit {
        self.origin = origin;
        self
    }

    /// Adds these items. An item that no other added item or footprint lists becomes top-level.
    pub fn add(items: Vec<(ItemId, BoardItem)>) -> Commit {
        let changes = items
            .into_iter()
            .map(|(id, item)| Change {
                id,
                before: None,
                after: Some(item),
            })
            .collect();
        Commit::new(String::new(), Origin::default(), changes)
    }

    /// Replaces the item under `id`. Its owned items are not touched; add changes for them if
    /// the new state lists different ones.
    pub fn modify(board: &Board, id: &ItemId, after: BoardItem) -> Result<Commit, CommitError> {
        let before = board
            .item(id)
            .cloned()
            .ok_or(CommitError::NoSuchItem { id: *id })?;
        Ok(Commit::new(
            String::new(),
            Origin::default(),
            vec![Change {
                id: *id,
                before: Some(before),
                after: Some(after),
            }],
        ))
    }

    /// Removes the item and, recursively, everything it owns (a footprint's pads, fields and
    /// children), and records where each removed top-level item sits. Owned IDs the board
    /// doesn't hold are skipped.
    ///
    /// Like `BOARD_COMMIT` (`CHT_REMOVE` calls `parentGroup->RemoveItem`), it also drops each
    /// removed item from the groups, generators and constraints that name it, as `modify`
    /// changes, so the inverse restores the membership. That covers the raw nodes inside a
    /// removed footprint too. A group left with no members stays, as in KiCad's commit. A
    /// hand-built commit gets no such changes, and `apply` refuses it while a member is
    /// still named.
    pub fn remove(board: &Board, id: &ItemId) -> Result<Commit, CommitError> {
        Commit::remove_many(board, std::slice::from_ref(id))
    }

    /// Removes several items in one commit, each with what it owns. Every removed top-level
    /// item records its place, and a revert puts them back in ascending order of index, so the
    /// board comes back as it was. An ID listed twice, an item that another listed item owns,
    /// and a group, generator or constraint that names several removed items are each handled
    /// once. The other rules are those of [`Commit::remove`].
    pub fn remove_many(board: &Board, ids: &[ItemId]) -> Result<Commit, CommitError> {
        if let Some(missing) = ids.iter().find(|id| board.item(id).is_none()) {
            return Err(CommitError::NoSuchItem { id: *missing });
        }
        let mut order = Vec::new();
        let mut seen = HashSet::new();
        let mut stack: Vec<ItemId> = ids.iter().rev().copied().collect();
        while let Some(next) = stack.pop() {
            if !seen.insert(next) {
                continue;
            }
            let Some(item) = board.item(&next) else {
                continue;
            };
            order.push(next);
            stack.extend(Board::referenced_ids(item).into_iter().rev());
        }
        let mut changes: Vec<Change> = order
            .iter()
            .filter_map(|i| {
                board.item(i).map(|item| Change {
                    id: *i,
                    before: Some(item.clone()),
                    after: None,
                })
            })
            .collect();
        // What disappears. A constraint names items by file UUID: those of the removed items,
        // unless a remaining item still has the same one. A group or generator names items by
        // arena key: the removed keys. Both name the raw nodes inside removed footprints.
        let mut gone = Names {
            keys: order.iter().copied().collect(),
            files: order
                .iter()
                .filter_map(|i| board.item(i).and_then(BoardItem::file_uuid))
                .collect(),
        };
        let raw_gone: Vec<Kiid> = board
            .raw_item_owners()
            .into_iter()
            .filter(|(_, owner)| owner.is_some_and(|o| seen.contains(&o)))
            .map(|(uuid, _)| uuid)
            .collect();
        gone.files.extend(raw_gone.iter().copied());
        gone.keys.extend(raw_gone);
        for (i, item) in board.items() {
            if !seen.contains(i)
                && let Some(u) = item.file_uuid()
            {
                gone.files.remove(&u);
            }
        }
        for (i, item) in board.items() {
            if !seen.contains(i)
                && let Some(after) = without_members(item, &gone)
            {
                changes.push(Change {
                    id: *i,
                    before: Some(item.clone()),
                    after: Some(after),
                });
            }
        }
        let positions = board
            .children
            .iter()
            .enumerate()
            .filter_map(|(index, c)| match c {
                BoardChild::Item(i) if seen.contains(i) => Some((*i, index)),
                _ => None,
            })
            .collect();
        let mut commit = Commit::new(String::new(), Origin::default(), changes);
        commit.positions = positions;
        Ok(commit)
    }

    /// The commit that undoes this one: each change swapped, in reverse order. A removed
    /// top-level item returns to its recorded place.
    pub fn inverse(&self) -> Commit {
        Commit {
            message: self.message.clone(),
            origin: self.origin.clone(),
            changes: self
                .changes
                .iter()
                .rev()
                .map(|c| Change {
                    id: c.id,
                    before: c.after.clone(),
                    after: c.before.clone(),
                })
                .collect(),
            positions: self.positions.clone(),
        }
    }
}

/// Items that only a footprint can own: they are never top-level.
fn needs_owner(item: &BoardItem) -> bool {
    matches!(item, BoardItem::Pad(_) | BoardItem::Field(_))
}

/// Applies every change, or none. First each `before` is checked against the board. Then the
/// changes are made and the result is checked: every ID an owner lists exists, no item is left
/// without an owner, and every group, generator or constraint member resolves. When any check
/// fails the board is put back and the error names the item.
///
/// An added item that no footprint lists becomes top-level, at its recorded place when the
/// commit has one and at the end of `children` otherwise.
pub fn apply(board: &mut Board, commit: &Commit) -> Result<(), CommitError> {
    let mut changed = HashSet::new();
    for change in &commit.changes {
        if !changed.insert(change.id) {
            return Err(CommitError::DuplicateChange { id: change.id });
        }
        if change.before.is_none() && change.after.is_none() {
            return Err(CommitError::EmptyChange { id: change.id });
        }
        if board.item(&change.id) != change.before.as_ref() {
            return Err(CommitError::StaleBefore { id: change.id });
        }
    }

    // A commit that only modifies items, each keeping what it owns, the members it names and
    // its UUIDs, can't break what the checks look for, so it needs none of the board-wide
    // work: a move or a rotation costs what the footprint costs.
    if commit.changes.iter().all(keeps_links) {
        for change in &commit.changes {
            if let Some(after) = &change.after {
                board.replace_item(&change.id, after.clone());
            }
        }
        return Ok(());
    }

    // The top-level places of the items this removes, so a refusal can put them back.
    let removed: HashSet<ItemId> = commit
        .changes
        .iter()
        .filter(|c| c.after.is_none())
        .map(|c| c.id)
        .collect();
    let slots: Vec<(usize, BoardChild)> = board
        .children
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, BoardChild::Item(i) if removed.contains(i)))
        .map(|(index, c)| (index, c.clone()))
        .collect();
    let known_before = known_names(board);
    for change in &commit.changes {
        if let (_, Some(after)) = (&change.before, &change.after) {
            if change.before.is_some() {
                board.replace_item(&change.id, after.clone());
            } else if board.add_owned_item(change.id, after.clone()).is_err() {
                // Nothing is removed yet, so `children` is as it was.
                rollback(board, commit, Vec::new());
                return Err(CommitError::StaleBefore { id: change.id });
            }
        }
    }
    let gone: Vec<ItemId> = commit
        .changes
        .iter()
        .filter(|c| c.after.is_none())
        .map(|c| c.id)
        .collect();
    board.remove_items(&gone);

    match check(board, commit, &changed, &known_before) {
        Ok(top_level) => {
            insert_top_level(board, commit, top_level);
            Ok(())
        }
        Err(e) => {
            rollback(board, commit, slots);
            Err(e)
        }
    }
}

/// Whether a change modifies an item and keeps every link the checks follow: the IDs it owns,
/// the member UUIDs it names, its file UUID and the UUIDs of the raw nodes inside it.
fn keeps_links(change: &Change) -> bool {
    let (Some(before), Some(after)) = (&change.before, &change.after) else {
        return false;
    };
    Board::referenced_ids(before) == Board::referenced_ids(after)
        && Board::member_uuids(before) == Board::member_uuids(after)
        && before.file_uuid() == after.file_uuid()
        && Board::raw_uuids(before) == Board::raw_uuids(after)
}

/// Applies the inverse of `commit` with the same checks as [`apply`].
pub fn revert(board: &mut Board, commit: &Commit) -> Result<(), CommitError> {
    apply(board, &commit.inverse())
}

/// Puts the board back as it was before a refused commit: every changed item to its before
/// state, and the removed top-level items to their places.
fn rollback(board: &mut Board, commit: &Commit, slots: Vec<(usize, BoardChild)>) {
    for change in &commit.changes {
        board.remove_owned_item(&change.id);
    }
    for change in &commit.changes {
        if let Some(before) = &change.before {
            // The ID was just emptied, so this can't clash.
            let _ = board.add_owned_item(change.id, before.clone());
        }
    }
    // Ascending, so each lands where it was.
    for (index, child) in slots {
        let at = index.min(board.children.len());
        board.children.insert(at, child);
    }
}

/// Checks the board as the commit left it. Gives the added items that become top-level.
fn check(
    board: &Board,
    commit: &Commit,
    changed: &HashSet<ItemId>,
    known_before: &Names,
) -> Result<Vec<ItemId>, CommitError> {
    let mut owners: HashMap<ItemId, ItemId> = HashMap::new();
    for (owner, item) in board.items() {
        for id in Board::referenced_ids(item) {
            if owners.insert(id, *owner).is_some()
                && (changed.contains(&id) || changed.contains(owner))
            {
                return Err(CommitError::DoubleOwner { id });
            }
        }
    }
    for (id, owner) in &owners {
        if board.item(id).is_none() && (changed.contains(id) || changed.contains(owner)) {
            return Err(CommitError::MissingReference {
                owner: *owner,
                id: *id,
            });
        }
    }

    let top: HashSet<ItemId> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(i) => Some(*i),
            BoardChild::Raw(_) => None,
        })
        .collect();
    // An owned item is written by its owner; listed in `children` too, it would be written
    // twice.
    for (id, owner) in &owners {
        if top.contains(id) && (changed.contains(id) || changed.contains(owner)) {
            return Err(CommitError::DoubleOwner { id: *id });
        }
    }

    let mut top_level = Vec::new();
    for change in &commit.changes {
        if let Some(before) = &change.before {
            for id in Board::referenced_ids(before) {
                if board.item(&id).is_some() && !owners.contains_key(&id) && !top.contains(&id) {
                    return Err(CommitError::Orphaned {
                        id,
                        former_owner: change.id,
                    });
                }
            }
        }
        if let Some(after) = &change.after
            && change.before.is_none()
            && !owners.contains_key(&change.id)
        {
            if needs_owner(after) {
                return Err(CommitError::NoOwner { id: change.id });
            }
            top_level.push(change.id);
        }
    }

    check_members(board, commit, known_before)?;
    Ok(top_level)
}

/// What members can name. A group or generator member is an arena key, as the reader
/// resolves it, and a constraint member a file UUID; either can be a raw node's UUID.
struct Names {
    keys: HashSet<Kiid>,
    files: HashSet<Kiid>,
}

impl Names {
    fn contains(&self, member: &Member) -> bool {
        match member {
            Member::Key(k) => self.keys.contains(k),
            Member::File(u) => self.files.contains(u),
        }
    }
}

/// A member as its item names it.
#[derive(Clone, Copy, PartialEq)]
enum Member {
    /// A group's or a generator's: the arena key of the item.
    Key(Kiid),
    /// A constraint's: the file UUID of the item.
    File(Kiid),
}

impl Member {
    fn id(self) -> Kiid {
        match self {
            Member::Key(k) | Member::File(k) => k,
        }
    }
}

fn members(item: &BoardItem) -> Vec<Member> {
    let ids = Board::member_uuids(item);
    if matches!(item, BoardItem::Constraint(_)) {
        ids.into_iter().map(Member::File).collect()
    } else {
        ids.into_iter().map(Member::Key).collect()
    }
}

/// What members can name on `board`: the arena keys and file UUIDs of its items, and the UUIDs
/// of the raw nodes.
fn known_names(board: &Board) -> Names {
    let raw: Vec<Kiid> = board.raw_item_owners().into_keys().collect();
    let mut known = Names {
        keys: board.items().map(|(k, _)| *k).collect(),
        files: board.items().filter_map(|(_, i)| i.file_uuid()).collect(),
    };
    known.keys.extend(raw.iter().copied());
    known.files.extend(raw);
    known
}

/// Group and generator members name items by arena key, constraint members by file UUID. Each
/// must resolve to an item or to a raw node, as the reader accepts them. A member the commit
/// adds, or makes unresolvable, is refused; one that was dangling already is left alone. An
/// item or raw node the commit removes may not stay named by an item outside it.
fn check_members(board: &Board, commit: &Commit, known_before: &Names) -> Result<(), CommitError> {
    let known = known_names(board);
    for change in &commit.changes {
        let Some(after) = &change.after else {
            continue;
        };
        let was: Vec<Member> = change.before.as_ref().map(members).unwrap_or_default();
        for member in members(after) {
            let already_dangling = was.contains(&member) && !known_before.contains(&member);
            if !member.id().is_nil() && !known.contains(&member) && !already_dangling {
                return Err(CommitError::DanglingMember {
                    item: change.id,
                    uuid: member.id(),
                });
            }
        }
    }
    let gone = Names {
        keys: known_before.keys.difference(&known.keys).copied().collect(),
        files: known_before
            .files
            .difference(&known.files)
            .copied()
            .collect(),
    };
    if gone.keys.is_empty() && gone.files.is_empty() {
        return Ok(());
    }
    let changed: HashSet<ItemId> = commit.changes.iter().map(|c| c.id).collect();
    for (id, item) in board.items() {
        if !changed.contains(id) && members(item).iter().any(|m| gone.contains(m)) {
            let removed = commit
                .changes
                .iter()
                .find(|c| c.after.is_none())
                .map(|c| c.id)
                .unwrap_or(*id);
            return Err(CommitError::StillReferenced {
                id: removed,
                by: *id,
            });
        }
    }
    Ok(())
}

/// `item` with the members named in `gone` dropped, or `None` when it names none of them.
fn without_members(item: &BoardItem, gone: &Names) -> Option<BoardItem> {
    if !members(item).iter().any(|m| gone.contains(m)) {
        return None;
    }
    let mut item = item.clone();
    match &mut item {
        BoardItem::Group(g) => g.members.retain(|k| !gone.keys.contains(k)),
        BoardItem::Generator(g) => g.members.retain(|k| !gone.keys.contains(k)),
        BoardItem::Constraint(c) => c.members.retain(|m| !gone.files.contains(&m.item)),
        _ => return None,
    }
    Some(item)
}

fn insert_top_level(board: &mut Board, commit: &Commit, top_level: Vec<ItemId>) {
    let mut placed: Vec<(usize, ItemId)> = Vec::new();
    for id in top_level {
        match commit.positions.iter().find(|(i, _)| *i == id) {
            Some((_, index)) => placed.push((*index, id)),
            None => board.children.push(BoardChild::Item(id)),
        }
    }
    placed.sort();
    for (index, id) in placed {
        let at = index.min(board.children.len());
        board.children.insert(at, BoardChild::Item(id));
    }
}
