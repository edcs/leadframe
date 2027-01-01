// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseHeader, parseBOARD_unchecked, CurStrToKIID) @ 97647cd
// Deliberate differences: (1) KiCad fails on a token it doesn't know; here a top-level node of a family that isn't typed yet, or of no family, is kept raw so it can be written back. (2) Each typed item keeps two IDs. Its `uuid` field holds the UUID exactly as the file wrote it, or None when there was none, and the writer writes that back, so the file keeps its canonical form. Its arena key is unique: the file UUID the first time it appears, otherwise a non-nil key made by KIID::Increment that no UUID in the file uses (parse/ids.rs). KiCad keeps duplicate UUIDs in memory as read and gives a missing one a random or name-based UUID. (3) A file newer than SEXPR_BOARD_FILE_VERSION is refused outright with FutureFormat; KiCad lets the parse run and reports FUTURE_FORMAT_ERROR only once a token fails or the generator version is read. (4) The board-level sections are parsed into board fields; legacy `net` and `net_class` sections are read and then dropped on write, as KiCad 11's `format` writes neither. A project file read error is a ReadError variant, not a KiCad IO_ERROR. (5) KiCad leaves some items out, or changes them, without a word (a track on a layer that isn't copper, a zone with no corners, a member-less tuning pattern, an unknown layer name, a straight arc, a pad whose net number and name disagree), and this reader keeps a legacy zone fill KiCad converts; `read_board_reporting` counts each by kind so the API can report them.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a `.kicad_pcb` file into a [`Board`].

use std::fmt;

use lf_board::{Board, BoardChild, BoardItem, Header, ItemId, Kiid};
use lf_sexpr::Node;

use crate::parse::embedded_files::{
    fixup_embedded_data, fixup_footprint_embedded_data, parse_embedded_files,
};
use crate::parse::item_tokens::parse_bool;
use crate::parse::pcb_group::{resolve_constraints, resolve_groups};
use crate::parse::{Parsed, ParsedItem, ReadContext, header, parse_item};
use crate::writer::{GENERATOR, GENERATOR_VERSION, SEXPR_BOARD_FILE_VERSION};

/// The version KiCad assumes for a file with no `(version N)`: the last one before footprint
/// files carried version numbers too.
pub const NO_VERSION_DEFAULT: u32 = 20201115;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// The text is not a well-formed S-expression.
    Parse(lf_sexpr::ParseError),
    /// The top-level list is not `(kicad_pcb ...)`.
    NotABoard,
    /// The top-level list is not `(footprint ...)` or its older name, `(module ...)`.
    NotAFootprint,
    /// A header field is malformed or out of place.
    BadHeader(String),
    /// The file is newer than this reader's format: `FUTURE_FORMAT_ERROR`.
    FutureFormat { version: u32 },
    /// The item's family isn't typed yet, so it can't be read on its own.
    Untyped(String),
    /// A parser handed back the same arena key twice.
    DuplicateId(ItemId),
    /// A board-level section (`setup`, `layers`, ...) holds something KiCad's parser rejects.
    BadSection { section: String, message: String },
    /// A project file couldn't be read from disk.
    Io(String),
    /// A project file isn't valid JSON.
    Json(String),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Parse(e) => write!(f, "{e}"),
            ReadError::NotABoard => f.write_str("not a kicad_pcb file"),
            ReadError::NotAFootprint => f.write_str("not a footprint file"),
            ReadError::BadHeader(why) => write!(f, "bad header: {why}"),
            ReadError::FutureFormat { version } => write!(
                f,
                "file version {version} is newer than {SEXPR_BOARD_FILE_VERSION}, the newest this reader knows"
            ),
            ReadError::Untyped(head) => write!(f, "`{head}` items can't be read on their own yet"),
            ReadError::DuplicateId(id) => write!(f, "arena key {id} was handed out twice"),
            ReadError::BadSection { section, message } => write!(f, "in `{section}`: {message}"),
            ReadError::Io(why) => write!(f, "can't read the file: {why}"),
            ReadError::Json(why) => write!(f, "not a project file: {why}"),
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
/// What the reader left out or changed of a file, as KiCad's reader does, by kind. KiCad says
/// nothing about these; Leadframe reports them so a user knows the board isn't all the file
/// held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadDrop {
    /// One of the `DROP_*` kinds.
    pub kind: &'static str,
    pub count: usize,
}

