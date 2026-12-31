// Ported from KiCad: common/commit.cpp, pcbnew/board_commit.cpp @ 97647cd
// Deliberate differences: COMMIT stages items by pointer and BOARD_COMMIT pushes them through the editor frame, the view and the connectivity; here a commit is a list of before and after states of arena items, applied to the board model alone. KiCad's undo list (PICKED_ITEMS_LIST) becomes the inverse commit. A footprint's pads and children are changes of their own, as the arena holds them as separate items. A commit can also rename, add and remove nets, so that the net inspector's rename and delete, which KiCad makes outside any commit, can be undone. A commit can also change the board's setup and the project's settings, which KiCad's Board Setup dialog changes outside the undo history, so that they can be undone too.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeSet, HashSet};
use std::fmt;

use lf_board::{Board, BoardChild, BoardEmbedded, BoardItem, BoardSetup, ItemId, Kiid, NetInfo};
use rustc_hash::FxHashSet;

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

/// A change to the board's setup or the project's settings, each as its state before and after.
/// The board's pairs are applied with the commit's items; the project's is the caller's to apply,
/// as the project isn't part of the board: it is the project's whole settings tree
/// (`lf_project::ProjectFile::settings`).
#[derive(Debug, Clone, PartialEq)]
pub struct SetupChange {
    pub board: Option<(Box<BoardSetup>, Box<BoardSetup>)>,
    pub project: Option<(Box<serde_json::Value>, Box<serde_json::Value>)>,
    pub embedded: Option<(Box<BoardEmbedded>, Box<BoardEmbedded>)>,
}

impl SetupChange {
    /// The change that undoes this one: each pair swapped.
    pub fn inverse(&self) -> SetupChange {
        SetupChange {
            board: self.board.as_ref().map(|(a, b)| (b.clone(), a.clone())),
            project: self.project.as_ref().map(|(a, b)| (b.clone(), a.clone())),
            embedded: self.embedded.as_ref().map(|(a, b)| (b.clone(), a.clone())),
        }
    }

