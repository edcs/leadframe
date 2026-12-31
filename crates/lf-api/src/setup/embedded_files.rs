// Ported from KiCad: common/dialogs/panel_embedded_files.cpp (PANEL_EMBEDDED_FILES constructor: the footprints' files it lists; TransferDataToWindow, TransferDataFromWindow, onFontEmbedClick, AddEmbeddedFile, RemoveEmbeddedFile), common/embedded_files.cpp (EMBEDDED_FILES::AddFile), pcbnew/dialogs/dialog_board_setup.cpp (the page's inherited files), pcbnew/board.cpp (BOARD::RunOnNestedEmbeddedFiles, GetFonts, EmbedFonts), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (SaveBoard: the fonts embedded before a save) @ 97647cd
// Deliberate differences: the grid is a list given whole, and a new file comes as its bytes. Its type follows its name, as KiCad's does, unless one is given. A new file of a name the list keeps is refused unless the content is the same, where the panel asks whether to replace it; leaving the kept entry out replaces it. A footprint's own file left out stays without the panel's message. The question about footprints is the field `delete_from_footprints`, whose default is the question's (Yes), and answered No it doesn't end the check of the other files. KiCad's list changes at each click of "Embed fonts"; here only a box that differs from the board's does anything, and `leaves_on_embed` says beforehand what ticking takes out. A font the text takes from an embedded file keeps that file, where KiCad adds it again under the name of the copy it extracted. Where the server finds no fonts, ticking "Embed fonts" keeps the board's font files and adds none. A save adds the used fonts to the file it writes and leaves the board in memory as it was, where KiCad's board holds them too.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Board Data > Embedded Files: the board's own files and `embedded_fonts`.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::eda_text::is_stroke_font_name;
use lf_board::footprint::{EmbeddedFile, EmbeddedFileType};
use lf_board::outline_text::text_of;
use lf_board::{Board, BoardChild, BoardEmbedded, BoardItem, FontFile, FontResolver};
use lf_commit::Change;
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct EmbeddedFiles;

const NAME: &str = "embedded_files";

const TYPES: [EmbeddedFileType; 5] = [
    EmbeddedFileType::Datasheet,
    EmbeddedFileType::Font,
    EmbeddedFileType::Model,
    EmbeddedFileType::Worksheet,
    EmbeddedFileType::Other,
];

impl SetupPage for EmbeddedFiles {
    const NAME: &'static str = NAME;

    /// `TransferDataToWindow`: the board's files, and those only its footprints hold
    /// (`inherited`), by name.
    fn get(doc: &Document) -> Value {
        let nested = footprint_files(doc);
        let board = &doc.board.embedded_files;
        let leaving = leaving_on_embed(doc);
        let names: BTreeSet<&str> = board
            .keys()
            .map(String::as_str)
            .chain(nested.keys().copied())
            .collect();
        let files: Vec<Value> = names
            .into_iter()
            .filter_map(|name| {
                let own = board.get(name);
                let file = own.or_else(|| nested.get(name).copied())?;
                let size = lf_pcb_io::embedded_file_content(file).map_or(0, |data| data.len());
                let mut row = Map::new();
                row.insert("name".into(), json!(name));
                row.insert("type".into(), json!(file.file_type.token()));
                row.insert("size".into(), json!(size));
                if own.is_none() {
                    row.insert("inherited".into(), json!(true));
                }
                if nested.contains_key(name) {
                    row.insert("in_footprints".into(), json!(true));
                }
                if leaving.contains(name) {
                    row.insert("leaves_on_embed".into(), json!(true));
                }
                Some(Value::Object(row))
            })
            .collect();
        json!({"embed_fonts": doc.board.embedded_fonts, "files": files})
    }

    /// `TransferDataFromWindow`: the list replaces the board's files, and the files that go
    /// leave the footprints too unless told otherwise.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(
            NAME,
            fields,
            &["embed_fonts", "files", "delete_from_footprints"],
        )?;
        let flag = |field: &str| {
            fields
                .get(field)
                .map(|v| {
                    v.as_bool()
                        .ok_or_else(|| invalid(format!("{field} must be true or false")))
                })
                .transpose()
        };
        let before = doc.board.embedded();
        let nested = footprint_files(doc);
        let fonts = flag("embed_fonts")?.unwrap_or(before.fonts);
        let delete = flag("delete_from_footprints")?.unwrap_or(true);

        let (mut files, added) = match fields.get("files") {
            Some(list) => listed(list, &before.files, &nested)?,
            None => (before.files.clone(), BTreeMap::new()),
        };
        // The box's click (`onFontEmbedClick`) takes the font files out and, ticked, puts in
        // those of the fonts the text uses. Without a font lookup they can't be told, so
        // ticking keeps what there is.
        if before.fonts != fonts {
            let used = match doc.fonts() {
                Some(lookup) if fonts => Some(used_fonts(&doc.board, lookup.as_ref())),
                _ => None,
            };
            if !fonts || used.is_some() {
                files.retain(|name, f| {
                    f.file_type != EmbeddedFileType::Font
                        || used.as_ref().is_some_and(|u| u.embedded.contains(name))
                });
            }
            files.extend(used.into_iter().flat_map(UsedFonts::files));
        }
        files.extend(added);

        let removed: BTreeSet<&str> = before
            .files
            .keys()
            .filter(|name| !files.contains_key(*name))
            .map(String::as_str)
            .collect();
        let changes = if delete {
            without(doc, &removed)
        } else {
            Vec::new()
        };
        let after = BoardEmbedded { fonts, files };
        Ok(StagedSetup {
            embedded: (after != before).then_some(after),
            changes,
            ..StagedSetup::default()
        })
    }
}

