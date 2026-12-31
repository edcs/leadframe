// Ported from KiCad: common/embedded_files.cpp (EMBEDDED_FILES_PARSER::ParseEmbedded), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (the `embedded_files` and `embedded_fonts` tokens of the board and of a footprint), pcbnew/board.cpp (BOARD::FixupEmbeddedData) @ 97647cd
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children", and the data between bars is the symbols the lexer gives for it, joined. A section that fails to parse is cut short where it failed, as KiCad does after it records a warning; the warning itself isn't kept. A file's data is decoded and its checksum checked and replaced as `DecompressAndDecode` does, and the decoded content is then dropped.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `embedded_files`.

use std::collections::BTreeMap;

use lf_board::{Board, BoardItem, EmbeddedFile, EmbeddedFileType};
use lf_sexpr::Node;

use super::header::atom;
use crate::embedded::decompress_and_decode;

/// `EMBEDDED_FILES_PARSER::ParseEmbedded`. The files read before the first fault are returned;
/// the rest of the section is dropped. A file already in `files` keeps its place, as `AddFile`
/// doesn't replace one.
pub(crate) fn parse_embedded_files(args: &[Node], files: &mut BTreeMap<String, EmbeddedFile>) {
    for file_node in args {
        let Ok(file) = parse_file(file_node) else {
            return;
        };
        // A `(file)` with no name adds nothing.
        let Some(mut file) = file else {
            continue;
        };
        if !file.data.is_empty() && decompress_and_decode(&mut file).is_err() {
            return;
        }
        files.entry(file.name.clone()).or_insert(file);
    }
}

/// One `(file ...)`, `Ok(None)` when it names nothing.
fn parse_file(node: &Node) -> Result<Option<EmbeddedFile>, ()> {
    if node.head() != Some("file") {
        return Err(());
    }
    let mut file: Option<EmbeddedFile> = None;
    for part in node.children() {
        let head = part.head().ok_or(())?;
        let a = part.children();
        match head {
            "name" => {
                let name = a.first().and_then(atom).ok_or(())?.to_string();
                file = Some(EmbeddedFile {
                    name,
                    ..EmbeddedFile::default()
                });
            }
            "type" => {
                let f = file.as_mut().ok_or(())?;
                f.file_type = match a.first() {
                    Some(Node::Symbol(s)) => match s.as_str() {
                        "datasheet" => EmbeddedFileType::Datasheet,
                        "font" => EmbeddedFileType::Font,
                        "model" => EmbeddedFileType::Model,
                        "worksheet" => EmbeddedFileType::Worksheet,
                        "other" => EmbeddedFileType::Other,
                        _ => return Err(()),
                    },
                    _ => return Err(()),
                };
            }
            "checksum" => {
                let f = file.as_mut().ok_or(())?;
                f.checksum = match a.first() {
                    Some(Node::Symbol(s) | Node::Str(s)) => s.clone(),
                    _ => return Err(()),
                };
            }
            "data" => {
                let f = file.as_mut().ok_or(())?;
                // A `(data)` with nothing in it comes from a bug in the 9.0.0 writer.
                if a.is_empty() {
                    continue;
                }
                let mut joined = String::new();
                for chunk in a {
                    match chunk {
                        Node::Symbol(s) | Node::Str(s) => joined.push_str(s),
                        _ => return Err(()),
                    }
                }
                let inner = joined
                    .strip_prefix('|')
                    .and_then(|s| s.strip_suffix('|'))
                    .ok_or(())?;
                if inner.contains('|') {
                    return Err(());
                }
                f.data = inner.to_string();
            }
            _ => return Err(()),
        }
    }
    Ok(file)
}

/// `BOARD::FixupEmbeddedData`: a footprint's file of the same name as one of the board's takes
/// the board's data and checksum, since the board file holds the data once.
pub(crate) fn fixup_embedded_data(board: &mut Board) {
    if board.embedded_files.is_empty() {
        return;
    }
    let ids: Vec<_> = board
        .items()
        .filter(|(_, i)| matches!(i, BoardItem::Footprint(_)))
        .map(|(id, _)| *id)
        .collect();
    for id in ids {
        fixup_footprint_embedded_data(board, &id);
    }
}

/// [`fixup_embedded_data`] for the one footprint `id`. A footprint with no embedded files is
/// left alone, and one with some is edited in a way that keeps the board's indices.
pub(crate) fn fixup_footprint_embedded_data(board: &mut Board, id: &lf_board::ItemId) {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) if !fp.embedded_files.is_empty() => {}
        _ => return,
    }
    let files = board.embedded_files.clone();
    board.edit_item(id, |item| {
        if let BoardItem::Footprint(fp) = item {
            fill_footprint_embedded_data(&files, fp);
        }
    });
}

/// [`fixup_footprint_embedded_data`] for a footprint not yet on the board, given the board's
/// files.
pub fn fill_footprint_embedded_data(
    files: &std::collections::BTreeMap<String, lf_board::EmbeddedFile>,
    fp: &mut lf_board::Footprint,
) {
    for (name, file) in &mut fp.embedded_files {
        if let Some(board_file) = files.get(name) {
            file.data.clone_from(&board_file.data);
            file.checksum.clone_from(&board_file.checksum);
        }
    }
}