    /// Whether it changes nothing: no pair, or each pair the same before and after.
    pub fn is_empty(&self) -> bool {
        self.board.as_ref().is_none_or(|(a, b)| a == b)
            && self.project.as_ref().is_none_or(|(a, b)| a == b)
            && self.embedded.as_ref().is_none_or(|(a, b)| a == b)
    }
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
    /// Nets the board lacks that the commit adds, at the end of `Board::nets` in this order,
    /// before its items change, so an item can name them. A revert takes them off again.
    pub nets_added: Vec<String>,
    /// Nets the commit takes off the board after its items change: deleted nets, or an
    /// inverse's, the nets the commit it undoes added.
    pub nets_removed: Vec<String>,
    /// Nets the commit renames, each from its old name to its new one, in this order, before
    /// any net is added and before its items change. A net keeps its place in the list. A
    /// revert renames them back, in reverse order.
    pub nets_renamed: Vec<(String, String)>,
    /// The nets `nets_removed` takes off, as the board held them, so the inverse puts each
    /// back with its chain and terminal pads.
    removed_nets: Vec<NetInfo>,
    /// The change to the board's setup and the project's settings, if any. The board's setup
    /// changes after the items, and before them in an undo or a revert.
    pub setup: Option<SetupChange>,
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
    /// The net `from` can't be renamed to `to`: the board has no net `from`, or already has
    /// one named `to`.
    NetRename { from: String, to: String },
    /// The board's setup is not what the commit's setup change expects.
    StaleSetup,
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
            CommitError::NetRename { from, to } => {
                write!(f, "net {from:?} can't be renamed to {to:?}")
            }
            CommitError::StaleSetup => {
                write!(
                    f,
                    "the board's setup is not as the commit expects; the board has changed"
                )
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
            nets_added: Vec::new(),
            nets_removed: Vec::new(),
            nets_renamed: Vec::new(),
            removed_nets: Vec::new(),
            setup: None,
        }
    }

    /// The same commit, changing the board's setup or the project's settings too. A change
    /// that changes nothing is dropped.
    pub fn with_setup(mut self, setup: SetupChange) -> Commit {
        self.setup = (!setup.is_empty()).then_some(setup);
        self
    }

    /// The same commit, adding these nets before its items change.
    pub fn with_nets_added(mut self, nets: Vec<String>) -> Commit {
        self.nets_added = nets;
        self
    }

    /// The same commit, taking these nets off `board` after its items change. Each is
    /// recorded as `board` holds it now, so the inverse puts it back as it was.
    pub fn with_nets_removed(mut self, board: &Board, nets: Vec<String>) -> Commit {
        self.removed_nets = nets
            .iter()
            .filter_map(|name| board.find_net(name).map(|i| board.nets[i].clone()))
            .collect();
        self.nets_removed = nets;
        self
    }

    /// The same commit, renaming these nets, each from its old name to its new one, before
    /// its items change.
    pub fn with_nets_renamed(mut self, nets: Vec<(String, String)>) -> Commit {
        self.nets_renamed = nets;
        self
    }

    /// Whether the commit changes nothing: no item, no net and no setup.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
            && self.nets_added.is_empty()
            && self.nets_removed.is_empty()
            && self.nets_renamed.is_empty()
            && self.setup.as_ref().is_none_or(SetupChange::is_empty)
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
    /// removed item from the groups and generators that name it, as `modify` changes, so the
    /// inverse restores the membership. That covers the raw nodes inside a removed footprint
    /// too. A group left with no members stays, as in KiCad's commit. A constraint isn't a
    /// parent group: KiCad's commit leaves it naming the removed item, dangling, as a board
    /// file may (`resolveConstraints` keeps such a member), so it is left as it is. A
    /// hand-built commit gets no such changes, and `apply` refuses it while a group or
    /// generator still names a removed item.
    pub fn remove(board: &Board, id: &ItemId) -> Result<Commit, CommitError> {
        Commit::remove_many(board, std::slice::from_ref(id))
    }

    /// Removes several items in one commit, each with what it owns. Every removed top-level
    /// item records its place, and a revert puts them back in ascending order of index, so the
    /// board comes back as it was. An ID listed twice, an item that another listed item owns,
    /// and a group, generator or constraint that names several removed items are each handled
    /// once. The other rules are those of [`Commit::remove`].
    pub fn remove_many(board: &Board, ids: &[ItemId]) -> Result<Commit, CommitError> {
        let changes = Commit::removal_changes(board, ids)?;
        Ok(Commit::new(String::new(), Origin::default(), changes).with_places(board))
    }

    /// The changes of [`Commit::remove_many`], without the places of the removed items: for a
    /// caller that joins them with other changes and records the places once, with
    /// [`Commit::with_places`], on the whole commit.
    ///
    /// A generator that `RequiresMembers` (a tuning pattern or a microvia stack) and that the
    /// removal leaves with none goes too, as `BOARD_COMMIT::Push` removes it.
    pub fn removal_changes(board: &Board, ids: &[ItemId]) -> Result<Vec<Change>, CommitError> {
        let mut ids = ids.to_vec();
        loop {
            let changes = Commit::removal_changes_once(board, &ids)?;
            let emptied: Vec<ItemId> = changes
                .iter()
                .filter(|c| {
                    matches!(&c.after, Some(BoardItem::Generator(g))
                        if g.kind.requires_members() && g.members.is_empty())
                })
                .map(|c| c.id)
                .collect();
            if emptied.is_empty() {
                return Ok(changes);
            }
            ids.extend(emptied);
        }
    }

    /// The generators on the board that `RequiresMembers` and have none, in ID order:
    /// `BOARD_COMMIT::Push` removes them on every commit. A tuning pattern and a microvia stack
    /// require members. It walks only the board's generators, as KiCad walks `BOARD::m_generators`.
    pub fn orphaned_generators(board: &Board) -> Vec<ItemId> {
        board
            .generators()
            .filter(|(_, g)| g.kind.requires_members() && g.members.is_empty())
            .map(|(id, _)| *id)
            .collect()
    }

    /// [`Commit::removal_changes`] of `ids` alone.
    fn removal_changes_once(board: &Board, ids: &[ItemId]) -> Result<Vec<Change>, CommitError> {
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
        // What disappears from the groups and generators, which name items by arena key: the
        // removed keys, and the raw nodes inside removed footprints, unless a node with the same
        // UUID stays. Constraints, which name items by file UUID, are left as they are.
        let index = board.index();
        let mut gone: HashSet<Kiid> = order.iter().copied().collect();
        for item in order.iter().filter_map(|i| board.item(i)) {
            for uuid in Board::raw_uuids(item) {
                let holders = index.raw_holders(&uuid);
                if holders.iter().all(|h| h.is_some_and(|o| seen.contains(&o))) {
                    gone.insert(uuid);
                }
            }
        }
        // The groups and generators that name any of it, in ID order.
        let namers: BTreeSet<ItemId> = gone
            .iter()
            .flat_map(|k| index.named_by_key(k))
            .filter(|i| !seen.contains(i))
            .copied()
            .collect();
        for i in namers {
            if let Some(item) = board.item(&i)
                && let Some(after) = without_members(item, &gone)
            {
                changes.push(Change {
                    id: i,
                    before: Some(item.clone()),
                    after: Some(after),
                });
            }
        }
        Ok(changes)
    }

    /// The same commit, recording where each top-level item it removes sits in `children` on
    /// `board`, as the board is before the commit, so a revert puts it back there. An item
    /// that a change's before state owns (a footprint's pad) isn't top-level. Places already
    /// recorded are replaced.
    pub fn with_places(mut self, board: &Board) -> Commit {
        let owned: HashSet<ItemId> = self
            .changes
            .iter()
            .filter_map(|c| c.before.as_ref())
            .flat_map(Board::referenced_ids)
            .collect();
        let removed: Vec<ItemId> = self
            .changes
            .iter()
            .filter(|c| c.before.is_some() && c.after.is_none() && !owned.contains(&c.id))
            .map(|c| c.id)
            .collect();
        let seen: HashSet<ItemId> = removed.iter().copied().collect();
        self.positions = top_level_positions(board, &removed, &seen);
        self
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
            nets_added: self.nets_removed.clone(),
            nets_removed: self.nets_added.clone(),
            nets_renamed: self
                .nets_renamed
                .iter()
                .rev()
                .map(|(from, to)| (to.clone(), from.clone()))
                .collect(),
            removed_nets: self.removed_nets.clone(),
            setup: self.setup.as_ref().map(SetupChange::inverse),
        }
    }
}

