// Ported from KiCad: pcbnew/widgets/pcb_net_inspector_panel.cpp (PCB_NET_INSPECTOR_PANEL::onRenameSelectedNet, onDeleteSelectedNet), pcbnew/board.cpp (BOARD::Remove for a net, AllConnectedItems), pcbnew/generators/pcb_via_stitch.cpp (PCB_VIA_STITCH::GetProperties, boundNetName) @ 717864d
// Deliberate differences: KiCad's rename and delete aren't commits: they can't be undone and clients aren't told. Here each is one revision and one undo step, with its change set, and can go in a batch; an undone delete puts the net back at the end of the list, with its chain and terminal pads. The dialog takes the last part of the name and keeps the old path; here `name` is the whole new name, as the board holds it, so `/` in it is a path and isn't escaped, and the path can change. Renaming to the net's own name is refused, where the dialog closes without a change. Deleting a net that pads use doesn't ask first. KiCad doesn't refill zones; their fills are marked stale here, as for any edit that changes a zone. As in KiCad, locked items are renamed and cleared too, and the project's net class assignments by name are left as they are.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `rename_net` and `delete_net`: the net inspector's Rename Net and Delete Net.

use lf_board::{Board, BoardItem, GeneratorKind, GeneratorValue};
use lf_commit::Change;

use crate::command::Command;
use crate::error::ApiError;

/// What a net command changes: the items, and the board's net list.
#[derive(Debug, Default)]
pub struct StagedNetEdit {
    /// The items whose net changes, in ID order.
    pub changes: Vec<Change>,
    /// The net renamed, from its old name to its new one.
    pub renamed: Vec<(String, String)>,
    /// The net taken off the board.
    pub removed: Vec<String>,
}

/// The net named `net`, which must be on the board.
fn existing<'a>(board: &Board, net: &'a str) -> Result<&'a str, ApiError> {
    if net.is_empty() {
        return Err(ApiError::invalid("give the net's name in `net`"));
    }
    match board.find_net(net) {
        Some(_) => Ok(net),
        None => Err(ApiError::not_found(format!("no net is named {net:?}"))),
    }
}

/// Each item `edit` changes, in ID order: `AllConnectedItems` and anything else that names a
/// net.
fn changes(board: &Board, edit: impl Fn(&BoardItem) -> Option<BoardItem>) -> Vec<Change> {
    let mut changes: Vec<Change> = board
        .items_unordered()
        .filter_map(|(id, item)| {
            edit(item).map(|after| Change {
                id: *id,
                before: Some(item.clone()),
                after: Some(after),
            })
        })
        .collect();
    changes.sort_by_key(|c| c.id);
    changes
}

/// The item on `net`, moved to `to`, or `None` when it isn't on `net`.
fn on_net(item: &BoardItem, net: &str, to: Option<&str>) -> Option<BoardItem> {
    if item.net() != Some(net) {
        return None;
    }
    let mut after = item.clone();
    after.set_net(to.map(str::to_string));
    Some(after)
}

/// A via stitching area that names `net`, naming `to`. KiCad binds the area to the net itself
/// and writes the bound net's name, so a rename reaches it; once the net is deleted it keeps
/// the name it had.
fn stitch_renamed(item: &BoardItem, net: &str, to: &str) -> Option<BoardItem> {
    let BoardItem::Generator(g) = item else {
        return None;
    };
    if g.kind != GeneratorKind::ViaStitch {
        return None;
    }
    let names = |v: Option<&GeneratorValue>| matches!(v, Some(GeneratorValue::Text(t)) if t == net);
    let keys: Vec<&str> = ["net_name", "guarded_net_name"]
        .into_iter()
        .filter(|k| names(g.properties.get(*k)))
        .collect();
    if keys.is_empty() {
        return None;
    }
    let mut after = g.clone();
    for key in keys {
        after
            .properties
            .insert(key.to_string(), GeneratorValue::Text(to.to_string()));
    }
    Some(BoardItem::Generator(after))
}

/// The changes `rename_net` makes (`onRenameSelectedNet`), staged off the board.
pub fn stage_rename_net(board: &Board, command: &Command) -> Result<StagedNetEdit, ApiError> {
    let Command::RenameNet { net, name } = command else {
        return Err(ApiError::internal(format!(
            "{} is not rename_net",
            command.name()
        )));
    };
    let net = existing(board, net)?;
    // KiCad refuses an empty short name, and looks for the short name and the full name.
    let short = name.rsplit('/').next().unwrap_or(name);
    if short.is_empty() {
        return Err(ApiError::invalid("net name cannot be empty"));
    }
    if board.find_net(name).is_some() || board.find_net(short).is_some() {
        let taken = if board.find_net(name).is_some() {
            name.as_str()
        } else {
            short
        };
        return Err(ApiError::invalid(format!(
            "net name {taken:?} is already in use"
        )));
    }
    let changes = changes(board, |item| {
        on_net(item, net, Some(name)).or_else(|| stitch_renamed(item, net, name))
    });
    Ok(StagedNetEdit {
        changes,
        renamed: vec![(net.to_string(), name.clone())],
        removed: Vec::new(),
    })
}

/// The changes `delete_net` makes (`onDeleteSelectedNet`, through `BOARD::Remove`), staged off
/// the board.
pub fn stage_delete_net(board: &Board, command: &Command) -> Result<StagedNetEdit, ApiError> {
    let Command::DeleteNet { net } = command else {
        return Err(ApiError::internal(format!(
            "{} is not delete_net",
            command.name()
        )));
    };
    let net = existing(board, net)?;
    let changes = changes(board, |item| on_net(item, net, None));
    Ok(StagedNetEdit {
        changes,
        renamed: Vec::new(),
        removed: vec![net.to_string()],
    })
}

/// Whether the command is one of these.
pub fn is_net_command(command: &Command) -> bool {
    matches!(
        command,
        Command::RenameNet { .. } | Command::DeleteNet { .. }
    )
}

/// The net command's changes.
pub fn stage_net_command(board: &Board, command: &Command) -> Result<StagedNetEdit, ApiError> {
    match command {
        Command::RenameNet { .. } => stage_rename_net(board, command),
        _ => stage_delete_net(board, command),
    }
}
