// Ported from KiCad: pcbnew/kicad_clipboard.cpp (CLIPBOARD_IO::SaveSelection for the board editor, CLIPBOARD_IO::Parse), pcbnew/constraints/constraint_copy.cpp (CollectConstraintScopeIds, ConstraintFullySelected), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const FOOTPRINT* ) with CTL_FOR_CLIPBOARD: the footprint's version and generator) @ 717864d
// Deliberate differences: the items to copy are given by key, top-level items only: a footprint's pad or field, which KiCad copies in a footprint of its own or as a text, is refused with `NotTopLevel`, and a table cell isn't an item here (a table goes whole). A group's or generator's members are written last listed first, where KiCad walks a hash set of pointers, which gives that order for a group read from a file but isn't fixed; a member the model keeps as a raw node isn't copied. A text that doesn't parse is an error, where KiCad's paste makes a text item of it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The text KiCad's board editor puts on the clipboard, and reading it back.

use std::collections::HashSet;

use lf_board::{Board, BoardChild, BoardItem, Header, ItemId, Kiid};
use lf_geom::Vector2I;
use lf_sexpr::{FormatMode, Node};

use crate::format::format_item;
use crate::format::header::format_board_layers;
use crate::reader::{ReadError, item_from_node_in, read_board};
use crate::writer::{
    GENERATOR, GENERATOR_VERSION, SEXPR_BOARD_FILE_VERSION, WriteError, as_written,
};

/// `CLIPBOARD_IO::SaveSelection`: the `(kicad_pcb ...)` wrapper with the board's layers and
/// a copy of each item, moved so `origin` is (0, 0), as KiCad copies. `ids` is the selection
/// in its order, top-level items only. Each copy is unlocked; a group or generator is
/// followed by each of its members, through nested groups; a lone footprint's pads lose their
/// nets; a board constraint all of whose members are copied comes last. The board is left as
/// it was.
pub fn save_selection(
    board: &Board,
    ids: &[ItemId],
    origin: Vector2I,
) -> Result<String, WriteError> {
    let mut scratch = Board::new(board.header.clone());
    scratch.layers = board.layers.clone();
    scratch.design_settings = board.design_settings.clone();
    scratch.nets = board.nets.clone();
    scratch.embedded_files = board.embedded_files.clone();

    // The copies, each top-level item with everything it owns, and a group's members (which
    // are top-level items too) with what they own, each once.
    let mut copied: HashSet<ItemId> = HashSet::new();
    let mut tops: Vec<ItemId> = Vec::with_capacity(ids.len());
    for id in ids {
        let item = board.item(id).ok_or(WriteError::MissingItem(*id))?;
        if matches!(item, BoardItem::Pad(_) | BoardItem::Field(_))
            || !board.index().listed_by(id).is_empty()
        {
            return Err(WriteError::NotTopLevel(item.type_()));
        }
        if copy_into(board, &mut scratch, id, &mut copied)? {
            tops.push(*id);
        }
    }

    // `copy->Move( -refPoint )`: a group moves its members with it.
    if origin != Vector2I::default() {
        let moved = scratch
            .moved_copies(&tops, Vector2I::new(-origin.x, -origin.y))
            .map_err(|e| WriteError::Unmovable(e.to_string()))?;
        for (id, item) in moved {
            scratch.replace_item(&id, item);
        }
    }

    // `copy->SetLocked( false )`, and for a group or generator each descendant's too. A lone
    // footprint's pads lose their nets.
    let lone_footprint = matches!(
        tops.as_slice(),
        [one] if matches!(scratch.item(one), Some(BoardItem::Footprint(_)))
    );
    let mut written: Vec<ItemId> = Vec::with_capacity(copied.len());
    for top in &tops {
        written.push(*top);
        descendants(&scratch, top, &mut written, &mut HashSet::new());
    }
    for id in &written {
        scratch.edit_item(id, unlock);
    }
    if lone_footprint {
        let pads = match scratch.item(&tops[0]) {
            Some(BoardItem::Footprint(fp)) => fp.pads.clone(),
            _ => Vec::new(),
        };
        for pad in pads {
            scratch.edit_item(&pad, |item| {
                if let BoardItem::Pad(pad) = item {
                    pad.net = None;
                }
            });
        }
    }

    let mut list = vec![
        Node::Symbol("kicad_pcb".into()),
        pair(
            "version",
            Node::Number(SEXPR_BOARD_FILE_VERSION.to_string()),
        ),
        pair("generator", Node::Str(GENERATOR.into())),
        pair("generator_version", Node::Str(GENERATOR_VERSION.into())),
        format_board_layers(board),
    ];
    for id in &written {
        let item = scratch.item(id).ok_or(WriteError::MissingItem(*id))?;
        if let Some(node) = format_item(&as_written(item, id), Some(&scratch))? {
            list.push(with_footprint_version(node));
        }
    }

    // `CollectConstraintScopeIds` and `ConstraintFullySelected`: the selected items, and
    // everything they hold, by UUID.
    let mut scope: HashSet<Kiid> = HashSet::new();
    for id in &written {
        let Some(item) = board.item(id) else { continue };
        scope.insert(item.file_uuid().unwrap_or(*id));
        for child in Board::referenced_ids(item) {
            let uuid = board.item(&child).and_then(BoardItem::file_uuid);
            scope.insert(uuid.unwrap_or(child));
        }
    }
    for child in &board.children {
        let BoardChild::Item(key) = child else {
            continue;
        };
        if let Some(item @ BoardItem::Constraint(c)) = board.item(key)
            && !c.members.is_empty()
            && c.members.iter().all(|m| scope.contains(&m.item))
            && let Some(node) = format_item(&as_written(item, key), Some(board))?
        {
            list.push(node);
        }
    }

    let compact = lf_sexpr::write_compact(&Node::List(list));
    Ok(lf_sexpr::prettify(
        &compact,
        FormatMode::CompactTextProperty,
    ))
}

