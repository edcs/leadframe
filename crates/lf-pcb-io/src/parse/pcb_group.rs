// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseGROUP, parseGROUP_members, parseCONSTRAINT, resolveGroups, resolveConstraints) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". `parseGROUP` and `parseCONSTRAINT` return the item, where KiCad queues it as a `GROUP_INFO` or `CONSTRAINT_INFO` and resolves the queue after the whole file is read; `resolve_groups` and `resolve_constraints` do that against the finished board. A member UUID that isn't a UUID reads as the nil UUID, where KiCad makes up a random one; neither names an item. A length constraint's value is converted to internal units when the constraint is read, and back when it is written, as KiCad does.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `group` and `constraint`, and the pass that resolves what they refer to.

use std::collections::{BTreeMap, HashMap};

use lf_board::{
    Board, BoardItem, Constraint, ConstraintAnchor, ConstraintMember, ConstraintType, Group,
    ItemId, Kiid, LibId,
};
use lf_sexpr::Node;

use super::header::{atom, bad, child_list, double, end, int};
use super::item_tokens::{maybe_absent_bool, parse_custom_property};
use crate::reader::ReadError;

/// `parseGROUP_members`: each token is the UUID of a member.
pub(crate) fn parse_members(args: &[Node], section: &str) -> Result<Vec<Kiid>, ReadError> {
    args.iter()
        .map(|a| {
            let text = atom(a).ok_or_else(|| bad(section, "expecting a member UUID"))?;
            Ok(Kiid::parse(text).unwrap_or_else(Kiid::nil))
        })
        .collect()
}

/// `parseGROUP`.
pub(crate) fn parse_group(node: &Node) -> Result<Group, ReadError> {
    let section = "group";
    let mut group = Group::default();
    let children = node.children();

    // The name and `locked` come first, then the lists.
    let mut at = 0;
    while let Some(child) = children.get(at) {
        match child {
            Node::Str(name) => group.name = name.clone(),
            Node::Symbol(s) if s == "locked" => group.locked = true,
            Node::List(_) => break,
            _ => return Err(bad(section, "expecting group name or locked")),
        }
        at += 1;
    }

    for child in &children[at..] {
        let (head, a) = child_list(child, section)?;
        match head {
            // From formats [20200811, 20231215), `id` was used instead of `uuid`.
            "id" | "uuid" => {
                group.uuid = match a.first().and_then(atom) {
                    Some(text) => Kiid::parse(text),
                    None => return Err(bad(section, "expecting a UUID")),
                };
                end(a, 1, section)?;
            }
            "lib_id" => {
                let name = a
                    .first()
                    .and_then(atom)
                    .ok_or_else(|| bad(section, "expecting symbol|number"))?;
                // Some symbol LIB_IDs have the '/' character escaped.
                let name = name.replace("{slash}", "/");
                let id = LibId::parse_strict(&name).map_err(|offset| {
                    match name[offset..].chars().next() {
                        Some(c) if offset < name.len() => bad(
                            section,
                            format!("Group library link {name} contains invalid character '{c}'"),
                        ),
                        _ => bad(section, "Invalid library ID"),
                    }
                })?;
                end(a, 1, section)?;
                if id.is_valid() {
                    group.lib_id = Some(id);
                }
            }
            "locked" => group.locked = maybe_absent_bool(child, true, section)?,
            "members" => group.members = parse_members(a, section)?,
            "custom_property" => parse_custom_property(a, &mut group.custom_properties, section)?,
            _ => return Err(bad(section, "expecting uuid, locked, lib_id, or members")),
        }
    }
    Ok(group)
}