/// A segment on a layer that isn't copper, left out.
pub const DROP_TRACK_OFF_COPPER: &str = "track_on_non_copper_layer";
/// An arc track on a layer that isn't copper, left out.
pub const DROP_ARC_OFF_COPPER: &str = "arc_on_non_copper_layer";
/// An arc track whose three points are in line, read as a straight segment.
pub const DROP_STRAIGHT_ARC: &str = "straight_arc_read_as_segment";
/// A zone with no outline corners, left out.
pub const DROP_ZONE_WITHOUT_OUTLINE: &str = "zone_without_outline";
/// A tuning pattern or via stack generator with no members, left out.
pub const DROP_GENERATOR_WITHOUT_MEMBERS: &str = "generator_without_members";
/// A layer name the board doesn't have, read as the Rescue layer.
pub const DROP_UNKNOWN_LAYER: &str = "unknown_layer_read_as_rescue";
/// A pad whose legacy net number and net name name different nets, read with no net.
pub const DROP_PAD_ORPHANED_NET: &str = "pad_orphaned_net";
/// A stroked zone fill (fill polygons in a file older than 20250210 without
/// `filled_areas_thickness no`), kept as written where KiCad grows it by half the zone's
/// minimum width.
pub const DROP_LEGACY_STROKED_FILL: &str = "legacy_stroked_fill_kept";
/// A zone's legacy segment fill, left out where KiCad turns it into polygons.
pub const DROP_FILL_SEGMENTS: &str = "fill_segments_dropped";

thread_local! {
    static DROPS: std::cell::RefCell<Option<std::collections::BTreeMap<&'static str, usize>>> =
        const { std::cell::RefCell::new(None) };
}

/// Counts one drop of `kind` for the board being read; nothing when no board is being read
/// with [`read_board_reporting`].
pub(crate) fn note_drop(kind: &'static str) {
    DROPS.with(|d| {
        if let Some(map) = d.borrow_mut().as_mut() {
            *map.entry(kind).or_default() += 1;
        }
    });
}