/// The fonts the board's own text uses that may be embedded (`BOARD::GetFonts`, which leaves
/// footprints' text out): the embedded files among them, and the system's files.
struct UsedFonts {
    embedded: BTreeSet<String>,
    system: BTreeMap<String, Vec<u8>>,
}

impl UsedFonts {
    /// The system's files as embedded font files.
    fn files(self) -> impl Iterator<Item = (String, EmbeddedFile)> {
        self.system.into_iter().filter_map(|(name, data)| {
            let file = lf_pcb_io::embed_file(&name, EmbeddedFileType::Font, &data)?;
            Some((name, file))
        })
    }
}

fn used_fonts(board: &Board, fonts: &dyn FontResolver) -> UsedFonts {
    let faces: BTreeSet<(&str, bool, bool)> = board
        .children
        .iter()
        .filter_map(|child| match child {
            BoardChild::Item(id) => text_of(board.item(id)?),
            BoardChild::Raw(_) => None,
        })
        .map(|text| {
            let a = &text.attributes;
            (a.font_name.as_str(), a.bold, a.italic)
        })
        .filter(|(face, ..)| !is_stroke_font_name(face))
        .collect();
    let mut used = UsedFonts {
        embedded: BTreeSet::new(),
        system: BTreeMap::new(),
    };
    for (face, bold, italic) in faces {
        match fonts.embeddable_file(face, bold, italic, &board.embedded_files) {
            Some(FontFile::Embedded(name)) => {
                used.embedded.insert(name);
            }
            Some(FontFile::System { name, data }) => {
                used.system.insert(name, data);
            }
            None => {}
        }
    }
    used
}

/// The board's font files that ticking "Embed fonts" takes out, so that the panel can ask about
/// those footprints hold before OK: empty while the box is ticked, or without a font lookup.
fn leaving_on_embed(doc: &Document) -> BTreeSet<&str> {
    let mut fonts = doc
        .board
        .embedded_files
        .iter()
        .filter(|(_, f)| f.file_type == EmbeddedFileType::Font)
        .map(|(name, _)| name.as_str())
        .peekable();
    if doc.board.embedded_fonts || fonts.peek().is_none() {
        return BTreeSet::new();
    }
    let Some(lookup) = doc.fonts() else {
        return BTreeSet::new();
    };
    let used = used_fonts(&doc.board, lookup.as_ref());
    fonts
        .filter(|name| !used.embedded.contains(*name) && !used.system.contains_key(*name))
        .collect()
}

/// The board as a save writes it when it embeds its fonts and lacks some its text uses
/// (`BOARD::EmbedFonts`, which adds no file of a name already there); `None` when the board is
/// written as it is.
pub(crate) fn with_used_fonts(doc: &Document) -> Option<Board> {
    if !doc.board.embedded_fonts {
        return None;
    }
    let mut used = used_fonts(&doc.board, doc.fonts()?.as_ref());
    used.system
        .retain(|name, _| !doc.board.embedded_files.contains_key(name));
    if used.system.is_empty() {
        return None;
    }
    let mut board = doc.board.clone();
    board.embedded_files.extend(used.files());
    Some(board)
}

/// The files the board's footprints hold, by name (`m_inheritedFiles`): the first of a name
/// that has data, as the writer takes them.
fn footprint_files(doc: &Document) -> BTreeMap<&str, &EmbeddedFile> {
    let mut footprints: Vec<_> = doc
        .board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => Some((id, fp)),
            _ => None,
        })
        .collect();
    footprints.sort_by_key(|(id, _)| **id);
    let mut files: BTreeMap<&str, &EmbeddedFile> = BTreeMap::new();
    for (_, fp) in footprints {
        for (name, file) in &fp.embedded_files {
            let held = files.entry(name).or_insert(file);
            if held.data.is_empty() {
                *held = file;
            }
        }
    }
    files
}

