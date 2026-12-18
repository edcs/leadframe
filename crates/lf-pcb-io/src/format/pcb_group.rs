// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_GROUP* ), format( const PCB_CONSTRAINT* )) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A group, a constraint or a member of a group without a UUID in the file writes none. A group written on its own, as on the clipboard, trusts its members, as KiCad does for a group that isn't on the board. Text for a replica (`write_board_transport`) keeps the members in the group's order, unsorted.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `group` and `constraint`.

use lf_board::{Board, BoardItem, Constraint, ConstraintAnchor, Group};
use lf_geom::{IU_PER_MM, format_double};
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_uuid};
use super::header::{boolean, list, sym, text};

/// The member UUIDs as text, sorted as `wxArrayString::Sort` does. Members are arena keys; a
/// save writes each member's file UUID, where a transport write keeps the key, and the order. With
/// `drop_dangling` and a board, a member no item has as its key is left out, as a group does;
/// a generator writes every member.
pub(super) fn sorted_member_ids(
    members: &[lf_board::Kiid],
    board: Option<&Board>,
    drop_dangling: bool,
) -> Vec<String> {
    let raw = if drop_dangling {
        board.map(Board::raw_item_owners).unwrap_or_default()
    } else {
        Default::default()
    };
    let transport = crate::writer::transport_ids();
    let mut ids: Vec<String> = members
        .iter()
        .filter(|m| {
            !drop_dangling || board.is_none_or(|b| b.member(m).is_some() || raw.contains_key(m))
        })
        .map(|m| {
            let file_uuid = board
                .filter(|_| !transport)
                .and_then(|b| b.member(m))
                .and_then(BoardItem::file_uuid);
            file_uuid.unwrap_or(*m).as_string()
        })
        .collect();
    if !crate::writer::replica_text() {
        ids.sort();
    }
    ids
}

/// `format( const PCB_GROUP* )`. `None` for a group with no members, which KiCad doesn't write.
pub(crate) fn format_group(group: &Group, board: Option<&Board>) -> Option<Node> {
    let ids = sorted_member_ids(&group.members, board, true);
    if ids.is_empty() {
        return None;
    }
    let mut items = vec![sym("group"), text(&group.name)];
    if let Some(uuid) = &group.uuid {
        items.push(format_uuid(uuid));
    }
    if group.locked {
        items.push(boolean("locked", true));
    }
    if let Some(lib_id) = &group.lib_id {
        items.push(list("lib_id", vec![text(&lib_id.format())]));
    }
    let mut members = vec![sym("members")];
    members.extend(ids.iter().map(|id| text(id)));
    items.push(Node::List(members));
    format_custom_properties(&group.custom_properties, &mut items);
    Some(Node::List(items))
}

/// `format( const PCB_CONSTRAINT* )`. `None` for a constraint with no members.
pub(crate) fn format_constraint(constraint: &Constraint) -> Option<Node> {
    if constraint.members.is_empty() {
        return None;
    }
    let mut items = vec![
        sym("constraint"),
        list("type", vec![sym(constraint.constraint_type.token())]),
    ];
    if let Some(uuid) = &constraint.uuid {
        items.push(format_uuid(uuid));
    }
    let mut members = vec![sym("members")];
    for member in &constraint.members {
        let mut m = vec![
            sym("member"),
            text(&member.item.as_string()),
            sym(member.anchor.token()),
        ];
        // Only a vertex carries an ordinal.
        if member.anchor == ConstraintAnchor::Vertex {
            m.push(Node::Number(member.index.to_string()));
        }
        members.push(Node::List(m));
    }
    items.push(Node::List(members));
    if let Some(mut value) = constraint.value {
        // Length and radius values are stored in IU but written in mm; angles are written as
        // they are.
        if constraint.constraint_type.value_is_length() {
            value /= IU_PER_MM;
        }
        items.push(list("value", vec![Node::Number(format_double(value))]));
    }
    if !constraint.driving {
        items.push(boolean("driving", false));
    }
    format_custom_properties(&constraint.custom_properties, &mut items);
    Some(Node::List(items))
}
