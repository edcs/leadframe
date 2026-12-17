// Ported from KiCad: none (Leadframe's open document: the server's copy of a board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! One open board: the model, its shared history and what is known of its file.

use std::io;
use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, BoardItem, EmbeddedFileType, ItemId, ProjectSettings};
use lf_commit::History;
use lf_geom::EdaAngle;
use lf_inspect::Inspector;
use lf_pcb_io::{WriteError, read_board, read_board_reporting, write_board};
use sha2::{Digest, Sha256};

use crate::error::{ApiError, ErrorCode};
use crate::result::ReadWarning;

/// An open board.
#[derive(Debug, Clone)]
pub struct Document {
    /// The board file, absolute.
    pub path: PathBuf,
    /// The handle clients name the board by: the path relative to the workspace directory.
    pub key: String,
    pub board: Board,
    /// The sibling `.kicad_pro`, or failing that a legacy `.pro` (its text variables only), when
    /// there is one. It is read once and never written.
    pub project: Option<ProjectSettings>,
    pub history: History,
    /// True when the board has changes that aren't saved.
    pub dirty: bool,
    /// The SHA-256 of the file as it was opened or last saved.
    pub disk_hash: [u8; 32],
    /// Why the board can't be saved without loss, if it can't. Set when it is opened, and not
    /// checked again: every edit the API offers changes only what the writer writes and the
    /// reader reads back. A new kind of edit that could make the board lossy (one that
    /// touches raw nodes, say) must set this again after it runs.
    pub lossy: Option<String>,
    /// What the reader left out of the file or changed, as KiCad's reader does, by kind. Set
    /// when it is opened. Saving writes the board as read, without these.
    pub warnings: Vec<ReadWarning>,
    /// The query index of the board, with the project's net settings and text variables. Every
    /// change the document makes (commits, undo and redo) updates it; a reload builds it again.
    pub inspector: Inspector,
}

impl Document {
    /// Reads the board at `path` (absolute), with its project file if it has one, and checks
    /// that it survives a write and a read.
    pub fn open(path: &Path, key: String) -> Result<Document, ApiError> {
        let bytes = std::fs::read(path).map_err(|e| file_error(path, &e))?;
        Document::from_bytes(path, key, bytes)
    }