/// The board's files as `list` leaves them: those it keeps, and apart, those it adds.
type Listed = (
    BTreeMap<String, EmbeddedFile>,
    BTreeMap<String, EmbeddedFile>,
);

fn listed(
    list: &Value,
    board: &BTreeMap<String, EmbeddedFile>,
    nested: &BTreeMap<&str, &EmbeddedFile>,
) -> Result<Listed, ApiError> {
    let rows = list.as_array().ok_or_else(shape)?;
    let mut kept = BTreeMap::new();
    let mut named = BTreeSet::new();
    let mut added: BTreeMap<String, EmbeddedFile> = BTreeMap::new();
    for row in rows {
        let row = row.as_object().ok_or_else(shape)?;
        let name = row.get("name").and_then(Value::as_str).ok_or_else(shape)?;
        if let Some(data) = row.get("data_base64") {
            let file = new_file(name, row, data)?;
            if let Some(other) = added.insert(name.to_string(), file)
                && other.checksum != added[name].checksum
            {
                return Err(already(name));
            }
            continue;
        }
        if row.len() != 1 {
            return Err(shape());
        }
        if !named.insert(name) {
            return Err(already(name));
        }
        if let Some(file) = board.get(name) {
            kept.insert(name.to_string(), file.clone());
        } else if !nested.contains_key(name) {
            return Err(invalid(format!("there is no embedded file named {name:?}")));
        }
    }
    // A name that stays takes no other content (`AddEmbeddedFile`): the same content is the
    // file already there.
    let mut fresh = BTreeMap::new();
    for (name, file) in added {
        let there = kept.get(&name).or_else(|| {
            nested
                .get(name.as_str())
                .copied()
                .filter(|_| !board.contains_key(&name))
        });
        match there {
            Some(there) if there.checksum == file.checksum => {}
            Some(_) => return Err(already(&name)),
            None => {
                fresh.insert(name, file);
            }
        }
    }
    Ok((kept, fresh))
}

/// `EMBEDDED_FILES::AddFile` of the file a row brings.
fn new_file(name: &str, row: &Map<String, Value>, data: &Value) -> Result<EmbeddedFile, ApiError> {
    if row
        .keys()
        .any(|k| !["name", "type", "data_base64"].contains(&k.as_str()))
    {
        return Err(shape());
    }
    let file_type = match row.get("type") {
        None => type_of(name),
        Some(t) => TYPES
            .into_iter()
            .find(|known| t.as_str() == Some(known.token()))
            .ok_or_else(|| {
                invalid("a file's type is datasheet, font, model, worksheet or other".into())
            })?,
    };
    let data = data.as_str().ok_or_else(shape)?;
    let failed = || invalid(format!("Failed to add file '{name}'."));
    // A name is a file's name alone (`wxFileName::GetFullName`).
    if matches!(name, "" | "." | "..") || name.contains(['/', '\0']) {
        return Err(failed());
    }
    let data = lf_pcb_io::decode_base64(data).ok_or_else(failed)?;
    lf_pcb_io::embed_file(name, file_type, &data).ok_or_else(failed)
}

/// The type `AddFile` gives a file by its extension.
fn type_of(name: &str) -> EmbeddedFileType {
    let extension = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => extension.to_ascii_uppercase(),
        _ => String::new(),
    };
    match extension.as_str() {
        "STP" | "STPZ" | "STEP" | "WRL" | "WRZ" => EmbeddedFileType::Model,
        "WOFF" | "WOFF2" | "TTF" | "OTF" => EmbeddedFileType::Font,
        "PDF" => EmbeddedFileType::Datasheet,
        "KICAD_WKS" => EmbeddedFileType::Worksheet,
        _ => EmbeddedFileType::Other,
    }
}

/// The footprints that hold a file of `names`, without them.
fn without(doc: &Document, names: &BTreeSet<&str>) -> Vec<Change> {
    if names.is_empty() {
        return Vec::new();
    }
    doc.board
        .items()
        .filter_map(|(id, item)| {
            let BoardItem::Footprint(fp) = item else {
                return None;
            };
            if !fp.embedded_files.keys().any(|n| names.contains(n.as_str())) {
                return None;
            }
            let mut after = fp.clone();
            after
                .embedded_files
                .retain(|n, _| !names.contains(n.as_str()));
            Some(Change {
                id: *id,
                before: Some(item.clone()),
                after: Some(BoardItem::Footprint(after)),
            })
        })
        .collect()
}

fn already(name: &str) -> ApiError {
    invalid(format!(
        "A file named '{name}' is already embedded, but the file on disk has different content."
    ))
}

fn shape() -> ApiError {
    invalid(
        "files is a list of {\"name\": ...} to keep a file, or {\"name\": ..., \"type\": ..., \
         \"data_base64\": ...} to add one, type left out to follow the name"
            .into(),
    )
}

fn invalid(message: String) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}
