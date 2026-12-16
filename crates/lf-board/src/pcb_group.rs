// Ported from KiCad: pcbnew/pcb_group.h, pcbnew/pcb_group.cpp (PCB_GROUP), common/lib_id.cpp (LIB_ID::Parse without fixing, LIB_ID::Format, IsValid), common/eda_group.cpp (EDA_GROUP::AddItem) @ 2608f6001b
// Deliberate differences: a group lists its members by the UUID the file gave them, and finds the items through the board when it needs to, where KiCad holds pointers. A member that no item answers to is dropped when the file is read, as `resolveGroups` does, and again when the group is written for a board, as `format( const PCB_GROUP* )` does.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use crate::{Kiid, LibId};

/// `PCB_GROUP`: a named set of items, written as `(group ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub name: String,
    pub locked: bool,
    /// `m_designBlockLibId`, when it is valid: a design block the group was placed from.
    pub lib_id: Option<LibId>,
    /// The UUIDs of the members, as the file gave them.
    pub members: Vec<Kiid>,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Group {
    /// `PCB_GROUP( nullptr )`.
    fn default() -> Self {
        Group {
            uuid: None,
            name: String::new(),
            locked: false,
            lib_id: None,
            members: Vec::new(),
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Group {
    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

impl LibId {
    /// `LIB_ID::Parse( aId, false )`: the nickname is what comes before the first colon; the
    /// item name may not hold a character a library item can't. `Err` is the offset of the
    /// first bad character.
    pub fn parse_strict(id: &str) -> Result<LibId, usize> {
        // `GetLibIdForbiddenChars()`.
        const FORBIDDEN: &str = "<>\"\\:\t\n\r";
        let (nickname, item, base) = match id.find(':') {
            Some(i) => (&id[..i], &id[i + 1..], i + 1),
            None => ("", id, 0),
        };
        if let Some(at) = item.find(|c| FORBIDDEN.contains(c)) {
            return Err(base + at);
        }
        Ok(LibId {
            nickname: nickname.to_string(),
            item_name: item.to_string(),
        })
    }

    /// `LIB_ID::IsValid`.
    pub fn is_valid(&self) -> bool {
        !self.nickname.is_empty() && !self.item_name.is_empty()
    }
}