/// Up to this many items, `children` is searched for each rather than passed over once with a
/// lookup of every child in a set, which costs more on a large board.
const FEW_IDS: usize = 8;

/// Where each removed top-level item sits in `children`, in order. Only the items asked for
/// can be top-level: what they own is listed by its owner.
fn top_level_positions(
    board: &Board,
    ids: &[ItemId],
    seen: &HashSet<ItemId>,
) -> Vec<(ItemId, usize)> {
    if ids.len() > FEW_IDS {
        return board
            .children
            .iter()
            .enumerate()
            .filter_map(|(index, c)| match c {
                BoardChild::Item(i) if seen.contains(i) => Some((*i, index)),
                _ => None,
            })
            .collect();
    }
    let mut asked = ids.to_vec();
    asked.sort();
    asked.dedup();
    let mut positions: Vec<(ItemId, usize)> = asked
        .into_iter()
        .filter_map(|i| board.child_position(&i).map(|index| (i, index)))
        .collect();
    positions.sort_by_key(|(_, index)| *index);
    positions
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
///
/// The commit's `nets_renamed` are renamed and its `nets_added` go on the board's net list
/// before the items change, and its `nets_removed` come off after them. The board's setup
/// changes last, once the items have; its `before` is checked first with the items'. (An undo
/// or a revert, [`restore`], changes the setup first, mirroring it.) The project's settings are
/// the caller's to change.
pub fn apply(board: &mut Board, commit: &Commit) -> Result<(), CommitError> {
    apply_checked(board, commit, false)
}

/// [`apply`] for a commit that puts back a state the board had, an undo's or a revert's: the
/// items it brings back may name members that no item has, as they did before (a constraint
/// keeps naming an item that went, and a file may name one it lacks), so a member that
/// doesn't resolve isn't refused. Every other check is made.
pub(crate) fn restore(board: &mut Board, commit: &Commit) -> Result<(), CommitError> {
    apply_checked(board, commit, true)
}

fn apply_checked(board: &mut Board, commit: &Commit, restoring: bool) -> Result<(), CommitError> {
    let board_setup = commit.setup.as_ref().and_then(|s| s.board.as_ref());
    if let Some((before, _)) = board_setup
        && board.setup() != with_board_symbols(board, before)
    {
        return Err(CommitError::StaleSetup);
    }
    let embedded = commit.setup.as_ref().and_then(|s| s.embedded.as_ref());
    if let Some((before, _)) = embedded
        && (board.embedded_fonts != before.fonts || board.embedded_files != before.files)
    {
        return Err(CommitError::StaleSetup);
    }
    // KiCad's layers panel removes the items on a dropped layer while the layer is still
    // there, then changes the layers. A commit that puts a state back mirrors that: the layers
    // come back first, then the items on them.
    if restoring && let Some((before, after)) = board_setup {
        board.set_setup(with_board_symbols(board, after));
        if let Err(e) = apply_items(board, commit, restoring) {
            board.set_setup(with_board_symbols(board, before));
            return Err(e);
        }
        if let Some((_, after)) = embedded {
            board.set_embedded((**after).clone());
        }
        return Ok(());
    }
    apply_items(board, commit, restoring)?;
    if let Some((_, after)) = board_setup {
        board.set_setup(with_board_symbols(board, after));
    }
    if let Some((_, after)) = embedded {
        board.set_embedded((**after).clone());
    }
    Ok(())
}

/// `setup` with the drill symbols the board's generated tables have assigned into its profile,
/// which are board settings no commit holds, as in KiCad: a table rebuilt after a commit
/// assigns them, and an undo neither checks nor takes them back.
fn with_board_symbols(board: &Board, setup: &BoardSetup) -> BoardSetup {
    let mut setup = setup.clone();
    setup
        .design_settings
        .drill_symbol_profile
        .assignments
        .clone_from(&board.design_settings.drill_symbol_profile.assignments);
    setup
}

fn apply_items(board: &mut Board, commit: &Commit, restoring: bool) -> Result<(), CommitError> {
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

    // The renames and the new nets come first, so the items can name them; a refusal takes
    // them back.
    rename_nets(board, &commit.nets_renamed)?;
    let added_nets = add_nets(board, &commit.nets_added, &commit.removed_nets);
    let undo_nets = |board: &mut Board| {
        remove_nets(board, &added_nets);
        unrename_nets(board, &commit.nets_renamed);
    };

    // A commit that only modifies items, each keeping what it owns, the members it names and
    // its UUIDs, can't break what the checks look for, so it needs none of the board-wide
    // work: a move or a rotation costs what the footprint costs.
    if commit.changes.iter().all(keeps_links) {
        for change in &commit.changes {
            if let Some(after) = &change.after {
                board.replace_item(&change.id, after.clone());
            }
        }
        remove_nets(board, &commit.nets_removed);
        return Ok(());
    }

    // The top-level places of the items this removes, so a refusal can put them back.
    let removed: HashSet<ItemId> = commit
        .changes
        .iter()
        .filter(|c| c.after.is_none())
        .map(|c| c.id)
        .collect();
    let slots: Vec<(usize, BoardChild)> = if removed.len() <= FEW_IDS {
        let mut slots: Vec<(usize, BoardChild)> = removed
            .iter()
            .filter_map(|i| board.child_position(i).map(|at| (at, BoardChild::Item(*i))))
            .collect();
        slots.sort_by_key(|(at, _)| *at);
        slots
    } else {
        board
            .children
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c, BoardChild::Item(i) if removed.contains(i)))
            .map(|(index, c)| (index, c.clone()))
            .collect()
    };
    let dangling_before = dangling_members(board, commit);
    for change in &commit.changes {
        if let (_, Some(after)) = (&change.before, &change.after) {
            if change.before.is_some() {
                board.replace_item(&change.id, after.clone());
            } else if board.add_owned_item(change.id, after.clone()).is_err() {
                // Nothing is removed yet, so `children` is as it was.
                rollback(board, commit, Vec::new());
                undo_nets(board);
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

    match check(board, commit, &dangling_before, restoring) {
        Ok(top_level) => {
            insert_top_level(board, commit, top_level);
            remove_nets(board, &commit.nets_removed);
            Ok(())
        }
        Err(e) => {
            rollback(board, commit, slots);
            undo_nets(board);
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

/// Adds the nets of `names` the board lacks, at the end of its list, and gives those it added.
/// A net `kept` holds goes back as it is there; any other is new.
fn add_nets(board: &mut Board, names: &[String], kept: &[NetInfo]) -> Vec<String> {
    let mut added = Vec::new();
    for name in names {
        if !name.is_empty() && board.find_net(name).is_none() {
            match kept.iter().find(|n| n.name == *name) {
                Some(net) => board.nets.push(net.clone()),
                None => {
                    board.find_or_add_net(name);
                }
            }
            added.push(name.clone());
        }
    }
    added
}

/// Renames the nets in order, each in its place in the list. Refused, with the board as it
/// was, when a net to rename is missing or its new name is taken.
fn rename_nets(board: &mut Board, renames: &[(String, String)]) -> Result<(), CommitError> {
    for (done, (from, to)) in renames.iter().enumerate() {
        let at = board.find_net(from);
        match at {
            Some(i) if !to.is_empty() && board.find_net(to).is_none() => {
                board.nets[i].name = to.clone();
            }
            _ => {
                unrename_nets(board, &renames[..done]);
                return Err(CommitError::NetRename {
                    from: from.clone(),
                    to: to.clone(),
                });
            }
        }
    }
    Ok(())
}

/// Takes back renames that [`rename_nets`] made, last first.
fn unrename_nets(board: &mut Board, renames: &[(String, String)]) {
    for (from, to) in renames.iter().rev() {
        if let Some(i) = board.find_net(to) {
            board.nets[i].name = from.clone();
        }
    }
}

/// Takes the nets of `names` off the board's list.
fn remove_nets(board: &mut Board, names: &[String]) {
    if !names.is_empty() {
        board.nets.retain(|net| !names.contains(&net.name));
    }
}

/// Applies the inverse of `commit` with the checks of [`restore`].
pub fn revert(board: &mut Board, commit: &Commit) -> Result<(), CommitError> {
    restore(board, &commit.inverse())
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
///
/// Only what the commit touched is looked at, through the board's indices: each changed item
/// and what it owns or names, and the items that own or name it.
fn check(
    board: &Board,
    commit: &Commit,
    dangling_before: &HashSet<Member>,
    restoring: bool,
) -> Result<Vec<ItemId>, CommitError> {
    let index = board.index();
    let added: HashSet<ItemId> = commit
        .changes
        .iter()
        .filter(|c| c.before.is_none())
        .map(|c| c.id)
        .collect();
    // Every owner and owned pair the commit touches: what each changed item lists now, and
    // the items that list a changed item.
    let mut pairs: Vec<(ItemId, ItemId)> = Vec::new();
    // Items on the board before the commit that an owner has just started to list.
    let mut newly_listed: HashSet<ItemId> = HashSet::new();
    for change in &commit.changes {
        if let Some(after) = &change.after {
            let listed = Board::referenced_ids(after);
            let before: FxHashSet<ItemId> = change
                .before
                .as_ref()
                .map(Board::referenced_ids)
                .unwrap_or_default()
                .into_iter()
                .collect();
            for id in &listed {
                if !before.contains(id) && !added.contains(id) {
                    newly_listed.insert(*id);
                }
            }
            pairs.extend(listed.into_iter().map(|id| (change.id, id)));
        }
        pairs.extend(index.listed_by(&change.id).iter().map(|o| (*o, change.id)));
    }
    for (_, id) in &pairs {
        if index.listed_by(id).len() > 1 {
            return Err(CommitError::DoubleOwner { id: *id });
        }
    }
    for (owner, id) in &pairs {
        if board.item(id).is_none() {
            return Err(CommitError::MissingReference {
                owner: *owner,
                id: *id,
            });
        }
    }
    // An owned item is written by its owner; listed in `children` too, it would be written
    // twice. Only an item that an owner has just started to list can be both: an added one
    // isn't in `children` yet.
    if !newly_listed.is_empty()
        && let Some(id) = board.children.iter().find_map(|c| match c {
            BoardChild::Item(i) if newly_listed.contains(i) => Some(*i),
            _ => None,
        })
    {
        return Err(CommitError::DoubleOwner { id });
    }

    let mut top_level = Vec::new();
    for change in &commit.changes {
        if let Some(before) = &change.before {
            // An item that was owned isn't in `children`, and a commit puts only added items
            // there, so one that nothing lists now is orphaned. One the item still lists is
            // listed.
            let kept: FxHashSet<ItemId> = change
                .after
                .as_ref()
                .map(Board::referenced_ids)
                .unwrap_or_default()
                .into_iter()
                .collect();
            for id in Board::referenced_ids(before) {
                if kept.contains(&id) {
                    continue;
                }
                if board.item(&id).is_some() && index.listed_by(&id).is_empty() {
                    return Err(CommitError::Orphaned {
                        id,
                        former_owner: change.id,
                    });
                }
            }
        }
        if let Some(after) = &change.after
            && change.before.is_none()
            && index.listed_by(&change.id).is_empty()
        {
            if needs_owner(after) {
                return Err(CommitError::NoOwner { id: change.id });
            }
            top_level.push(change.id);
        }
    }

    check_members(board, commit, dangling_before, restoring)?;
    Ok(top_level)
}

/// A member as its item names it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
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

/// Whether a member resolves on `board`: to an item's arena key or file UUID, as the member
/// names it, or to a raw node's UUID.
fn known(board: &Board, member: Member) -> bool {
    let index = board.index();
    match member {
        Member::Key(k) => board.item(&k).is_some() || !index.raw_holders(&k).is_empty(),
        Member::File(u) => {
            !index.with_file_uuid(&u).is_empty() || !index.raw_holders(&u).is_empty()
        }
    }
}

/// The members that a changed item names both before and after the commit and that don't
/// resolve on the board as it is before it.
fn dangling_members(board: &Board, commit: &Commit) -> HashSet<Member> {
    let mut dangling = HashSet::new();
    for change in &commit.changes {
        let (Some(before), Some(after)) = (&change.before, &change.after) else {
            continue;
        };
        let after = members(after);
        for member in members(before) {
            if after.contains(&member) && !known(board, member) {
                dangling.insert(member);
            }
        }
    }
    dangling
}

/// Group and generator members name items by arena key, constraint members by file UUID. Each
/// must resolve to an item or to a raw node, as the reader accepts them. A member the commit
/// adds, or makes unresolvable, is refused; one that was dangling already is left alone. An
/// item or raw node the commit removes may not stay named by an item outside it. A commit
/// `restoring` an earlier state may bring back members that don't resolve.
fn check_members(
    board: &Board,
    commit: &Commit,
    dangling_before: &HashSet<Member>,
    restoring: bool,
) -> Result<(), CommitError> {
    for change in &commit.changes {
        let Some(after) = &change.after else {
            continue;
        };
        let was: Vec<Member> = change.before.as_ref().map(members).unwrap_or_default();
        for member in members(after) {
            // A constraint may keep naming an item that goes, as in KiCad; see
            // [`Commit::remove`].
            let kept = matches!(member, Member::File(_)) || dangling_before.contains(&member);
            let already_dangling = was.contains(&member) && kept;
            if !restoring && !member.id().is_nil() && !known(board, member) && !already_dangling {
                return Err(CommitError::DanglingMember {
                    item: change.id,
                    uuid: member.id(),
                });
            }
        }
    }
    // What no longer resolves for a group or generator can only be what a changed item held
    // before: the key of a removed item, or the UUID of a raw node it kept. A constraint may
    // go on naming it.
    let mut gone: HashSet<Kiid> = HashSet::new();
    for change in &commit.changes {
        let Some(before) = &change.before else {
            continue;
        };
        if change.after.is_none() && !known(board, Member::Key(change.id)) {
            gone.insert(change.id);
        }
        for u in Board::raw_uuids(before) {
            if !known(board, Member::Key(u)) {
                gone.insert(u);
            }
        }
    }
    if gone.is_empty() {
        return Ok(());
    }
    let index = board.index();
    let changed: HashSet<ItemId> = commit.changes.iter().map(|c| c.id).collect();
    let by = gone
        .iter()
        .flat_map(|k| index.named_by_key(k))
        .filter(|i| !changed.contains(i))
        .min();
    if let Some(by) = by {
        let removed = commit
            .changes
            .iter()
            .find(|c| c.after.is_none())
            .map_or(*by, |c| c.id);
        return Err(CommitError::StillReferenced {
            id: removed,
            by: *by,
        });
    }
    Ok(())
}

/// A group or generator with the members whose keys are in `gone` dropped, or `None` when it
/// names none of them or is something else.
fn without_members(item: &BoardItem, gone: &HashSet<Kiid>) -> Option<BoardItem> {
    let mut item = item.clone();
    let members = match &mut item {
        BoardItem::Group(g) => &mut g.members,
        BoardItem::Generator(g) => &mut g.members,
        _ => return None,
    };
    let had = members.len();
    members.retain(|k| !gone.contains(k));
    (members.len() != had).then_some(item)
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
