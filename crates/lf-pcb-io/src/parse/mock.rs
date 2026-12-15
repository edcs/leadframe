// Ported from KiCad: none (a stand-in item family for testing the reader and writer framework)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A tiny item family that exists only in tests, so the framework's ID and ordering rules can
//! be checked before a real family is typed. `(test_footprint (uuid ..) (test_pad (uuid ..)))`
//! reads as a Footprint owning Pads; `(test_item (uuid ..))` reads as a Shape.

use lf_board::{Board, BoardItem, Footprint, Pad, Shape};
use lf_sexpr::Node;

use super::{ParsedItem, ReadContext, file_uuid};
use crate::writer::WriteError;

pub(crate) const FOOTPRINT: &str = "test_footprint";
pub(crate) const ITEM: &str = "test_item";
const PAD: &str = "test_pad";

pub(crate) fn parse(node: &Node, ctx: &mut ReadContext) -> ParsedItem {
    let uuid = file_uuid(node);
    // The owner's key comes first, then its pads' in file order.
    let id = ctx.alloc_id(uuid);
    if node.head() == Some(ITEM) {
        return ParsedItem {
            id,
            item: BoardItem::Shape(Shape { uuid }),
            owned: Vec::new(),
        };
    }
    let mut owned = Vec::new();
    for child in node.children().iter().filter(|c| c.head() == Some(PAD)) {
        let pad_uuid = file_uuid(child);
        owned.push(ParsedItem {
            id: ctx.alloc_id(pad_uuid),
            item: BoardItem::Pad(Pad { uuid: pad_uuid }),
            owned: Vec::new(),
        });
    }
    ParsedItem {
        id,
        item: BoardItem::Footprint(Footprint {
            uuid,
            pads: owned.iter().map(|p| p.id).collect(),
        }),
        owned,
    }
}

pub(crate) fn format(item: &BoardItem, board: Option<&Board>) -> Result<Node, WriteError> {
    let with_uuid = |head: &str, uuid: &Option<lf_board::Kiid>| {
        let mut list = vec![Node::Symbol(head.into())];
        if let Some(u) = uuid {
            list.push(Node::List(vec![
                Node::Symbol("uuid".into()),
                Node::Str(u.as_string()),
            ]));
        }
        list
    };
    match item {
        BoardItem::Shape(s) => Ok(Node::List(with_uuid(ITEM, &s.uuid))),
        BoardItem::Pad(p) => Ok(Node::List(with_uuid(PAD, &p.uuid))),
        BoardItem::Footprint(f) => {
            let mut list = with_uuid(FOOTPRINT, &f.uuid);
            if let Some(board) = board {
                for pad in &f.pads {
                    let pad = board.item(pad).ok_or(WriteError::MissingItem(*pad))?;
                    list.push(format(pad, None)?);
                }
            }
            Ok(Node::List(list))
        }
        other => Err(WriteError::Untyped(other.type_())),
    }
}
