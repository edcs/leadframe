// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseHeader, parseBOARD_unchecked, CurStrToKIID) @ 2608f6001b
// Deliberate differences: (1) KiCad fails on a token it doesn't know; here a top-level node of a family that isn't typed yet, or of no family, is kept raw so it can be written back. (2) Each typed item keeps two IDs. Its `uuid` field holds the UUID exactly as the file wrote it, or None when there was none, and the writer writes that back, so the file keeps its canonical form. Its arena key is unique: the file UUID the first time it appears, otherwise a non-nil key made by KIID::Increment that no UUID in the file uses (parse/ids.rs). KiCad keeps duplicate UUIDs in memory as read and gives a missing one a random or name-based UUID. (3) A file newer than SEXPR_BOARD_FILE_VERSION is refused outright with FutureFormat; KiCad lets the parse run and reports FUTURE_FORMAT_ERROR only once a token fails or the generator version is read.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a `.kicad_pcb` file into a [`Board`].

use std::fmt;

use lf_board::{Board, BoardChild, BoardItem, Header, ItemId};
use lf_sexpr::Node;

use crate::parse::{ParsedItem, ReadContext, parse_item};
use crate::writer::SEXPR_BOARD_FILE_VERSION;

/// The version KiCad assumes for a file with no `(version N)`: the last one before footprint
/// files carried version numbers too.
pub const NO_VERSION_DEFAULT: u32 = 20201115;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// The text is not a well-formed S-expression.
    Parse(lf_sexpr::ParseError),
    /// The top-level list is not `(kicad_pcb ...)`.
    NotABoard,
    /// A header field is malformed or out of place.
    BadHeader(String),
    /// The file is newer than this reader's format: `FUTURE_FORMAT_ERROR`.
    FutureFormat { version: u32 },
    /// The item's family isn't typed yet, so it can't be read on its own.
    Untyped(String),
    /// A parser handed back the same arena key twice.
    DuplicateId(ItemId),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Parse(e) => write!(f, "{e}"),
            ReadError::NotABoard => f.write_str("not a kicad_pcb file"),
            ReadError::BadHeader(why) => write!(f, "bad header: {why}"),
            ReadError::FutureFormat { version } => write!(
                f,
                "file version {version} is newer than {SEXPR_BOARD_FILE_VERSION}, the newest this reader knows"
            ),
            ReadError::Untyped(head) => write!(f, "`{head}` items can't be read on their own yet"),
            ReadError::DuplicateId(id) => write!(f, "arena key {id} was handed out twice"),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<lf_sexpr::ParseError> for ReadError {
    fn from(e: lf_sexpr::ParseError) -> Self {
        ReadError::Parse(e)
    }
}

/// `PCB_IO_KICAD_SEXPR::LoadBoard` from text: the header, then every top-level child in file
/// order, typed where its family is typed and raw otherwise.
pub fn read_board(text: &str) -> Result<Board, ReadError> {
    let root = lf_sexpr::parse(text)?;
    if root.head() != Some("kicad_pcb") {
        return Err(ReadError::NotABoard);
    }
    let mut rest = root.children();

    // parseHeader: the version counts only as the first child.
    let mut version = NO_VERSION_DEFAULT;
    if let Some(first) = rest.first()
        && first.head() == Some("version")
    {
        version = parse_version(first)?;
        rest = &rest[1..];
    }
    if version > SEXPR_BOARD_FILE_VERSION {
        return Err(ReadError::FutureFormat { version });
    }

    let mut board = Board::new(Header {
        version,
        generator: String::new(),
        generator_version: None,
    });
    let mut ctx = ReadContext::new(version, &root);
    for node in rest {
        match node.head() {
            // The legacy `host` token carries the generator too; older files add a build string.
            Some("generator") | Some("host") => board.header.generator = first_atom(node)?,
            Some("generator_version") => board.header.generator_version = Some(first_atom(node)?),
            Some("version") => {
                return Err(ReadError::BadHeader(
                    "`version` must be the first child".into(),
                ));
            }
            _ => match parse_item(node, &mut ctx)? {
                Some(parsed) => add_parsed(&mut board, parsed, true)?,
                None => board.children.push(BoardChild::Raw(node.clone())),
            },
        }
    }
    Ok(board)
}