/// `parseCONSTRAINT`.
pub(crate) fn parse_constraint(node: &Node) -> Result<Constraint, ReadError> {
    let section = "constraint";
    let mut constraint = Constraint::default();
    for child in node.children() {
        let (head, a) = child_list(child, section)?;
        match head {
            "type" => {
                let name = a
                    .first()
                    .and_then(atom)
                    .ok_or_else(|| bad(section, "expecting a constraint type"))?;
                constraint.constraint_type = ConstraintType::from_token(name);
                end(a, 1, section)?;
            }
            "uuid" => {
                constraint.uuid = match a.first().and_then(atom) {
                    Some(text) => Kiid::parse(text),
                    None => return Err(bad(section, "expecting a UUID")),
                };
                end(a, 1, section)?;
            }
            "members" => {
                for member in a {
                    let (name, m) = child_list(member, section)?;
                    if name != "member" {
                        return Err(bad(section, "expecting member"));
                    }
                    let item = m
                        .first()
                        .and_then(atom)
                        .map(|t| Kiid::parse(t).unwrap_or_else(Kiid::nil))
                        .ok_or_else(|| bad(section, "expecting a member UUID"))?;
                    let anchor = ConstraintAnchor::from_token(
                        m.get(1)
                            .and_then(atom)
                            .ok_or_else(|| bad(section, "expecting an anchor"))?,
                    );
                    // Only a vertex may carry an ordinal, and then it is optional.
                    let mut index = -1;
                    if anchor == ConstraintAnchor::Vertex {
                        if let Some(n) = m.get(2) {
                            if !matches!(n, Node::Number(_)) {
                                return Err(bad(section, "expecting vertex index"));
                            }
                            index = int(Some(n), section, "vertex index")?;
                            end(m, 3, section)?;
                        }
                    } else {
                        end(m, 2, section)?;
                    }
                    constraint.members.push(ConstraintMember {
                        item,
                        anchor,
                        index,
                    });
                }
            }
            "value" => {
                constraint.value = Some(double(a.first(), section, "value")?);
                end(a, 1, section)?;
            }
            "driving" => {
                constraint.driving = super::item_tokens::parse_bool(a, section)?;
            }
            "custom_property" => {
                parse_custom_property(a, &mut constraint.custom_properties, section)?;
            }
            _ => {
                return Err(bad(
                    section,
                    "expecting type, uuid, members, value, or driving",
                ));
            }
        }
    }
    // The value is written in mm for length and radius types; convert back to IU now that
    // the type is known.
    if let Some(value) = &mut constraint.value
        && constraint.constraint_type.value_is_length()
    {
        *value *= lf_geom::IU_PER_MM;
    }
    Ok(constraint)
}

/// Where each item of the board lives: the footprint that owns it, or none for a top-level
/// item.
fn owners(board: &Board) -> HashMap<ItemId, Option<ItemId>> {
    let mut owner: HashMap<ItemId, Option<ItemId>> = HashMap::new();
    for (key, item) in board.items() {
        if let BoardItem::Footprint(fp) = item {
            let kids = fp
                .fields
                .iter()
                .chain(&fp.drawings)
                .chain(&fp.pads)
                .chain(&fp.zones)
                .chain(&fp.points)
                .chain(&fp.groups)
                .chain(&fp.constraints);
            for kid in kids {
                owner.insert(*kid, Some(*key));
            }
        }
    }
    for (key, _) in board.items() {
        owner.entry(*key).or_insert(None);
    }
    owner
}

/// The groups and generators of the board and its footprints, in the order `resolveGroups`
/// visits them: groups first, then generators, each in file order.
fn group_like(board: &Board) -> Vec<ItemId> {
    let mut groups = Vec::new();
    let mut generators = Vec::new();
    let mut note = |key: &ItemId, item: &BoardItem| match item {
        BoardItem::Group(_) => groups.push(*key),
        BoardItem::Generator(_) => generators.push(*key),
        _ => {}
    };
    for child in &board.children {
        if let lf_board::BoardChild::Item(key) = child
            && let Some(item) = board.item(key)
        {
            note(key, item);
            if let BoardItem::Footprint(fp) = item {
                for kid in &fp.groups {
                    if let Some(item) = board.item(kid) {
                        note(kid, item);
                    }
                }
            }
        }
    }
    groups.extend(generators);
    groups
}