    /// The board in `bytes`, as [`Document::open`] would read it from `path`.
    pub fn from_bytes(path: &Path, key: String, bytes: Vec<u8>) -> Result<Document, ApiError> {
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| ApiError::io(format!("{} is not UTF-8 text", path.display())))?;
        let (board, drops) = read_board_reporting(&text)
            .map_err(|e| ApiError::io(format!("can't read {}: {e}", path.display())))?;
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut warnings: Vec<ReadWarning> = drops.into_iter().map(ReadWarning::from).collect();
        // A save that died part way leaves its temporary file. Someone else's save may still be
        // writing one, so they are reported, never removed.
        // The browser has no file system to scan.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let strays = lf_pcb_io::stray_temp_files(path).len();
            if strays > 0 {
                warnings.push(ReadWarning {
                    kind: WARN_STRAY_TEMP_FILE.to_string(),
                    count: strays as u64,
                });
            }
        }
        let project_path = path.with_extension("kicad_pro");
        let project =
            if project_path.is_file() {
                let text = std::fs::read_to_string(&project_path)
                    .map_err(|e| file_error(&project_path, &e))?;
                Some(lf_pcb_io::parse_project(&text).map_err(|e| {
                    ApiError::io(format!("can't read {}: {e}", project_path.display()))
                })?)
            } else {
                // A legacy `.pro`, whose text variables KiCad migrates when it opens the board.
                let legacy = path.with_extension("pro");
                match std::fs::read_to_string(&legacy) {
                    Ok(text) => Some(lf_pcb_io::parse_legacy_project(&text)),
                    Err(_) => None,
                }
            };
        let lossy = lossy_reason(&board);
        let inspector = Inspector::with_text_variables(
            &board,
            project
                .as_ref()
                .map(|p| p.net_settings.clone())
                .unwrap_or_default(),
            project
                .as_ref()
                .map(|p| p.text_variables.clone())
                .unwrap_or_default(),
        );
        Ok(Document {
            path: path.to_path_buf(),
            key,
            board,
            project,
            history: History::default(),
            dirty: false,
            disk_hash: sha256(&bytes),
            lossy,
            warnings,
            inspector,
        })
    }

    /// The board's revision.
    pub fn revision(&self) -> u64 {
        self.history.revision()
    }

    /// Replaces the board with the one in `bytes`, read from its file, discarding unsaved
    /// edits and the undo history. The revision rises by one, so it never repeats one that
    /// clients have seen. On an error nothing changes.
    pub fn reload_from(&mut self, bytes: Vec<u8>) -> Result<(), ApiError> {
        let mut fresh = Document::from_bytes(&self.path, self.key.clone(), bytes)?;
        fresh.history = History::starting_at(self.revision() + 1);
        *self = fresh;
        Ok(())
    }

    /// Reads the board's file again. See [`Document::reload_from`].
    pub fn reload(&mut self) -> Result<(), ApiError> {
        let bytes = std::fs::read(&self.path).map_err(|e| file_error(&self.path, &e))?;
        self.reload_from(bytes)
    }

    /// Writes the board to its file. See [`crate::Command::Save`].
    pub fn save(&mut self, force: bool) -> Result<Vec<ReadWarning>, ApiError> {
        if let Some(reason) = &self.lossy {
            return Err(ApiError::new(
                ErrorCode::LossySave,
                format!("saving would lose data: {reason}"),
            ));
        }
        let text = write_board(&self.board).map_err(|e| match e {
            WriteError::Lossy { .. } => ApiError::new(ErrorCode::LossySave, e.to_string()),
            _ => ApiError::internal(format!("the board can't be written: {e}")),
        })?;
        // The file is checked after the board is written out, which takes seconds for a large
        // board, so an edit made meanwhile is still caught. What is left is the moment between
        // this check and the rename: an edit landing there is replaced without a conflict.
        let on_disk = match std::fs::read(&self.path) {
            Ok(bytes) => Some(sha256(&bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(file_error(&self.path, &e)),
        };
        if on_disk != Some(self.disk_hash) && !force {
            return Err(ApiError::new(
                ErrorCode::SaveConflict,
                format!(
                    "{} changed on disk since it was opened or saved; save with force to write over it",
                    self.path.display()
                ),
            ));
        }
        // The hash is the new file's before the rename puts it in place, so a watcher that
        // sees the rename finds the file it expects. A failed write puts the old hash back.
        let before = std::mem::replace(&mut self.disk_hash, sha256(text.as_bytes()));
        if let Err(e) = write_file(&self.path, &text) {
            self.disk_hash = before;
            return Err(file_error(&self.path, &e));
        }
        self.dirty = false;
        Ok(self.save_warnings())
    }

    /// What the writer leaves out of the file on purpose, as KiCad's does: the embedded font
    /// files of a board that doesn't embed its fonts.
    fn save_warnings(&self) -> Vec<ReadWarning> {
        let fonts = if self.board.embedded_fonts {
            0
        } else {
            self.board
                .embedded_files
                .values()
                .filter(|f| f.file_type == EmbeddedFileType::Font)
                .count()
        };
        if fonts == 0 {
            return Vec::new();
        }
        vec![ReadWarning {
            kind: WARN_EMBEDDED_FONT_NOT_SAVED.to_string(),
            count: fonts as u64,
        }]
    }
}

/// A temporary file beside the board that a save left behind, found when the board was read.
pub const WARN_STRAY_TEMP_FILE: &str = "stray_temp_file";

/// A font file embedded in a board whose `embedded_fonts` is off, left out of the saved file.
pub const WARN_EMBEDDED_FONT_NOT_SAVED: &str = "embedded_font_not_saved";

/// Why writing this board and reading it back wouldn't give the same model, if it wouldn't.
/// Models are compared, not bytes, because a file in an older format changes when it is saved.
/// Nodes kept raw are written back unchanged, so they don't count. What KiCad's own save and
/// load change on purpose ([`lf_pcb_io::normalise_as_saved`]) doesn't count, and nor does the
/// order of the lists the writer sorts.
///
/// The round trip goes through [`lf_pcb_io::write_board_transport`], which writes every arena
/// key as the item's UUID, so items the file gave no UUID come back under the keys they have
/// now rather than keys made up in a different read order. Each item's file UUID is then put
/// back, so the comparison sees what a saved file holds. The transport text differs from the
/// saved file only in those UUIDs, and writing it fails exactly when saving would.
pub fn lossy_reason(board: &Board) -> Option<String> {
    let text = match lf_pcb_io::write_board_transport(board) {
        Ok(text) => text,
        Err(e) => return Some(e.to_string()),
    };
    let mut again = match read_board(&text) {
        Ok(board) => board,
        Err(e) => return Some(format!("the written file can't be read back: {e}")),
    };
    drop(text);
    // The header records the format, which a save always moves to the current one.
    again.header = board.header.clone();
    let ids: Vec<ItemId> = again.items().map(|(id, _)| *id).collect();
    for id in ids {
        if let (Some(original), Some(item)) = (board.item(&id), again.item_mut(&id)) {
            item.set_file_uuid(original.file_uuid());
        }
    }
    // A save changes some things on purpose, as KiCad's does; compare with those applied.
    let (a, b) = (
        canonical(&lf_pcb_io::normalise_as_saved_keeping_keys(board)),
        canonical(&again),
    );
    (a != b).then(|| {
        format!(
            "the written file reads back differently: {}",
            first_difference(&a, &b)
        )
    })
}

/// Where two boards first differ, for the message.
fn first_difference(a: &Board, b: &Board) -> String {
    for (id, item) in a.items() {
        match b.item(id) {
            None => return format!("{} {id} is missing", crate::view::kind_name(item)),
            Some(other) if other != item => {
                return format!("{} {id} changes", crate::view::kind_name(item));
            }
            _ => {}
        }
    }
    if a.items().count() != b.items().count() {
        return "items are added".to_string();
    }
    if a.children != b.children {
        return "the order or raw content of the top-level items changes".to_string();
    }
    let setup_less_net_classes = |board: &Board| {
        let mut settings = board.design_settings.clone();
        settings.net_settings = Default::default();
        settings
    };
    let fields: [(&str, bool); 10] = [
        ("the page settings", a.page == b.page),
        ("the title block", a.title_block == b.title_block),
        ("the layers", a.layers == b.layers),
        (
            "the setup",
            setup_less_net_classes(a) == setup_less_net_classes(b),
        ),
        (
            "the net classes, which KiCad moves to the project file,",
            a.design_settings.net_settings == b.design_settings.net_settings,
        ),
        ("the properties", a.properties == b.properties),
        ("the variants", a.variants == b.variants),
        ("the nets", a.nets == b.nets),
        ("the embedded files", a.embedded_files == b.embedded_files),
        (
            "the teardrop settings",
            a.legacy_teardrops == b.legacy_teardrops,
        ),
    ];
    fields
        .iter()
        .find(|(_, same)| !same)
        .map_or("the board settings change".to_string(), |(name, _)| {
            format!("{name} change")
        })
}

/// The board with every list the writer sorts put in one fixed order: the top-level
/// children, each footprint's children, group and generator members, and the nets.
fn canonical(board: &Board) -> Board {
    let mut board = board.clone();
    let text = |node: &lf_sexpr::Node| lf_sexpr::to_kicad_text(node);
    board.children.sort_by_cached_key(|child| match child {
        BoardChild::Item(id) => (0, id.as_bytes().to_vec()),
        BoardChild::Raw(node) => (1, text(node).into_bytes()),
    });
    board.nets.sort_by(|a, b| a.name.cmp(&b.name));
    let ids: Vec<ItemId> = board.items().map(|(id, _)| *id).collect();
    for id in ids {
        match board.item_mut(&id) {
            Some(BoardItem::Footprint(fp)) => {
                for list in [
                    &mut fp.fields,
                    &mut fp.drawings,
                    &mut fp.pads,
                    &mut fp.zones,
                    &mut fp.points,
                    &mut fp.groups,
                    &mut fp.constraints,
                ] {
                    list.sort();
                }
                // A raw child's index is where the file had it, which the writer decides.
                for (index, _) in &mut fp.raw {
                    *index = 0;
                }
                fp.raw.sort_by_cached_key(|(_, node)| text(node));
            }
            Some(BoardItem::Group(group)) => group.members.sort(),
            Some(BoardItem::Generator(generator)) => generator.members.sort(),
            Some(BoardItem::Pad(pad)) => pad.lib_orientation = settle(pad.lib_orientation),
            Some(BoardItem::Text(text)) => settle_text(&mut text.text),
            Some(BoardItem::Field(field)) => settle_text(&mut field.text.text),
            Some(BoardItem::TextBox(text_box)) => settle_text(&mut text_box.text),
            Some(BoardItem::Dimension(dimension)) => settle_text(&mut dimension.text.text),
            _ => {}
        }
    }
    board
}

/// An angle as an orientation in `[0, 360)`, to a billionth of a degree. A footprint child's
/// angle is written relative to the footprint and read back added to it, so the round trip
/// can move it by a rounding error, or by a turn, without changing what the board means.
fn settle(angle: EdaAngle) -> EdaAngle {
    let mut degrees = (angle.0.rem_euclid(360.0) * 1e9).round() / 1e9;
    if degrees >= 360.0 {
        degrees -= 360.0;
    }
    EdaAngle(degrees + 0.0)
}

fn settle_text(text: &mut lf_board::EdaText) {
    text.attributes.angle = settle(text.attributes.angle);
    if let Some(cache) = &mut text.render_cache {
        cache.angle = settle(cache.angle);
    }
}

/// The SHA-256 of a file's bytes, as [`Document::disk_hash`] holds it.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub(crate) fn file_error(path: &Path, e: &io::Error) -> ApiError {
    let message = format!("{}: {e}", path.display());
    if e.kind() == io::ErrorKind::NotFound {
        ApiError::not_found(message)
    } else {
        ApiError::io(message)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_file(path: &Path, text: &str) -> io::Result<()> {
    lf_pcb_io::save_atomic(path, text)
}

#[cfg(target_arch = "wasm32")]
fn write_file(_path: &Path, _text: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this build has no file system",
    ))
}
