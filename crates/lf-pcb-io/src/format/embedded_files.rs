// Ported from KiCad: common/embedded_files.cpp (EMBEDDED_FILES::WriteEmbeddedFiles, ClearEmbeddedFonts), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (the embedded files and fonts at the end of format( const BOARD* ), FormatBoardToFormatter) @ 97647cd
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A board whose fonts are to be embedded keeps the font files it holds, where KiCad first adds the font files its text uses (`BOARD::EmbedFonts`), which needs the fonts the text names, and they aren't loaded here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `embedded_files` and `embedded_fonts`.

use std::collections::BTreeMap;

use lf_board::{Board, BoardItem, EmbeddedFile, EmbeddedFileType};
use lf_sexpr::Node;

use super::header::{boolean, list, sym, text};

/// The width of a line of base64 data, `MIME_BASE64_LENGTH`.
const LINE: usize = 76;

/// `WriteEmbeddedFiles`: the files that hold data, or `None` when none does. The data is
/// written when `with_data` is.
pub(crate) fn format_embedded_files<'a>(
    files: impl Iterator<Item = &'a EmbeddedFile>,
    with_data: bool,
) -> Option<Node> {
    let mut items = vec![sym("embedded_files")];
    for file in files.filter(|f| !f.data.is_empty()) {
        let mut parts = vec![
            list("name", vec![text(&file.name)]),
            list("type", vec![sym(file.file_type.token())]),
        ];
        if with_data {
            parts.push(format_data(&file.data));
        }
        parts.push(list("checksum", vec![text(&file.checksum)]));
        items.push(list("file", parts));
    }
    (items.len() > 1).then_some(Node::List(items))
}

/// `(data |first line ... last line|)`.
fn format_data(data: &str) -> Node {
    let lines: Vec<&str> = data
        .as_bytes()
        .chunks(LINE)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect();
    let last = lines.len().saturating_sub(1);
    let mut items = vec![sym("data")];
    for (n, line) in lines.iter().enumerate() {
        let open = if n == 0 { "|" } else { "" };
        let close = if n == last { "|" } else { "" };
        items.push(sym(&format!("{open}{line}{close}")));
    }
    Node::List(items)
}

/// `(embedded_fonts yes|no)` and the board's own files as it holds them, font files and all,
/// without its footprints'.
pub(crate) fn format_own_embedded(board: &Board) -> (Node, Option<Node>) {
    (
        boolean("embedded_fonts", board.embedded_fonts),
        format_embedded_files(board.embedded_files.values(), true),
    )
}

/// The end of `format( const BOARD* )`: `(embedded_fonts yes|no)`, then the board's files and
/// those of its footprints, taken in the order the footprints are written. A board that
/// doesn't embed its fonts drops the font files (`ClearEmbeddedFonts`).
pub(crate) fn format_board_embedded(
    board: &Board,
    footprints: &[&BoardItem],
) -> (Node, Option<Node>) {
    let fonts = boolean("embedded_fonts", board.embedded_fonts);
    let mut files: BTreeMap<&str, &EmbeddedFile> = BTreeMap::new();
    let keep = |f: &EmbeddedFile| board.embedded_fonts || f.file_type != EmbeddedFileType::Font;
    for (name, file) in &board.embedded_files {
        if keep(file) {
            files.insert(name, file);
        }
    }
    // `AddFile` doesn't replace a file the collection already has.
    for item in footprints {
        if let BoardItem::Footprint(fp) = item {
            for (name, file) in &fp.embedded_files {
                files.entry(name).or_insert(file);
            }
        }
    }
    (fonts, format_embedded_files(files.into_values(), true))
}
