// Ported from KiCad: none (a stand-in item family for testing the reader and writer framework)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A tiny item family that exists only in tests, so the framework's ID and ordering rules can
//! be checked before a real family is typed. `(test_footprint (uuid ..) (test_pad (uuid ..)))`
//! reads as a Footprint owning Pads; `(test_item (uuid ..))` reads as a Zone that carries the stand-in's mark.

use lf_board::{Board, BoardItem, Footprint, Pad, Zone};
use lf_sexpr::Node;

use super::{ParsedItem, ReadContext, file_uuid};
use crate::writer::WriteError;

pub(crate) const FOOTPRINT: &str = "test_footprint";
/// The library nickname that marks a footprint as this family's stand-in.
const MARK: &str = "\u{0}mock";
pub(crate) const ITEM: &str = "test_item";
const PAD: &str = "test_pad";

pub(crate) fn parse(node: &Node, ctx: &mut ReadContext) -> ParsedItem {
    let uuid = file_uuid(node);
    // The owner's key comes first, then its pads' in file order.
    let id = ctx.alloc_id(uuid);
    if node.head() == Some(ITEM) {
        return ParsedItem {
            id,
            item: BoardItem::Zone(Box::new({
                let mut zone = Zone::default();
                zone.uuid = uuid;
                zone.name = MARK.into();
                zone
            })),
            owned: Vec::new(),
        };
    }
    let mut owned = Vec::new();
    for child in node.children().iter().filter(|c| c.head() == Some(PAD)) {
        let pad_uuid = file_uuid(child);
        owned.push(ParsedItem {
            id: ctx.alloc_id(pad_uuid),
            item: BoardItem::Pad(Box::new({
                let mut pad = Pad::default();
                pad.uuid = pad_uuid;
                pad
            })),
            owned: Vec::new(),
        });
    }
    ParsedItem {
        id,
        item: BoardItem::Footprint(Box::new(Footprint {
            uuid,
            fpid: lf_board::LibId {
                nickname: MARK.into(),
                item_name: String::new(),
            },
            pads: owned.iter().map(|p| p.id).collect(),
            ..Footprint::default()
        })),
        owned,
    }
}

/// Whether a zone is this family's `test_item`.
pub(crate) fn is_mock_item(zone: &Zone) -> bool {
    zone.name == MARK
}

/// Whether a footprint is this family's stand-in.
pub(crate) fn is_mock(fp: &Footprint) -> bool {
    fp.fpid.nickname == MARK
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
        BoardItem::Zone(z) => Ok(Node::List(with_uuid(ITEM, &z.uuid))),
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