/// `PCB_IO_KICAD_SEXPR::Parse` for one item's text, as copied or sent in a change set. The
/// text is read at the current file version.
pub fn item_from_sexpr(text: &str) -> Result<BoardItem, ReadError> {
    let node = lf_sexpr::parse(text)?;
    let mut ctx = ReadContext::new(SEXPR_BOARD_FILE_VERSION, &node);
    match parse_item(&node, &mut ctx)? {
        Some(parsed) => Ok(parsed.item),
        None => Err(ReadError::Untyped(node.head().unwrap_or("").to_string())),
    }
}

/// Puts a parsed item and everything it owns into the arena, under the keys the parser
/// allocated.
fn add_parsed(board: &mut Board, parsed: ParsedItem, top_level: bool) -> Result<(), ReadError> {
    let id = parsed.id;
    let result = if top_level {
        board.add_item(id, parsed.item)
    } else {
        board.add_owned_item(id, parsed.item)
    };
    result.map_err(|_| ReadError::DuplicateId(id))?;
    for owned in parsed.owned {
        add_parsed(board, owned, false)?;
    }
    Ok(())
}

/// `parseInt` of the `(version N)` value.
fn parse_version(node: &Node) -> Result<u32, ReadError> {
    match node.children() {
        [Node::Number(n)] => n
            .parse()
            .map_err(|_| ReadError::BadHeader(format!("version `{n}` is not a number"))),
        _ => Err(ReadError::BadHeader("malformed `version`".into())),
    }
}

/// `NeedSYMBOL` then `FromUTF8`: the first value, quoted or not.
fn first_atom(node: &Node) -> Result<String, ReadError> {
    match node.children().first() {
        Some(Node::Symbol(s) | Node::Str(s) | Node::Number(s)) => Ok(s.clone()),
        _ => Err(ReadError::BadHeader(format!(
            "`{}` needs a value",
            node.head().unwrap_or("")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write_board;
    use lf_board::{Footprint, Kiid, Pad};

    fn kiid(s: &str) -> Kiid {
        Kiid::parse(s).unwrap()
    }

    const A: &str = "0000000a-0000-0000-0000-000000000000";
    const B: &str = "0000000b-0000-0000-0000-000000000000";

    fn board_text(items: &str) -> String {
        format!(
            "(kicad_pcb\n\t(version 20261031)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.99\")\n{items})\n"
        )
    }

    #[test]
    fn pad_with_a_duplicate_uuid_stays_linked_and_writes_back() {
        // The pad's UUID is the same as the footprint before its owner.
        let text = board_text(&format!(
            "\t(test_footprint\n\t\t(uuid \"{B}\")\n\t)\n\t(test_footprint\n\t\t(uuid \"{A}\")\n\t\t(test_pad\n\t\t\t(uuid \"{B}\")\n\t\t)\n\t)\n"
        ));
        let board = read_board(&text).unwrap();
        let Some(BoardItem::Footprint(fp)) = board.item(&kiid(A)) else {
            panic!("footprint keyed by its UUID");
        };
        assert_eq!(fp.pads.len(), 1);
        let pad_key = fp.pads[0];
        assert_ne!(pad_key, kiid(B), "the item before it holds that key");
        assert!(!pad_key.is_nil());
        assert_eq!(
            board.item(&pad_key),
            Some(&BoardItem::Pad(Pad {
                uuid: Some(kiid(B))
            }))
        );
        assert!(matches!(
            board.item(&kiid(B)),
            Some(BoardItem::Footprint(_))
        ));
        assert_eq!(write_board(&board).unwrap(), text);
    }

    #[test]
    fn item_without_a_uuid_gets_a_key_and_writes_back_without_one() {
        let text = board_text("\t(test_footprint)\n\t(test_item)\n");
        let board = read_board(&text).unwrap();
        let keys: Vec<ItemId> = board
            .children
            .iter()
            .map(|c| match c {
                BoardChild::Item(id) => *id,
                BoardChild::Raw(_) => panic!("typed in tests"),
            })
            .collect();
        assert_eq!(keys.len(), 2);
        assert!(keys.iter().all(|k| !k.is_nil()));
        assert_ne!(keys[0], keys[1]);
        assert_eq!(
            board.item(&keys[0]),
            Some(&BoardItem::Footprint(Footprint::default()))
        );
        assert_eq!(write_board(&board).unwrap(), text);
    }
}