/// [`read_board`], and what the reader left out or changed, by kind, in the order of
/// [`ReadDrop::kind`].
pub fn read_board_reporting(text: &str) -> Result<(Board, Vec<ReadDrop>), ReadError> {
    struct Counting;
    impl Drop for Counting {
        fn drop(&mut self) {
            DROPS.with(|d| *d.borrow_mut() = None);
        }
    }
    DROPS.with(|d| *d.borrow_mut() = Some(Default::default()));
    let counting = Counting;
    let board = read_board(text)?;
    let drops = DROPS.with(|d| d.borrow_mut().take().unwrap_or_default());
    drop(counting);
    let drops = drops
        .into_iter()
        .map(|(kind, count)| ReadDrop { kind, count })
        .collect();
    Ok((board, drops))
}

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
    ctx.copper_layer_count = board.layers.copper_layer_count();
    let mut properties = std::collections::BTreeMap::new();
    let skipped = root.children().len() - rest.len();
    for (ordinal, node) in rest.iter().enumerate() {
        match node.head() {
            // The legacy `host` token carries the generator too; older files add a build string.
            Some("generator") | Some("host") => board.header.generator = first_atom(node)?,
            Some("generator_version") => board.header.generator_version = Some(first_atom(node)?),
            Some("version") => {
                return Err(ReadError::BadHeader(
                    "`version` must be the first child".into(),
                ));
            }
            Some("general") => header::parse_general(node, &mut board)?,
            // `page` is the name of `paper` in files up to 20200119.
            Some("paper") => header::parse_paper(node, &mut board)?,
            Some("page") if version <= 20200119 => header::parse_paper(node, &mut board)?,
            Some("title_block") => header::parse_title_block(node, &mut board)?,
            Some("layers") => {
                header::parse_layers(node, &mut board, &mut ctx)?;
                ctx.copper_layer_count = board.layers.copper_layer_count();
            }
            Some("setup") => {
                header::parse_setup(node, &mut board, &mut ctx)?;
                ctx.text_defaults = board.design_settings.legacy.clone();
            }
            // `properties.insert`: a name already seen keeps its first value.
            Some("property") => {
                let (name, value) = header::parse_property(node)?;
                properties.entry(name).or_insert(value);
            }
            Some("variants") => header::parse_variants(node, &mut board)?,
            Some("net") => header::parse_netinfo_item(node, &mut board, &mut ctx)?,
            Some("net_chains") => header::parse_net_chains(node, &mut board, &mut ctx)?,
            Some("embedded_fonts") => {
                board.embedded_fonts = parse_bool(node.children(), "embedded_fonts")?;
            }
            Some("embedded_files") => {
                parse_embedded_files(node.children(), &mut board.embedded_files);
            }
            Some("net_class") => header::parse_net_class(node, &mut board, &mut ctx)?,
            _ => {
                match parse_item(node, &mut ctx).map_err(|e| locate(e, skipped + ordinal, node))? {
                    Parsed::Item(parsed) => add_parsed(&mut board, parsed, true)?,
                    Parsed::Raw => board.children.push(BoardChild::Raw(node.clone())),
                    // KiCad's parser reads the node and the board never gets it.
                    Parsed::Dropped => {}
                }
                // `parseNet` adds a net the board doesn't have yet, even when the item that
                // named it is dropped.
                for name in ctx.net_refs.drain(..) {
                    board.find_or_add_net(&name);
                }
                if ctx.legacy_teardrops {
                    board.legacy_teardrops = true;
                }
            }
        }
    }
    board.properties = properties;
    // `finishItem`: now that every item is read, the groups and constraints find their members.
    resolve_groups(&mut board);
    resolve_constraints(&mut board);
    fixup_embedded_data(&mut board);
    Ok(board)
}

/// `PCB_IO_KICAD_SEXPR::Parse` for one item's text, as copied or sent in a change set. The
/// text is read at the current file version.
/// Says where in the file a top-level item that failed to read is: its place among the
/// board's children, counting from 1, and its UUID when it has one.
fn locate(error: ReadError, ordinal: usize, node: &Node) -> ReadError {
    match error {
        ReadError::BadSection { section, message } => {
            let uuid = crate::parse::file_uuid(node)
                .map(|id| format!(", uuid {id}"))
                .unwrap_or_default();
            ReadError::BadSection {
                section,
                message: format!(
                    "{message} (in child {} of the board, `{}`{uuid})",
                    ordinal + 1,
                    node.head().unwrap_or("")
                ),
            }
        }
        other => other,
    }
}

pub fn item_from_sexpr(text: &str) -> Result<BoardItem, ReadError> {
    let node = lf_sexpr::parse(text)?;
    let mut ctx = ReadContext::new(SEXPR_BOARD_FILE_VERSION, &node);
    match parse_item(&node, &mut ctx)? {
        Parsed::Item(parsed) => Ok(parsed.item),
        Parsed::Raw | Parsed::Dropped => {
            Err(ReadError::Untyped(node.head().unwrap_or("").to_string()))
        }
    }
}

/// One item read in the context of a board, with everything it owns, ready to go into that
/// board. See [`item_from_sexpr_in`].
#[derive(Debug, Clone, PartialEq)]
pub struct ItemTree {
    parsed: ParsedItem,
    net_refs: Vec<String>,
}