/// `resolveGroups`: every member UUID is looked up, and one that names no item of the group's
/// own footprint (or, for a group on the board, no item outside every footprint) is dropped.
/// An item belongs to one group, so a later group takes a member from an earlier one. A
/// generator whose layer follows its members takes the layer of a track among them.
pub(crate) fn resolve_groups(board: &mut Board) {
    let mut owner = owners(board);
    // An item kept as a raw node has no arena key, so its UUID stands in for one.
    let raw = board.raw_item_owners();
    for (uuid, scope) in &raw {
        owner.entry(*uuid).or_insert(*scope);
    }
    let order = group_like(board);

    // Resolve each member list to arena keys, in `resolveGroups`' order.
    let mut taken_by: HashMap<ItemId, ItemId> = HashMap::new();
    let mut resolved: HashMap<ItemId, Vec<ItemId>> = HashMap::new();
    for key in &order {
        let members = match board.item(key) {
            Some(BoardItem::Group(g)) => g.members.clone(),
            Some(BoardItem::Generator(g)) => g.members.clone(),
            _ => continue,
        };
        let group_key = *key;
        let mut kept: Vec<ItemId> = Vec::new();
        for uuid in &members {
            let Some(item) = board
                .resolve_uuid(uuid)
                .or_else(|| raw.contains_key(uuid).then_some(*uuid))
            else {
                continue;
            };
            if owner.get(&item) != owner.get(&group_key) {
                continue;
            }
            // A group isn't added to itself, or to a group it holds.
            if item == group_key || contains(&resolved, &item, &group_key) {
                continue;
            }
            // Items can only be in one group at a time.
            if let Some(previous) = taken_by.insert(item, group_key)
                && let Some(list) = resolved.get_mut(&previous)
            {
                list.retain(|k| *k != item);
            }
            if !kept.contains(&item) {
                kept.push(item);
            }
        }
        resolved.insert(group_key, kept);
    }

    // Write the resolved lists back as file UUIDs.
    for key in &order {
        let Some(list) = resolved.get(key) else {
            continue;
        };
        let uuids: Vec<Kiid> = list
            .iter()
            .map(|k| board.item(k).and_then(|i| i.file_uuid()).unwrap_or(*k))
            .collect();
        match board.item_mut(key) {
            Some(BoardItem::Group(g)) => g.members = uuids,
            Some(BoardItem::Generator(g)) => g.members = uuids,
            _ => {}
        }
    }

    // A generator whose layer follows its members takes the layer of a track among them.
    for key in &order {
        let layer = match board.item(key) {
            Some(BoardItem::Generator(g)) if g.kind.layer_follows_members() => resolved
                .get(key)
                .into_iter()
                .flatten()
                .find_map(|k| match board.item(k) {
                    Some(BoardItem::Track(t)) => Some(t.layer),
                    Some(BoardItem::Arc(a)) => Some(a.track.layer),
                    Some(BoardItem::Via(v)) => Some(v.layer()),
                    _ => None,
                }),
            _ => None,
        };
        if let (Some(layer), Some(BoardItem::Generator(g))) = (layer, board.item_mut(key)) {
            g.layer = layer;
        }
    }
}

/// Whether `group` (transitively) holds `item`.
fn contains(resolved: &HashMap<ItemId, Vec<ItemId>>, group: &ItemId, item: &ItemId) -> bool {
    let mut stack = vec![*group];
    let mut seen = Vec::new();
    while let Some(g) = stack.pop() {
        if seen.contains(&g) {
            continue;
        }
        seen.push(g);
        for member in resolved.get(&g).into_iter().flatten() {
            if member == item {
                return true;
            }
            stack.push(*member);
        }
    }
    false
}

/// `resolveConstraints`: a member whose item lies in a different footprint scope than the
/// constraint is dropped. One that no item answers to stays, dangling.
pub(crate) fn resolve_constraints(board: &mut Board) {
    let mut owner = owners(board);
    let raw = board.raw_item_owners();
    for (uuid, scope) in &raw {
        owner.entry(*uuid).or_insert(*scope);
    }
    let mut keys: Vec<ItemId> = Vec::new();
    for (key, item) in board.items() {
        if matches!(item, BoardItem::Constraint(_)) {
            keys.push(*key);
        }
    }
    let mut kept: BTreeMap<ItemId, Vec<ConstraintMember>> = BTreeMap::new();
    for key in &keys {
        let Some(BoardItem::Constraint(c)) = board.item(key) else {
            continue;
        };
        let scope = owner.get(key).copied().flatten();
        let members = c
            .members
            .iter()
            .filter(|m| {
                match board
                    .resolve_uuid(&m.item)
                    .or_else(|| raw.contains_key(&m.item).then_some(m.item))
                {
                    Some(item) => owner.get(&item).copied().flatten() == scope,
                    None => true,
                }
            })
            .copied()
            .collect();
        kept.insert(*key, members);
    }
    for (key, members) in kept {
        if let Some(BoardItem::Constraint(c)) = board.item_mut(&key) {
            c.members = members;
        }
    }
}
