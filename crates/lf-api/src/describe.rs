// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `describe_properties` over a board, with no workspace: the browser can call it too.

use lf_board::{Board, BoardItem, ItemId, PcbLayerId};
use lf_inspect::{Frame, KINDS, kind_name};
use lf_props::{PropValue, dynamic_at, properties_of, table_of, user_fields};

use crate::error::ApiError;
use crate::result::{PropertyInfo, PropertyList};

/// What to describe: a kind's properties, or one item's.
#[derive(Debug, Clone, Copy)]
pub enum Target<'a> {
    Kind(&'a str),
    Item(&'a ItemId, &'a BoardItem),
}

/// The subclass of a generator or a dimension, whose tables differ by subclass.
fn subtype(item: &BoardItem) -> Option<&'static str> {
    use lf_board::{DimensionKind, GeneratorKind};
    match item {
        BoardItem::Generator(g) => Some(match g.kind {
            GeneratorKind::ViaStack => "via_stack",
            GeneratorKind::ViaStitch => "via_stitch",
            GeneratorKind::TuningPattern => "tuning_pattern",
        }),
        BoardItem::Dimension(d) => Some(match d.kind {
            DimensionKind::Aligned => "aligned",
            DimensionKind::Orthogonal => "orthogonal",
            DimensionKind::Leader => "leader",
            DimensionKind::Center => "center",
            DimensionKind::Radial => "radial",
        }),
        _ => None,
    }
}

/// The properties of a kind or of an item, as `describe_properties` lists them. An unknown
/// kind is `invalid_argument`. A kind's `read_only` and layer choices are the class's; an
/// item's are for the item now, with its own layer among the choices.
pub fn describe_properties(board: &Board, target: Target) -> Result<PropertyList, ApiError> {
    let (kind, subtype, table, item) = match target {
        Target::Kind(kind) => {
            let Some(known) = KINDS.iter().find(|k| **k == kind) else {
                return Err(ApiError::invalid(format!(
                    "unknown kind {kind:?}; the kinds are {}",
                    KINDS.join(", ")
                )));
            };
            let subtype = match *known {
                "generator" => Some("via_stack"),
                "dimension" => Some("aligned"),
                _ => None,
            };
            (*known, subtype, properties_of(known), None)
        }
        Target::Item(id, item) => (
            kind_name(item),
            subtype(item),
            table_of(item),
            Some((id, item)),
        ),
    };
    let page = Frame::default().resolve(board);
    let mut properties: Vec<PropertyInfo> = table
        .iter()
        .map(|d| {
            let current = item.and_then(|(id, item)| match (d.get)(board, id, item, &page) {
                PropValue::Text(name) if d.ty == lf_props::PropType::Layer => {
                    PcbLayerId::from_name(&name)
                }
                _ => None,
            });
            PropertyInfo {
                name: d.name.to_string(),
                group: d.group.to_string(),
                r#type: d.ty.name().to_string(),
                unit: d.ty.unit().map(str::to_string),
                choices: d.choices_on(board, current),
                read_only: match item {
                    Some((id, item)) => !d.is_writable(board, id, item),
                    None => d.set.is_none() && d.set_linked.is_none(),
                },
                shown_when: d.shown_when.map(str::to_string),
                shown: item.map(|(id, item)| (d.available)(board, id, item)),
                dynamic: false,
            }
        })
        .collect();
    // A footprint's user fields, its dynamic properties.
    if let Some((_, item)) = item {
        let at = dynamic_at(table);
        let users = user_fields(board, item)
            .into_iter()
            .map(|(name, _)| PropertyInfo {
                name,
                group: "Fields".to_string(),
                r#type: lf_props::PropType::Text.name().to_string(),
                unit: None,
                choices: Vec::new(),
                read_only: false,
                shown_when: None,
                shown: Some(true),
                dynamic: true,
            });
        properties.splice(at..at, users);
    }
    Ok(PropertyList {
        kind: kind.to_string(),
        subtype: subtype.map(str::to_string),
        properties,
    })
}