/// `PCB_IO_KICAD_SEXPR::Parse` for one item's text, read the way the board file would read it:
/// layer names resolve against the board's own layer table (custom copper names included),
/// the copper layer count is the board's, and text takes the board's defaults. The item keeps
/// what it owns, so a footprint comes with its fields and pads. [`item_from_sexpr`] has no
/// board, so it drops owned items and assumes 32 copper layers.
///
/// The board is only read. [`ItemTree::insert_into`] puts the result on a board.
pub fn item_from_sexpr_in(board: &Board, text: &str) -> Result<ItemTree, ReadError> {
    item_from_node_in(board, &lf_sexpr::parse(text)?, None)
}

/// [`item_from_sexpr_in`] for text already parsed. With `fresh`, an item with no UUID is keyed
/// from it rather than from the reader's fixed seed, so the keys of a new item made up for it
/// don't fall among those another read gave the board.
pub fn item_from_node_in(
    board: &Board,
    node: &Node,
    fresh: Option<Kiid>,
) -> Result<ItemTree, ReadError> {
    read_item_in(board, node, fresh, SEXPR_BOARD_FILE_VERSION)
}

/// [`item_from_node_in`] starting the parser at `version`.
fn read_item_in(
    board: &Board,
    node: &Node,
    fresh: Option<Kiid>,
    version: u32,
) -> Result<ItemTree, ReadError> {
    let mut ctx = ReadContext::new(version, node);
    if let Some(base) = fresh {
        ctx.ids.start_from(base);
    }
    ctx.copper_layer_count = board.layers.copper_layer_count();
    ctx.text_defaults = board.design_settings.legacy.clone();
    for (id, def) in board.layers.iter() {
        ctx.layer_names.insert(def.name.clone(), id);
    }
    match parse_item(node, &mut ctx)? {
        Parsed::Item(parsed) => Ok(ItemTree {
            parsed,
            net_refs: std::mem::take(&mut ctx.net_refs),
        }),
        Parsed::Raw | Parsed::Dropped => {
            Err(ReadError::Untyped(node.head().unwrap_or("").to_string()))
        }
    }
}

/// `PCB_IO_KICAD_SEXPR::FootprintLoad` for a library file's text: a scratch board holding the
/// one footprint, as [`crate::clipboard::parse_clipboard`] builds for a bare footprint. The
/// footprint is read at the file's own `(version N)`; `ParseFootprintLib` starts the parser's
/// `m_requiredVersion` at 0, so a file with no version is read at the oldest syntax.
pub fn read_footprint(text: &str) -> Result<Board, ReadError> {
    let root = lf_sexpr::parse(text)?;
    if !matches!(root.head(), Some("footprint" | "module")) {
        return Err(ReadError::NotAFootprint);
    }
    let mut board = Board::new(Header {
        version: SEXPR_BOARD_FILE_VERSION,
        generator: GENERATOR.into(),
        generator_version: Some(GENERATOR_VERSION.into()),
    });
    // The footprint's own `(version N)` raises this; a file without one stays at 0.
    let tree = read_item_in(&board, &root, None, 0)?;
    let id = tree.insert_into(&mut board, None)?;
    if let Some(BoardItem::Footprint(fp)) = board.item_mut(&id) {
        // `ParseFootprintLib`: the library name is no part of the footprint's ID, and locking
        // a footprint has no meaning outside a board.
        fp.fpid.nickname.clear();
        fp.locked = false;
    }
    Ok(board)
}

impl ItemTree {
    /// The arena key of the item itself.
    pub fn id(&self) -> ItemId {
        self.parsed.id
    }

    /// The nets the item and what it owns name, in the order they do; a name can repeat.
    pub fn net_refs(&self) -> &[String] {
        &self.net_refs
    }

    /// The item and everything it owns, each under its key: the item first, then what it
    /// owns, depth first, as [`ItemTree::ids`] lists them.
    pub fn into_items(self) -> Vec<(ItemId, BoardItem)> {
        fn walk(item: ParsedItem, out: &mut Vec<(ItemId, BoardItem)>) {
            out.push((item.id, item.item));
            for owned in item.owned {
                walk(owned, out);
            }
        }
        let mut out = Vec::new();
        walk(self.parsed, &mut out);
        out
    }