/// `CLIPBOARD_IO::Parse`: the items in clipboard text, as a scratch board. The text is a
/// `(kicad_pcb ...)` document, as the board editor copies, or a bare `(footprint ...)`, as
/// older builds copied a lone footprint.
pub fn parse_clipboard(text: &str) -> Result<Board, ReadError> {
    let root = lf_sexpr::parse(text)?;
    match root.head() {
        Some("kicad_pcb") => read_board(text),
        Some("footprint") => {
            let mut board = Board::new(Header {
                version: SEXPR_BOARD_FILE_VERSION,
                generator: GENERATOR.into(),
                generator_version: Some(GENERATOR_VERSION.into()),
            });
            let tree = item_from_node_in(&board, &root, None)?;
            tree.insert_into(&mut board, None)?;
            Ok(board)
        }
        _ => Err(ReadError::NotABoard),
    }
}

/// Copies the item `id` of `board`, with what it owns, into `scratch` as a top-level item,
/// and a group's or generator's members after it. `false` when it was copied already.
fn copy_into(
    board: &Board,
    scratch: &mut Board,
    id: &ItemId,
    copied: &mut HashSet<ItemId>,
) -> Result<bool, WriteError> {
    if !copied.insert(*id) {
        return Ok(false);
    }
    // A member the model keeps as a raw node has no item to copy.
    let Some(item) = board.item(id) else {
        return Ok(false);
    };
    scratch
        .add_item(*id, item.clone())
        .map_err(|_| WriteError::MissingItem(*id))?;
    for child in Board::referenced_ids(item) {
        if let Some(owned) = board.item(&child)
            && copied.insert(child)
        {
            scratch
                .add_owned_item(child, owned.clone())
                .map_err(|_| WriteError::MissingItem(child))?;
        }
    }
    if let BoardItem::Group(_) | BoardItem::Generator(_) = item {
        for member in Board::member_uuids(item) {
            copy_into(board, scratch, &member, copied)?;
        }
    }
    Ok(true)
}

/// `RunOnChildren( RECURSE )` of a group or generator: each member, then a member group's own
/// members, last listed first. KiCad walks a hash set of pointers (`GetBoardItems`, of a
/// `DeepClone`), which for a group read from a file gives the members in reverse of the order
/// the file lists them.
fn descendants(board: &Board, id: &ItemId, out: &mut Vec<ItemId>, seen: &mut HashSet<ItemId>) {
    if !seen.insert(*id) {
        return;
    }
    let Some(item @ (BoardItem::Group(_) | BoardItem::Generator(_))) = board.item(id) else {
        return;
    };
    for member in Board::member_uuids(item).into_iter().rev() {
        if board.item(&member).is_none() {
            continue;
        }
        out.push(member);
        descendants(board, &member, out, seen);
    }
}

/// `SetLocked( false )`.
fn unlock(item: &mut BoardItem) {
    match item {
        BoardItem::Track(t) => t.locked = false,
        BoardItem::Arc(a) => a.track.locked = false,
        BoardItem::Via(v) => v.locked = false,
        BoardItem::Shape(s) => s.locked = false,
        BoardItem::Text(t) => t.locked = false,
        BoardItem::TextBox(tb) => tb.locked = false,
        BoardItem::Table(t) => t.locked = false,
        BoardItem::DrillChart(c) => c.table.locked = false,
        BoardItem::Footprint(fp) => fp.locked = false,
        BoardItem::Zone(z) => z.locked = false,
        BoardItem::Barcode(b) => b.locked = false,
        BoardItem::ReferenceImage(i) => i.locked = false,
        BoardItem::Dimension(d) => d.text.locked = false,
        BoardItem::Group(g) => g.locked = false,
        BoardItem::Generator(g) => g.locked = false,
        BoardItem::DrillMap(m) => m.locked = false,
        BoardItem::Field(f) => f.text.locked = false,
        BoardItem::Pad(_)
        | BoardItem::Point(_)
        | BoardItem::Target(_)
        | BoardItem::Constraint(_) => {}
    }
}

/// A footprint written with `CTL_FOR_CLIPBOARD`, which keeps the version and generator the
/// board file leaves out (`CTL_OMIT_FOOTPRINT_VERSION`); any other item as it is.
fn with_footprint_version(node: Node) -> Node {
    let Node::List(mut items) = node else {
        return node;
    };
    if items.first().and_then(|n| match n {
        Node::Symbol(s) => Some(s.as_str()),
        _ => None,
    }) == Some("footprint")
    {
        let at = items.len().min(2);
        items.splice(
            at..at,
            [
                pair(
                    "version",
                    Node::Number(SEXPR_BOARD_FILE_VERSION.to_string()),
                ),
                pair("generator", Node::Str(GENERATOR.into())),
                pair("generator_version", Node::Str(GENERATOR_VERSION.into())),
            ],
        );
    }
    Node::List(items)
}

fn pair(head: &str, value: Node) -> Node {
    Node::List(vec![Node::Symbol(head.into()), value])
}
