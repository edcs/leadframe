// Ported from KiCad: pcbnew/pcb_field.h, pcbnew/pcb_field.cpp (PCB_FIELD, GetName), common/template_fieldnames.cpp (GetDefaultFieldName, GetUserFieldName), include/template_fieldnames.h (FIELD_T) @ 2608f6001b
// Deliberate differences: a field is a footprint text plus its identity; the name is kept untranslated, as a file writes it.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::pcb_text::Text;

/// `FIELD_T`, for the fields a footprint can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldId {
    User,
    Reference,
    Value,
    Footprint,
    Datasheet,
    Description,
}

impl FieldId {
    /// `GetDefaultFieldName( id, UNTRANSLATED )` for a mandatory field.
    pub fn default_name(self) -> Option<&'static str> {
        match self {
            FieldId::User => None,
            FieldId::Reference => Some("Reference"),
            FieldId::Value => Some("Value"),
            FieldId::Footprint => Some("Footprint"),
            FieldId::Datasheet => Some("Datasheet"),
            FieldId::Description => Some("Description"),
        }
    }
}

/// `GetUserFieldName( index, UNTRANSLATED )`.
pub fn user_field_name(index: usize) -> String {
    format!("Field{index}")
}

/// `PCB_FIELD`: a named text of a footprint, written as `(property "name" "text" ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub text: Text,
    pub id: FieldId,
    /// The name of a user field; mandatory fields take theirs from `id`.
    pub name: String,
    /// `m_ordinal`: the order user fields were added in.
    pub ordinal: i32,
}

impl Field {
    /// `PCB_FIELD::GetName( true )`, which is also `GetUntranslatedName`.
    pub fn name(&self) -> String {
        match self.id.default_name() {
            Some(name) if self.is_mandatory() => name.to_string(),
            _ if self.name.is_empty() => user_field_name(self.ordinal.max(0) as usize),
            _ => self.name.clone(),
        }
    }

    /// `IsMandatory`.
    pub fn is_mandatory(&self) -> bool {
        matches!(
            self.id,
            FieldId::Reference | FieldId::Value | FieldId::Datasheet | FieldId::Description
        )
    }

    /// Raw sub-nodes this item holds: none.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