    /// The keys of the item and everything it owns.
    pub fn ids(&self) -> Vec<ItemId> {
        fn walk(item: &ParsedItem, out: &mut Vec<ItemId>) {
            out.push(item.id);
            for owned in &item.owned {
                walk(owned, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.parsed, &mut out);
        out
    }

    /// Puts the item on the board as a top-level child, in place of the top-level item
    /// `replacing` and everything that one owns (the new item takes its place in the order),
    /// or at the end when `replacing` is `None`. Nets the item names are added to the board.
    ///
    /// Gives the item's key. Nothing changes when a key the item uses belongs to some other
    /// item of the board.
    pub fn insert_into(
        self,
        board: &mut Board,
        replacing: Option<&ItemId>,
    ) -> Result<ItemId, ReadError> {
        let mut old = Vec::new();
        if let Some(root) = replacing
            && let Some(item) = board.item(root)
        {
            old.push(*root);
            old.extend(Board::referenced_ids(item));
        }
        for id in self.ids() {
            if board.item(&id).is_some() && !old.contains(&id) {
                return Err(ReadError::DuplicateId(id));
            }
        }
        // Only an item the board has can be in `children`: a new one isn't looked for.
        let at = replacing.filter(|_| !old.is_empty()).and_then(|root| {
            board
                .children
                .iter()
                .position(|c| matches!(c, BoardChild::Item(i) if i == root))
        });
        for id in &old {
            board.remove_item(id);
        }
        let id = self.parsed.id;
        add_parsed(board, self.parsed, true)?;
        // `add_item` put it last; move it to where the old one was.
        if let Some(at) = at {
            let child = board.children.pop();
            if let Some(child) = child {
                board.children.insert(at.min(board.children.len()), child);
            }
        }
        // The board file holds an embedded file's data once.
        fixup_footprint_embedded_data(board, &id);
        for name in self.net_refs {
            board.find_or_add_net(&name);
        }
        Ok(id)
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
    use lf_board::{Kiid, Pad};

    fn kiid(s: &str) -> Kiid {
        Kiid::parse(s).unwrap()
    }

    const A: &str = "0000000a-0000-0000-0000-000000000000";
    const B: &str = "0000000b-0000-0000-0000-000000000000";

    /// The sections the writer always puts before the items, for a board that has none of
    /// its own: a two-layer board with KiCad's defaults.
    const DEFAULT_SECTIONS: &str = "\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(9 \"F.Adhes\" user \"F.Adhesive\")\n\t\t(11 \"B.Adhes\" user \"B.Adhesive\")\n\t\t(13 \"F.Paste\" user)\n\t\t(15 \"B.Paste\" user)\n\t\t(5 \"F.SilkS\" user \"F.Silkscreen\")\n\t\t(7 \"B.SilkS\" user \"B.Silkscreen\")\n\t\t(1 \"F.Mask\" user)\n\t\t(3 \"B.Mask\" user)\n\t\t(17 \"Dwgs.User\" user \"User.Drawings\")\n\t\t(19 \"Cmts.User\" user \"User.Comments\")\n\t\t(21 \"Eco1.User\" user \"User.Eco1\")\n\t\t(23 \"Eco2.User\" user \"User.Eco2\")\n\t\t(25 \"Edge.Cuts\" user)\n\t\t(27 \"Margin\" user)\n\t\t(31 \"F.CrtYd\" user \"F.Courtyard\")\n\t\t(29 \"B.CrtYd\" user \"B.Courtyard\")\n\t\t(35 \"F.Fab\" user)\n\t\t(33 \"B.Fab\" user)\n\t\t(39 \"User.1\" user)\n\t\t(41 \"User.2\" user)\n\t\t(43 \"User.3\" user)\n\t\t(45 \"User.4\" user)\n\t)\n\t(setup\n\t\t(pad_to_mask_clearance 0)\n\t\t(allow_soldermask_bridges_in_footprints no)\n\t\t(tenting\n\t\t\t(front yes)\n\t\t\t(back yes)\n\t\t)\n\t\t(covering\n\t\t\t(front no)\n\t\t\t(back no)\n\t\t)\n\t\t(plugging\n\t\t\t(front no)\n\t\t\t(back no)\n\t\t)\n\t\t(capping no)\n\t\t(filling no)\n\t\t(pcbplotparams\n\t\t\t(layerselection 0x00000000_00000000_55555555_5755f5ff)\n\t\t\t(plot_on_all_layers_selection 0x00000000_00000000_00000000_00000000)\n\t\t\t(disableapertmacros no)\n\t\t\t(usegerberextensions no)\n\t\t\t(usegerberattributes yes)\n\t\t\t(usegerberadvancedattributes yes)\n\t\t\t(creategerberjobfile yes)\n\t\t\t(dashed_line_dash_ratio 12)\n\t\t\t(dashed_line_gap_ratio 3)\n\t\t\t(svgprecision 4)\n\t\t\t(pngdpi 300)\n\t\t\t(pngantialias yes)\n\t\t\t(plotframeref no)\n\t\t\t(mode 1)\n\t\t\t(useauxorigin no)\n\t\t\t(pdf_front_fp_property_popups yes)\n\t\t\t(pdf_back_fp_property_popups yes)\n\t\t\t(pdf_metadata yes)\n\t\t\t(pdf_single_document no)\n\t\t\t(dxfpolygonmode yes)\n\t\t\t(dxfimperialunits yes)\n\t\t\t(dxfusepcbnewfont yes)\n\t\t\t(psnegative no)\n\t\t\t(psa4output no)\n\t\t\t(plot_black_and_white yes)\n\t\t\t(sketchpadsonfab no)\n\t\t\t(plotpadnumbers no)\n\t\t\t(hidednponfab no)\n\t\t\t(sketchdnponfab yes)\n\t\t\t(crossoutdnponfab yes)\n\t\t\t(subtractmaskfromsilk no)\n\t\t\t(outputformat 1)\n\t\t\t(mirror no)\n\t\t\t(drillshape 1)\n\t\t\t(scaleselection 1)\n\t\t\t(outputdirectory \"\")\n\t\t)\n\t)\n";

    fn board_text(items: &str) -> String {
        format!(
            "(kicad_pcb\n\t(version {SEXPR_BOARD_FILE_VERSION})\n\t(generator \"pcbnew\")\n\t(generator_version \"{}\")\n{DEFAULT_SECTIONS}{items}\t(embedded_fonts no)\n)\n",
            crate::writer::GENERATOR_VERSION
        )
    }

    #[test]
    fn pad_with_a_duplicate_uuid_stays_linked_and_writes_back() {
        // The pad's UUID is the same as the footprint before its owner. Footprints are
        // written in UUID order, so the file is already in that order.
        let text = board_text(&format!(
            "\t(test_footprint\n\t\t(uuid \"{A}\")\n\t)\n\t(test_footprint\n\t\t(uuid \"{B}\")\n\t\t(test_pad\n\t\t\t(uuid \"{A}\")\n\t\t)\n\t)\n"
        ));
        let board = read_board(&text).unwrap();
        let Some(BoardItem::Footprint(fp)) = board.item(&kiid(B)) else {
            panic!("footprint keyed by its UUID");
        };
        assert_eq!(fp.pads.len(), 1);
        let pad_key = fp.pads[0];
        assert_ne!(pad_key, kiid(A), "the item before it holds that key");
        assert!(!pad_key.is_nil());
        assert_eq!(
            board.item(&pad_key),
            Some(&BoardItem::Pad(Box::new({
                let mut pad = Pad::default();
                pad.uuid = Some(kiid(A));
                pad
            })))
        );
        assert!(matches!(
            board.item(&kiid(A)),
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
        assert!(matches!(
            board.item(&keys[0]),
            Some(BoardItem::Footprint(fp)) if fp.uuid.is_none() && fp.pads.is_empty()
        ));
        assert_eq!(write_board(&board).unwrap(), text);
    }
}
