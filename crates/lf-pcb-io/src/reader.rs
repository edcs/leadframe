// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseHeader, parseBOARD_unchecked, CurStrToKIID) @ 2608f6001b
// Deliberate differences: KiCad fails on a token it doesn't know; here a top-level node of a family that isn't typed yet, or of no family, is kept raw so it can be written back. A duplicate item ID is stored under the next free ID (KIID::Increment), since the arena is keyed by ID and KiCad's pointer containers are not.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a `.kicad_pcb` file into a [`Board`].

use std::fmt;

use lf_board::{Board, BoardChild, BoardItem, Header, Kiid};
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
    let ctx = ReadContext { version };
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
            _ => match parse_item(node, &ctx)? {
                Some(parsed) => add_parsed(&mut board, parsed, true),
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
    let ctx = ReadContext {
        version: SEXPR_BOARD_FILE_VERSION,
    };
    match parse_item(&node, &ctx)? {
        Some(parsed) => Ok(parsed.item),
        None => Err(ReadError::Untyped(node.head().unwrap_or("").to_string())),
    }
}

/// Puts a parsed item and everything it owns into the arena. A missing or taken ID gets the
/// next free one.
fn add_parsed(board: &mut Board, parsed: ParsedItem, top_level: bool) {
    let id = board.free_id(parsed.id.unwrap_or_else(Kiid::nil));
    let result = if top_level {
        board.add_item(id, parsed.item)
    } else {
        board.add_owned_item(id, parsed.item)
    };
    result.expect("free_id gives an unused ID");
    for owned in parsed.owned {
        add_parsed(board, owned, false);
    }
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
