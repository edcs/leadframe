// Ported from KiCad: none (Leadframe's command dispatcher)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Running commands against open boards.
//!
//! An edit is staged against the board as it is: the transform runs on the board, the states
//! of the footprint and everything it owns are taken before and after, and the board is put
//! back. Those states become a [`Commit`], which the history applies, so every change goes
//! through `lf_commit::apply` and can be undone.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Component, Path, PathBuf};

use crate::text_layout::check_layout;
use lf_board::outline_text::{needs_layout, text_of};
use lf_board::{Board, BoardChild, BoardError, BoardItem, FontResolver, Footprint, ItemId, Kiid};
use lf_commit::{Change, Commit, Origin, SetupChange, apply, revert};
use lf_geom::{EdaAngle, Vector2I, mm_to_iu};
use lf_inspect::{
    ConnectionError, Frame, GeometryOptions, HoleClass, KINDS, MeasureError, MeasureTarget,
    OutlineOptions, PointMm, Query, QueryError, ResolvedFrame, board_outline, connected_list,
    item_net, item_properties, net_list_with, pad_by_ref, unconnected_list,
};
use lf_library::Libraries;
use lf_pcb_io::FootprintTexts;
use serde::Serialize;
use serde_json::Value;

use crate::actions::{
    StagedDuplicate, StagedGroup, StagedTransform, is_transform, stage_duplicate,
    stage_group_items, stage_justify_text, stage_swap_pad_nets, stage_transform, stage_ungroup,
};
use crate::clipboard::{StagedPaste, copy_items, stage_paste};
use crate::command::{Command, Envelope, MAX_BATCH_STEPS, MeasureEnd};
use crate::describe::{Target, describe_properties};
use crate::document::{Document, Fonts, file_error};
use crate::edit::{
    AddRequest, DeleteRequest, NewItemDefaults, Request, Staged, StagedAdd, stage_add_items,
    stage_delete_items, stage_set_properties,
};
use crate::error::{ApiError, ErrorCode};
use crate::new_board::new_board;
use crate::result::{
    AddItemsResult, BoardInfo, BoardSetupPage, BoardSummary, ChangeSet, ChangeTrackLayerResult,
    ChangeTrackWidthResult, ChangedItem, CleanupTracksAndViasResult, CopyItemsResult,
    DuplicateItemsResult, EditTextAndGraphicsResult, EditTracksAndViasResult, ExchangeReport,
    FootprintList, FoundItems, GroupItemsResult, ItemDetail, ItemSummary, LayerInfo, Measured,
    MirrorItemsResult, Mutation, OpenBoards, OutlineResult, PasteResult, PlaceFootprintResult,
    RemoveUnusedPadsResult, Saved, SetPropertiesResult, SetupChanged, SetupMutation, Short,
};
use crate::setup;
use crate::tools::models::stage_set_footprint_models;
use crate::tools::padstack::{pad_stack, stage_set_padstack, via_stack};
use crate::tools::zone_settings::{stage_set_zone_settings, zone_settings};
use crate::tools::{
    StagedCleanup, StagedGraphicEdit, StagedNetEdit, StagedTrackChange, StagedTrackEdit,
    StagedUnusedPads, is_net_command, stage_change_track_layer, stage_change_track_width,
    stage_cleanup_tracks_and_vias, stage_edit_text_and_graphics, stage_edit_tracks_and_vias,
    stage_net_command, stage_remove_unused_pads,
};
use crate::view;

/// The largest coordinate a board holds, in millimetres: `i32::MAX` nanometres.
const MAX_MM: f64 = i32::MAX as f64 / lf_geom::IU_PER_MM;

/// What a command returns: its result as JSON, and the change set to send every client when
/// it changed the board.
pub type Outcome = (Value, Option<ChangeSet>);

/// What a step does to the board's net list, besides its items.
#[derive(Debug, Default)]
struct NetListChange {
    /// Nets the board lacked, added at the end of its list.
    added: Vec<String>,
    /// Nets renamed, each from its old name to its new one, in order.
    renamed: Vec<(String, String)>,
    /// Nets taken off.
    removed: Vec<String>,
}

impl NetListChange {
    fn added(added: Vec<String>) -> NetListChange {
        NetListChange {
            added,
            ..NetListChange::default()
        }
    }

    /// Every net name it adds, renames or removes.
    fn names(&self) -> Vec<String> {
        let mut names = self.added.clone();
        for (from, to) in &self.renamed {
            names.push(from.clone());
            names.push(to.clone());
        }
        names.extend(self.removed.iter().cloned());
        names
    }
}

/// The frame a command's coordinates are in: placed on the board, and the frame to echo in
/// the result, which is the one the command was given, if any.
struct InFrame {
    resolved: ResolvedFrame,
    echo: Option<Frame>,
}

impl InFrame {
    /// The page frame, not echoed: what every command had before frames.
    fn page(board: &Board) -> InFrame {
        InFrame {
            resolved: Frame::default().resolve(board),
            echo: None,
        }
    }

    /// The frame a command gave, which must place its origin on the board.
    fn given(board: &Board, frame: Option<Frame>) -> Result<InFrame, ApiError> {
        if let Some(frame) = &frame {
            frame_check(frame)?;
        }
        Ok(InFrame {
            resolved: frame.unwrap_or_default().resolve(board),
            echo: frame,
        })
    }
}

/// The open boards of one workspace directory. `open_board` can only open files inside it.
#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
    documents: Vec<Document>,
    /// The libraries every board here reads, when not this machine's KiCad's.
    libraries: Option<Arc<Libraries>>,
    /// The font lookup every board here lays outline-font text out with.
    fonts: Fonts,
}

impl Workspace {
    pub fn new(root: impl AsRef<Path>) -> Workspace {
        Workspace {
            root: root.as_ref().to_path_buf(),
            documents: Vec::new(),
            libraries: None,
            fonts: Fonts::default(),
        }
    }

    /// Reads libraries from `libraries` for every board here, open now or opened later, instead
    /// of this machine's KiCad configuration.
    pub fn set_libraries(&mut self, libraries: Arc<Libraries>) {
        for document in &mut self.documents {
            document.set_libraries(libraries.clone());
        }
        self.libraries = Some(libraries);
    }

    /// Finds outline fonts with `fonts` for every board here, open now or opened later. Without
    /// it boards find none: a change to an outline-font text's font, size, style, angle,
    /// mirroring or justification is refused, and so is new outline-font text without glyphs,
    /// as they are where `fonts` finds nothing for a face (see `crate::text_layout`).
    ///
    /// Each open board's outline-font text is laid out again at once, replacing its caches
    /// outside the history: an undo of an earlier edit would then put back glyphs from before.
    /// Call it before any edits, as the server does when it starts.
    pub fn set_fonts(&mut self, fonts: Arc<dyn FontResolver>) {
        for document in &mut self.documents {
            document.set_fonts(fonts.clone());
        }
        self.fonts = Fonts(Some(fonts));
    }

    /// Gives a board this workspace's libraries and fonts.
    fn equip(&self, document: &mut Document) {
        if let Some(libraries) = &self.libraries {
            document.set_libraries(libraries.clone());
        }
        if let Some(fonts) = &self.fonts.0 {
            document.set_fonts(fonts.clone());
        }
    }

    /// The workspace directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The open boards, in the order they were opened.
    pub fn documents(&self) -> &[Document] {
        &self.documents
    }

    /// Runs one command. A refused command changes nothing.
    pub fn execute(&mut self, envelope: Envelope, origin: Origin) -> Result<Outcome, ApiError> {
        match &envelope.command {
            Command::OpenBoard { path } => {
                let index = self.open(path)?;
                Ok((to_json(&board_info(&self.documents[index]))?, None))
            }
            Command::NewBoard {
                path,
                copper_layers,
            } => {
                let documents = &self.documents;
                let mut document = new_board(&self.root, path, *copper_layers, origin, |p| {
                    documents.iter().any(|d| d.path == p)
                })?;
                self.equip(&mut document);
                let info = board_info(&document);
                self.documents.push(document);
                Ok((to_json(&info)?, None))
            }
            Command::ListOpen => {
                let boards = self.documents.iter().map(board_info).collect();
                Ok((to_json(&OpenBoards { boards })?, None))
            }
            _ => {
                let index = self.find(envelope.board.as_deref())?;
                self.documents[index].execute(envelope, origin)
            }
        }
    }

    /// Opens the board at `path`, relative to the workspace, or finds it if it is open.
    fn open(&mut self, path: &str) -> Result<usize, ApiError> {
        let (full, key) = locate_board(&self.root, path)?;
        if let Some(index) = self.documents.iter().position(|d| d.path == full) {
            return Ok(index);
        }
        let mut document = Document::open(&full, key)?;
        self.equip(&mut document);
        self.documents.push(document);
        Ok(self.documents.len() - 1)
    }

    /// The board a command goes to: the one with this handle, path or file name, or the only
    /// one open.
    fn find(&self, board: Option<&str>) -> Result<usize, ApiError> {
        let Some(name) = board else {
            return match self.documents.len() {
                0 => Err(ApiError::not_found(
                    "no board is open; use open_board first",
                )),
                1 => Ok(0),
                n => Err(ApiError::new(
                    ErrorCode::AmbiguousBoard,
                    format!("{n} boards are open; say which with `board`"),
                )),
            };
        };
        if let Some(i) = self
            .documents
            .iter()
            .position(|d| d.key == name || d.path == Path::new(name))
        {
            return Ok(i);
        }
        if let Ok((full, _)) = locate_board(&self.root, name)
            && let Some(i) = self.documents.iter().position(|d| d.path == full)
        {
            return Ok(i);
        }
        let by_file: Vec<usize> = self
            .documents
            .iter()
            .enumerate()
            .filter(|(_, d)| d.path.file_name().is_some_and(|f| f == name))
            .map(|(i, _)| i)
            .collect();
        match by_file.as_slice() {
            [i] => Ok(*i),
            [] => Err(ApiError::not_found(format!("no open board is {name:?}"))),
            _ => Err(ApiError::new(
                ErrorCode::AmbiguousBoard,
                format!("several open boards are called {name:?}; give the path"),
            )),
        }
    }
}

/// The board file `path` names inside the workspace directory `root`: its canonical absolute
/// path, and its handle (the path relative to `root`, with `/` between parts). `path` may be
/// relative to `root` or absolute; symbolic links are followed, and a file that ends up
/// outside `root` is refused with `invalid_argument`, as is a file that isn't a `.kicad_pcb`.
/// A missing file is `not_found`.
pub fn locate_board(root: &Path, path: &str) -> Result<(PathBuf, String), ApiError> {
    let relative = Path::new(path);
    if path.is_empty() || relative.extension().is_none_or(|e| e != "kicad_pcb") {
        return Err(ApiError::invalid(format!(
            "{path:?} is not a .kicad_pcb file"
        )));
    }
    let root = root.canonicalize().map_err(|e| file_error(root, &e))?;
    // Where the path leads is settled before whether the file is there, so a path outside
    // the workspace gets the same answer whether or not its file exists.
    let (full, exists) = follow_path(&root.join(relative));
    let inside = match full.as_deref().map(|full| full.strip_prefix(&root)) {
        Some(Ok(inside)) => inside,
        _ => {
            return Err(ApiError::invalid(format!(
                "{path:?} is outside the workspace directory"
            )));
        }
    };
    if !exists {
        return Err(ApiError::not_found(format!("{path:?} doesn't exist")));
    }
    // A link named `.kicad_pcb` can lead to any file in the workspace: the file it leads to
    // must be a board too, or saving would write a board over it.
    if inside.extension().is_none_or(|e| e != "kicad_pcb") {
        return Err(ApiError::invalid(format!(
            "{path:?} leads to {}, which is not a .kicad_pcb file",
            inside.display()
        )));
    }
    Ok((root.join(inside), handle(inside)))
}

/// A board's handle: its path inside the workspace, with `/` between parts.
fn handle(inside: &Path) -> String {
    inside
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Where `new_board` puts a board, as [`locate_new_board`] finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBoardPlace {
    /// The board file, absolute, inside the canonical workspace directory.
    pub board: PathBuf,
    /// Its handle, as [`locate_board`] gives it.
    pub key: String,
    /// The board's folder, when it is missing and is to be made.
    pub make_folder: Option<PathBuf>,
}

/// Where the new board file `path` goes inside the workspace directory `root`, as
/// [`locate_board`] finds a board, except that the file must not be there yet. A path that
/// leads outside `root`, through a link or `..`, or that isn't a `.kicad_pcb` is refused with
/// `invalid_argument`, as is a board or a `.kicad_pro` beside it that is already there (or a
/// link by either name). The board's folder may be missing, and is then to be made, as New
/// Project makes the project's folder; a folder missing above it is `not_found`.
pub fn locate_new_board(root: &Path, path: &str) -> Result<NewBoardPlace, ApiError> {
    if path.is_empty() || Path::new(path).extension().is_none_or(|e| e != "kicad_pcb") {
        return Err(ApiError::invalid(format!(
            "{path:?} is not a .kicad_pcb file"
        )));
    }
    let root = root.canonicalize().map_err(|e| file_error(root, &e))?;
    let (full, exists) = follow_path(&root.join(path));
    let inside = match full.as_deref().map(|full| full.strip_prefix(&root)) {
        Some(Ok(inside)) if inside.file_name().is_some() => inside.to_path_buf(),
        _ => {
            return Err(ApiError::invalid(format!(
                "{path:?} is outside the workspace directory"
            )));
        }
    };
    let board = root.join(&inside);
    let key = handle(&inside);
    if exists || std::fs::symlink_metadata(&board).is_ok() {
        return Err(ApiError::invalid(format!("{key} already exists")));
    }
    let project = board.with_extension("kicad_pro");
    if std::fs::symlink_metadata(&project).is_ok() {
        return Err(ApiError::invalid(format!(
            "{} already exists",
            handle(&inside.with_extension("kicad_pro"))
        )));
    }
    let folder = board.parent().unwrap_or(&root);
    let make_folder = match std::fs::metadata(folder) {
        Ok(m) if m.is_dir() => None,
        Ok(_) => {
            return Err(ApiError::invalid(format!(
                "{} is not a folder",
                handle(folder.strip_prefix(&root).unwrap_or(folder))
            )));
        }
        // `wxFileName::Mkdir` without `wxPATH_MKDIR_FULL`: only the last folder is made.
        Err(_) if folder.parent().is_some_and(Path::is_dir) => Some(folder.to_path_buf()),
        Err(_) => {
            let above = folder.parent().unwrap_or(folder);
            return Err(ApiError::not_found(format!(
                "the folder {} doesn't exist; new_board makes only the board's own folder",
                handle(above.strip_prefix(&root).unwrap_or(above))
            )));
        }
    };
    Ok(NewBoardPlace {
        board,
        key,
        make_folder,
    })
}

/// Where `path` (absolute) leads, with links followed, and whether it exists. For a path that
/// doesn't exist, the longest part that does is resolved and the rest applied to it as
/// written; a missing directory can't be a link, so `..` there just steps back. If the first
/// missing part is a dangling link, where it leads is unknown: `None`.
fn follow_path(path: &Path) -> (Option<PathBuf>, bool) {
    if let Ok(full) = path.canonicalize() {
        return (Some(full), true);
    }
    let mut rest = Vec::new();
    let mut base = path;
    let found = loop {
        let (Some(parent), Some(name)) = (base.parent(), base.file_name()) else {
            break None;
        };
        rest.push(name);
        if let Ok(parent) = parent.canonicalize() {
            break Some(parent);
        }
        base = parent;
    };
    let Some(mut full) = found else {
        return (None, false);
    };
    rest.reverse();
    if let Some(first) = rest.first()
        && std::fs::symlink_metadata(full.join(first)).is_ok_and(|m| m.file_type().is_symlink())
    {
        return (None, false);
    }
    for part in rest {
        if part == ".." {
            full.pop();
        } else if part != "." {
            full.push(part);
        }
    }
    (Some(full), false)
}

/// What `open_board` and `list_open` say about an open board.
pub fn board_info(doc: &Document) -> BoardInfo {
    BoardInfo {
        board: doc.key.clone(),
        path: doc.path.display().to_string(),
        revision: doc.revision(),
        dirty: doc.dirty,
        lossless_save: doc.lossy.is_none(),
        lossy_reason: doc.lossy.clone(),
        project_loaded: doc.project_view.is_some(),
        warnings: doc.warnings.clone(),
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|e| ApiError::internal(format!("result: {e}")))
}

impl Document {
    /// Runs one command on this board. `open_board` and `list_open` belong to the
    /// [`Workspace`]. A refused command changes nothing.
    pub fn execute(&mut self, envelope: Envelope, origin: Origin) -> Result<Outcome, ApiError> {
        let Envelope {
            expected_revision,
            frame,
            command,
            ..
        } = envelope;
        let batch_revision = match &command {
            Command::Batch {
                expected_revision, ..
            } => *expected_revision,
            _ => None,
        };
        let current = self.revision();
        let expected = match (expected_revision, batch_revision) {
            (Some(a), Some(b)) if a != b => {
                return Err(ApiError {
                    message: format!(
                        "the envelope expects revision {a} and the batch {b}; the board is at revision {current}"
                    ),
                    ..ApiError::revision_mismatch(a, current)
                });
            }
            (a, b) => a.or(b),
        };
        if let Some(expected) = expected
            && expected != current
        {
            return Err(ApiError::revision_mismatch(expected, current));
        }

        // Anything but an edit answers for the board as it is, so the missing connections that
        // edits left to be worked out are worked out first, once. Nothing is left after that.
        if !command.edits() {
            self.refresh_unconnected();
        }

        // Commands without coordinates ignore the frame.
        let frame = frame.filter(|_| command.uses_frame());
        let at = InFrame::given(&self.board, frame)?;
        match command {
            Command::OpenBoard { .. } | Command::ListOpen | Command::NewBoard { .. } => {
                Err(ApiError::unsupported(
                    "open_board, new_board and list_open go to the workspace, not to one board",
                ))
            }
            Command::BoardSummary => Ok((to_json(&self.summary(&at)?)?, None)),
            Command::ListFootprints { filter } => {
                Ok((to_json(&self.footprints(filter.as_deref(), &at))?, None))
            }
            Command::GetItem { id, include_fill } => Ok((
                to_json(&self.item_detail(&id, include_fill.unwrap_or(false), &at)?)?,
                None,
            )),
            Command::DescribeProperties { kind, id } => {
                let list = match (kind.as_deref(), id.as_deref()) {
                    (Some(kind), None) => describe_properties(&self.board, Target::Kind(kind))?,
                    (None, Some(id)) => {
                        let key =
                            match pad_by_ref(&self.board, id).map_err(|e| connection_error(&e))? {
                                Some(pad) => pad,
                                None => resolve(&self.board, id)?,
                            };
                        let item = self
                            .board
                            .item(&key)
                            .ok_or_else(|| ApiError::not_found(format!("no item {id}")))?;
                        describe_properties(&self.board, Target::Item(&key, item))?
                    }
                    (Some(_), Some(_)) => {
                        return Err(ApiError::invalid(
                            "give kind or id, not both: kind lists a kind's properties, id an item's",
                        ));
                    }
                    (None, None) => {
                        return Err(ApiError::invalid("give kind or id; neither was given"));
                    }
                };
                Ok((to_json(&list)?, None))
            }
            command @ (Command::MoveFootprint { .. }
            | Command::RotateFootprint { .. }
            | Command::MoveGroup { .. }) => {
                let changes = self.stage(&command, &at)?;
                let (mutation, set) =
                    self.commit(command.name(), changes, Vec::new(), origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            command @ Command::SetProperties { .. } => {
                let request = Request::of(&command)
                    .ok_or_else(|| ApiError::internal("set_properties has no request"))?;
                let Staged {
                    changes,
                    nets_added,
                    skipped,
                } = stage_set_properties(&mut self.board, request, &at.resolved)?;
                check_layout(&self.board, &changes, self.fonts().map(|f| f.as_ref()))?;
                let (mutation, set) =
                    self.commit("set_properties", changes, nets_added, origin, &at)?;
                let (shorted, nets_added) = match &set {
                    Some(_) => (
                        self.shorted(),
                        self.history
                            .latest()
                            .map_or_else(Vec::new, |c| c.nets_added.clone()),
                    ),
                    None => (Vec::new(), Vec::new()),
                };
                let result = SetPropertiesResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    skipped,
                    shorted,
                    nets_added,
                    frame: mutation.frame,
                    fonts_used: mutation.fonts_used,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::AddItems { .. } => {
                let request = AddRequest::of(&command)
                    .ok_or_else(|| ApiError::internal("add_items has no request"))?;
                let defaults = NewItemDefaults::of(&self.board, self.project_view.as_ref());
                let fonts = self.fonts().cloned();
                let StagedAdd {
                    changes,
                    nets_added,
                    added,
                } = stage_add_items(
                    &mut self.board,
                    request,
                    &defaults,
                    &at.resolved,
                    fonts.as_deref(),
                )?;
                let (mutation, set) = self.commit("add_items", changes, nets_added, origin, &at)?;
                let (shorted, nets_added) = match &set {
                    Some(_) => (
                        self.shorted(),
                        self.history
                            .latest()
                            .map_or_else(Vec::new, |c| c.nets_added.clone()),
                    ),
                    None => (Vec::new(), Vec::new()),
                };
                let result = AddItemsResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    added: added.iter().map(ToString::to_string).collect(),
                    shorted,
                    nets_added,
                    frame: mutation.frame,
                    fonts_used: mutation.fonts_used,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::DeleteItems { .. } => {
                let request = DeleteRequest::of(&command)
                    .ok_or_else(|| ApiError::internal("delete_items has no request"))?;
                let changes = stage_delete_items(&self.board, request, &at.resolved)?;
                let (mutation, set) =
                    self.commit("delete_items", changes, Vec::new(), origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            command @ Command::SetFootprintModels { .. } => {
                let changes = stage_set_footprint_models(&self.board, &command)?;
                let (mutation, set) =
                    self.commit("set_footprint_models", changes, Vec::new(), origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            command @ Command::SetZoneSettings { .. } => {
                let changes = stage_set_zone_settings(&self.board, &command, &at.resolved)?;
                let (mutation, set) =
                    self.commit("set_zone_settings", changes, Vec::new(), origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            command @ Command::SetPadstack { .. } => {
                let changes = stage_set_padstack(&self.board, &command, &at.resolved)?;
                let (mutation, set) =
                    self.commit("set_padstack", changes, Vec::new(), origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            command @ (Command::MoveItems { .. }
            | Command::MoveItemsTo { .. }
            | Command::RotateItems { .. }
            | Command::FlipItems { .. }
            | Command::MirrorItems { .. }
            | Command::AlignItems { .. }
            | Command::DistributeItems { .. }
            | Command::PositionRelative { .. }
            | Command::SwapPositions { .. }) => {
                let StagedTransform { changes, skipped } =
                    stage_transform(&self.board, self.inspector(), &command, &at.resolved)?;
                let (mutation, set) =
                    self.commit(command.name(), changes, Vec::new(), origin, &at)?;
                if matches!(command, Command::MirrorItems { .. }) {
                    let result = MirrorItemsResult {
                        revision: mutation.revision,
                        changed: mutation.changed,
                        skipped: skipped.iter().map(ToString::to_string).collect(),
                        frame: mutation.frame,
                    };
                    return Ok((to_json(&result)?, set));
                }
                Ok((to_json(&mutation)?, set))
            }
            command @ Command::SwapPadNets { .. } => {
                let changes =
                    stage_swap_pad_nets(&self.board, &self.connectivity, &command, &at.resolved)?;
                let (mutation, set) =
                    self.commit("swap_pad_nets", changes, Vec::new(), origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            command @ Command::GroupItems { .. } => {
                let StagedGroup { changes, group } =
                    stage_group_items(&self.board, &command, &at.resolved)?;
                let (mutation, set) =
                    self.commit("group_items", changes, Vec::new(), origin, &at)?;
                let result = GroupItemsResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    group: group.to_string(),
                    frame: mutation.frame,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::Ungroup { .. } => {
                let changes = stage_ungroup(&self.board, &command, &at.resolved)?;
                let (mutation, set) = self.commit("ungroup", changes, Vec::new(), origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            command @ Command::JustifyText { .. } => {
                let changes = stage_justify_text(&self.board, &command, &at.resolved)?;
                let (mutation, set) =
                    self.commit("justify_text", changes, Vec::new(), origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            command @ Command::DuplicateItems { .. } => {
                let fonts = self.fonts().cloned();
                let StagedDuplicate { changes, added } =
                    stage_duplicate(&mut self.board, &command, &at.resolved, fonts.as_deref())?;
                let (mutation, set) =
                    self.commit("duplicate_items", changes, Vec::new(), origin, &at)?;
                let result = DuplicateItemsResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    added: added.iter().map(ToString::to_string).collect(),
                    frame: mutation.frame,
                    fonts_used: mutation.fonts_used,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::CopyItems { .. } => {
                let text = copy_items(&self.board, self.inspector(), &command, &at.resolved)?;
                let result = CopyItemsResult {
                    text,
                    frame: at.echo,
                };
                Ok((to_json(&result)?, None))
            }
            command @ Command::Paste { .. } => {
                let fonts = self.fonts().cloned();
                let StagedPaste {
                    changes,
                    nets_added,
                    added,
                } = stage_paste(&mut self.board, &command, &at.resolved, fonts.as_deref())?;
                let (mutation, set) = self.commit("paste", changes, nets_added, origin, &at)?;
                let nets_added = match &set {
                    Some(_) => self
                        .history
                        .latest()
                        .map_or_else(Vec::new, |c| c.nets_added.clone()),
                    None => Vec::new(),
                };
                let result = PasteResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    added: added.iter().map(ToString::to_string).collect(),
                    nets_added,
                    frame: mutation.frame,
                    fonts_used: mutation.fonts_used,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::PlaceFootprint { .. } => {
                let staged = self.stage_place_footprint(&command, &at.resolved)?;
                let (mutation, set) =
                    self.commit("place_footprint", staged.changes, Vec::new(), origin, &at)?;
                let result = PlaceFootprintResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    added: vec![staged.added.to_string()],
                    frame: mutation.frame,
                    fonts_used: mutation.fonts_used,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::ExchangeFootprints { dry_run, .. } => {
                let staged = self.stage_exchange_footprints(&command, &at.resolved)?;
                if dry_run == Some(true) {
                    // The fonts are named by the commit, which a dry run doesn't make.
                    let result = ExchangeReport {
                        footprints: staged.footprints,
                        revision: None,
                        fonts_used: BTreeMap::new(),
                    };
                    return Ok((to_json(&result)?, None));
                }
                let (mutation, set) = self.commit(
                    "exchange_footprints",
                    staged.changes,
                    Vec::new(),
                    origin,
                    &at,
                )?;
                let result = ExchangeReport {
                    footprints: staged.footprints,
                    revision: Some(mutation.revision),
                    fonts_used: mutation.fonts_used,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::EditTracksAndVias { .. } => {
                let StagedTrackEdit { changes, skipped } = stage_edit_tracks_and_vias(
                    &self.board,
                    self.inspector(),
                    self.project_view.as_ref(),
                    &command,
                    &at.resolved,
                )?;
                let (mutation, set) =
                    self.commit("edit_tracks_and_vias", changes, Vec::new(), origin, &at)?;
                let result = EditTracksAndViasResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    skipped: skipped.iter().map(ToString::to_string).collect(),
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::EditTextAndGraphics { .. } => {
                let StagedGraphicEdit { changes, skipped } = stage_edit_text_and_graphics(
                    &self.board,
                    self.inspector(),
                    self.project_view.as_ref(),
                    self.fonts().map(|f| f.as_ref()),
                    &command,
                    &at.resolved,
                )?;
                let (mutation, set) =
                    self.commit("edit_text_and_graphics", changes, Vec::new(), origin, &at)?;
                let result = EditTextAndGraphicsResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    skipped,
                    fonts_used: mutation.fonts_used,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::CleanupTracksAndVias { dry_run, .. } => {
                let StagedCleanup { changes, items } = stage_cleanup_tracks_and_vias(
                    &self.board,
                    &self.connectivity,
                    &command,
                    &at.resolved,
                    &self.stale_zones,
                )?;
                if dry_run == Some(true) {
                    let result = CleanupTracksAndViasResult {
                        revision: None,
                        changed: Vec::new(),
                        items,
                    };
                    return Ok((to_json(&result)?, None));
                }
                let (mutation, set) =
                    self.commit("cleanup_tracks_and_vias", changes, Vec::new(), origin, &at)?;
                let result = CleanupTracksAndViasResult {
                    revision: Some(mutation.revision),
                    changed: mutation.changed,
                    items,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::RemoveUnusedPads { .. } => {
                let StagedUnusedPads { changes, skipped } =
                    stage_remove_unused_pads(&self.board, &command, &at.resolved)?;
                let (mutation, set) =
                    self.commit("remove_unused_pads", changes, Vec::new(), origin, &at)?;
                let result = RemoveUnusedPadsResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    skipped,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::ChangeTrackWidth { .. } => {
                let StagedTrackChange {
                    changes, skipped, ..
                } = stage_change_track_width(
                    &self.board,
                    self.inspector(),
                    self.project_view.as_ref(),
                    &command,
                    &at.resolved,
                )?;
                let (mutation, set) =
                    self.commit("change_track_width", changes, Vec::new(), origin, &at)?;
                let result = ChangeTrackWidthResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    skipped,
                };
                Ok((to_json(&result)?, set))
            }
            command @ Command::ChangeTrackLayer { .. } => {
                let StagedTrackChange {
                    changes,
                    skipped,
                    layer,
                } = stage_change_track_layer(&self.board, &command, &at.resolved)?;
                let (mutation, set) =
                    self.commit("change_track_layer", changes, Vec::new(), origin, &at)?;
                let result = ChangeTrackLayerResult {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    layer: layer.map(|l| l.name()),
                    skipped,
                };
                Ok((to_json(&result)?, set))
            }
            command @ (Command::RenameNet { .. } | Command::DeleteNet { .. }) => {
                let StagedNetEdit {
                    changes,
                    renamed,
                    removed,
                } = stage_net_command(&self.board, &command, &at.resolved)?;
                let nets = NetListChange {
                    added: Vec::new(),
                    renamed,
                    removed,
                };
                let (mutation, set) =
                    self.commit_nets(command.name(), changes, nets, origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            Command::GetBoardSetup { page } => {
                let fields = (setup::find(&page)?.get)(self);
                Ok((to_json(&BoardSetupPage { page, fields })?, None))
            }
            Command::SetBoardSetup { page, fields } => {
                let (changes, staged) = setup::staged_change(self, &page, &fields)?;
                let (mutation, set) = self.commit_setup(
                    "set_board_setup",
                    changes,
                    NetListChange::default(),
                    staged,
                    origin,
                    &at,
                )?;
                let removed = mutation
                    .changed
                    .iter()
                    .filter(|c| c.deleted)
                    .map(|c| c.id.clone())
                    .collect();
                let result = SetupMutation {
                    revision: mutation.revision,
                    changed: mutation.changed,
                    removed,
                };
                Ok((to_json(&result)?, set))
            }
            Command::Batch { commands, .. } => {
                if commands.len() > MAX_BATCH_STEPS {
                    return Err(ApiError::invalid(format!(
                        "a batch holds at most {MAX_BATCH_STEPS} commands; this one has {}",
                        commands.len()
                    )));
                }
                let (changes, nets, staged) = self.stage_batch(&commands, &at)?;
                let (mutation, set) =
                    self.commit_setup("batch", changes, nets, staged, origin, &at)?;
                Ok((to_json(&mutation)?, set))
            }
            Command::Undo => {
                if !self.history.can_undo() {
                    return Err(ApiError::new(
                        ErrorCode::NothingToUndo,
                        "there is nothing to undo",
                    ));
                }
                let mut applied = self.history.undo(&mut self.board).ok_or_else(|| {
                    ApiError::internal("the board no longer matches its history; nothing undone")
                })?;
                self.dirty = true;
                let mut ids = self.follow_recorded(&applied.changes);
                if let Some(setup) = applied.setup.clone() {
                    self.follow_setup(&setup);
                    let rebuilt = self.refresh_after_setup(&setup, Some(&mut applied));
                    extend_unique(&mut ids, rebuilt);
                }
                let nets = NetListChange {
                    added: self.new_nets(&applied.nets_removed),
                    renamed: applied.nets_renamed,
                    removed: applied.nets_removed,
                };
                let (mutation, set) = self.changed(
                    &applied.changes,
                    &ids,
                    nets,
                    applied.setup.as_ref(),
                    origin,
                    &InFrame::page(&self.board),
                )?;
                Ok((to_json(&mutation)?, Some(set)))
            }
            Command::Redo => {
                if !self.history.can_redo() {
                    return Err(ApiError::new(
                        ErrorCode::NothingToRedo,
                        "there is nothing to redo",
                    ));
                }
                if !self.history.redo(&mut self.board) {
                    return Err(ApiError::internal(
                        "the board no longer matches its history; nothing redone",
                    ));
                }
                self.dirty = true;
                let (applied, renamed, removed, staged) =
                    self.history.latest().map_or_else(Default::default, |c| {
                        (
                            c.changes.clone(),
                            c.nets_renamed.clone(),
                            c.nets_removed.clone(),
                            c.setup.clone(),
                        )
                    });
                let mut ids = self.follow_recorded(&applied);
                let mut applied = applied;
                if let Some(setup) = &staged {
                    self.follow_setup(setup);
                    let rebuilt = self.refresh_after_setup(setup, None);
                    if !rebuilt.is_empty() {
                        extend_unique(&mut ids, rebuilt);
                        applied = self
                            .history
                            .latest()
                            .map_or_else(Vec::new, |c| c.changes.clone());
                    }
                }
                let nets = NetListChange {
                    added: self.new_nets(&removed),
                    renamed,
                    removed,
                };
                let (mutation, set) = self.changed(
                    &applied,
                    &ids,
                    nets,
                    staged.as_ref(),
                    origin,
                    &InFrame::page(&self.board),
                )?;
                Ok((to_json(&mutation)?, Some(set)))
            }
            Command::Save { force } => {
                let files = self.save(force)?;
                let saved = Saved {
                    path: self.path.display().to_string(),
                    project_path: files
                        .project_written
                        .then(|| self.project_path().display().to_string()),
                    revision: self.revision(),
                    warnings: files.warnings,
                };
                Ok((to_json(&saved)?, None))
            }
            Command::RenderPng { .. } => Err(ApiError::unsupported(
                "render_png needs a renderer, which only the server has",
            )),
            Command::FindItems {
                kinds,
                layers,
                nets,
                footprint,
                text,
                area,
                limit,
            } => {
                let footprint = match footprint {
                    Some(f) => Some(self.resolve_footprint(&f)?.to_string()),
                    None => None,
                };
                let query = Query {
                    kinds,
                    layers,
                    nets,
                    footprint,
                    text,
                    area,
                    limit,
                };
                let found = self
                    .inspector()
                    .find(&self.board, &query, &at.resolved)
                    .map_err(|e| query_error(&e))?;
                let result = FoundItems {
                    revision: self.revision(),
                    frame: at.echo.unwrap_or_default(),
                    found,
                };
                Ok((to_json(&result)?, None))
            }
            Command::Measure { from, to, layer } => {
                let from = self.measure_target(&from)?;
                let to = self.measure_target(&to)?;
                let layer = match layer {
                    Some(name) => Some(
                        self.board
                            .layers
                            .iter()
                            .find(|(_, def)| {
                                def.name == name
                                    || (!def.user_name.is_empty() && def.user_name == name)
                            })
                            .map(|(id, _)| id)
                            .ok_or_else(|| {
                                ApiError::invalid(format!("the board has no layer {name:?}"))
                            })?,
                    ),
                    None => None,
                };
                let measurement = self
                    .inspector()
                    .measure(&self.board, &from, &to, layer, &at.resolved)
                    .map_err(|e| match e {
                        MeasureError::UnknownItem(_) => ApiError::not_found(e.to_string()),
                        MeasureError::NoSharedLayer | MeasureError::Point(_) => {
                            ApiError::invalid(e.to_string())
                        }
                    })?;
                let result = Measured {
                    revision: self.revision(),
                    frame: at.echo.unwrap_or_default(),
                    measurement,
                };
                Ok((to_json(&result)?, None))
            }
            Command::BoardOutline {
                include,
                limit,
                tolerance_mm,
            } => {
                let mut options = OutlineOptions::default();
                for class in include.iter().flatten() {
                    match class.as_str() {
                        "pth" => options.include.insert(HoleClass::Pth),
                        "via" => options.include.insert(HoleClass::Via),
                        other => {
                            return Err(ApiError::invalid(format!(
                                "can't include {other:?}; include takes \"pth\" and \"via\" \
                                 (npth and mounting holes are always listed)"
                            )));
                        }
                    };
                }
                if let Some(limit) = limit {
                    options.limit = limit;
                }
                if let Some(tolerance) = tolerance_mm {
                    options.tolerance_mm = tolerance;
                }
                let outline = board_outline(&self.board, &options, &at.resolved)
                    .map_err(|e| ApiError::invalid(e.to_string()))?;
                let result = OutlineResult {
                    revision: self.revision(),
                    frame: at.echo.unwrap_or_default(),
                    outline,
                };
                Ok((to_json(&result)?, None))
            }
            Command::ListLibraries { table } => Ok((
                to_json(&match table {
                    Some(scope) => self.library_table(scope)?,
                    None => self.library_list(),
                })?,
                None,
            )),
            Command::SetLibraryTable {
                action,
                name,
                global,
                row,
                position,
            } => Ok((
                to_json(&self.set_library_table(
                    &action,
                    &name,
                    global.unwrap_or(false),
                    row.as_ref(),
                    position,
                )?)?,
                None,
            )),
            Command::GetLibraryFootprint { library, name } => {
                Ok((to_json(&self.library_footprint(&library, &name)?)?, None))
            }
            Command::SearchFootprints {
                query,
                library,
                limit,
            } => Ok((
                to_json(&self.footprint_search(&query, library.as_deref(), limit)?)?,
                None,
            )),
            Command::ListNets { net, name_contains } => {
                let inspector = self.inspector();
                let list = net_list_with(
                    &self.board,
                    self.unconnected_engine()?,
                    inspector.compiled_net_settings(),
                    net.as_deref(),
                    name_contains.as_deref(),
                );
                if let Some(name) = &net
                    && list.nets.is_empty()
                {
                    return Err(ApiError::not_found(format!("no net is called {name:?}")));
                }
                Ok((to_json(&list)?, None))
            }
            Command::ListUnconnected {
                net,
                footprint,
                limit,
            } => {
                let pads = match footprint {
                    Some(f) => match self.board.item(&self.resolve_footprint(&f)?) {
                        Some(BoardItem::Footprint(fp)) => Some(fp.pads.iter().copied().collect()),
                        _ => None,
                    },
                    None => None,
                };
                let list = unconnected_list(
                    &self.board,
                    self.unconnected_engine()?,
                    self.inspector(),
                    net.as_deref(),
                    pads.as_ref(),
                    limit,
                    self.revision(),
                    (at.echo.unwrap_or_default(), &at.resolved),
                )
                .map_err(|e| connection_error(&e))?;
                Ok((to_json(&list)?, None))
            }
            Command::ListConnected {
                id,
                direct,
                exclude_zones,
                limit,
            } => {
                let key = match pad_by_ref(&self.board, &id).map_err(|e| connection_error(&e))? {
                    Some(pad) => pad,
                    None => resolve(&self.board, &id)?,
                };
                let list = connected_list(
                    &self.board,
                    &self.connectivity,
                    self.inspector(),
                    &key,
                    direct.unwrap_or(false),
                    exclude_zones.unwrap_or(false),
                    limit,
                    self.revision(),
                )
                .map_err(|e| connection_error(&e))?;
                Ok((to_json(&list)?, None))
            }
        }
    }

    /// Applies the changes as one commit, adding the nets `nets_added` first. No changes make
    /// no commit: the revision stays.
    fn commit(
        &mut self,
        message: &str,
        changes: Vec<Change>,
        nets_added: Vec<String>,
        origin: Origin,
        at: &InFrame,
    ) -> Result<(Mutation, Option<ChangeSet>), ApiError> {
        let nets = NetListChange::added(nets_added);
        self.commit_nets(message, changes, nets, origin, at)
    }

    /// Applies the changes as one commit with the changes to the net list `nets`: renames and
    /// new nets before the items change, removals after. No changes to items or nets make no
    /// commit: the revision stays.
    fn commit_nets(
        &mut self,
        message: &str,
        changes: Vec<Change>,
        nets: NetListChange,
        origin: Origin,
        at: &InFrame,
    ) -> Result<(Mutation, Option<ChangeSet>), ApiError> {
        self.commit_setup(message, changes, nets, None, origin, at)
    }

    /// [`Document::commit_nets`] with a change to the board's setup and the project's settings,
    /// which the project, the connectivity and the query index then follow.
    fn commit_setup(
        &mut self,
        message: &str,
        changes: Vec<Change>,
        nets: NetListChange,
        staged: Option<SetupChange>,
        origin: Origin,
        at: &InFrame,
    ) -> Result<(Mutation, Option<ChangeSet>), ApiError> {
        if changes.is_empty()
            && nets.renamed.is_empty()
            && nets.removed.is_empty()
            && staged.is_none()
        {
            let mutation = Mutation {
                revision: self.revision(),
                changed: Vec::new(),
                frame: at.echo,
                fonts_used: BTreeMap::new(),
            };
            return Ok((mutation, None));
        }
        // The places of the top-level items it removes, so its undo puts them back there.
        let followed = followed_ids(&changes);
        let mut commit = Commit::new(message, origin.clone(), changes)
            .with_nets_added(nets.added)
            .with_nets_renamed(nets.renamed)
            .with_nets_removed(&self.board, nets.removed)
            .with_places(&self.board);
        if let Some(staged) = staged {
            commit = commit.with_setup(staged);
        }
        let fonts = self.fonts().cloned();
        let variables = fonts.as_ref().map(|_| {
            self.project_view
                .as_ref()
                .map(|p| p.text_variables.clone())
                .unwrap_or_default()
        });
        let mut fonts_used = BTreeMap::new();
        let Document {
            history,
            board,
            connectivity,
            ..
        } = self;
        // `BOARD_COMMIT::Push`: the engine follows the edit and spreads nets, and the items
        // whose net changed join the commit. Outline-font text whose cache the edit cleared is
        // laid out again and joins it too, as KiCad lays it out when it next draws the text.
        let mut missing = Vec::new();
        history
            .commit_with(board, commit, |board, ids| {
                let (spread, old) = connectivity.commit_with_old_nets(board, &followed);
                let mut changes = Vec::with_capacity(spread.len());
                for (change, old) in spread.into_iter().zip(old) {
                    let Some(item) = board.item(&change.id) else {
                        missing.push(change.id);
                        continue;
                    };
                    let after = item.clone();
                    let mut before = after.clone();
                    before.set_net(old);
                    changes.push(Change {
                        id: change.id,
                        before: Some(before),
                        after: Some(after),
                    });
                }
                if let (Some(fonts), Some(variables)) = (&fonts, &variables) {
                    let cleared: Vec<(ItemId, BoardItem)> = ids
                        .iter()
                        .filter_map(|id| board.item(id).map(|item| (*id, item)))
                        .filter(|(_, item)| text_of(item).is_some_and(needs_layout))
                        .map(|(id, item)| (id, item.clone()))
                        .collect();
                    if !cleared.is_empty() {
                        let ids: Vec<ItemId> = cleared.iter().map(|(id, _)| *id).collect();
                        let report =
                            board.lay_out_cleared_text(&ids, fonts.as_ref(), |board, placement| {
                                placement.resolved_text(board, variables)
                            });
                        for (id, before) in cleared {
                            if !report.items.contains(&id) {
                                continue;
                            }
                            let Some(after) = board.item(&id) else {
                                continue;
                            };
                            changes.push(Change {
                                id,
                                before: Some(before),
                                after: Some(after.clone()),
                            });
                        }
                        fonts_used = report.fonts_used;
                    }
                }
                changes
            })
            .map_err(|e| ApiError::internal(format!("the change was refused: {e}")))?;
        // What was recorded, with the nets that spread and the generated tables the commit
        // rebuilt.
        let applied = self
            .history
            .latest()
            .map_or_else(Vec::new, |c| c.changes.clone());
        self.dirty = true;
        let mut ids: Vec<ItemId> = applied.iter().map(|c| c.id).collect();
        ids.extend(self.connectivity.take_flash_changes());
        // The engine only names items it found on the board, so this is a fault in it. The
        // commit is recorded all the same, so its change set still goes out, or every client
        // would miss the revision.
        if !missing.is_empty() {
            let missing: Vec<String> = missing.iter().map(ToString::to_string).collect();
            eprintln!(
                "leadframe: nets changed on items the board lacks: {}",
                missing.join(", ")
            );
        }
        let (renamed, removed, staged) = self.history.latest().map_or_else(Default::default, |c| {
            (
                c.nets_renamed.clone(),
                c.nets_removed.clone(),
                c.setup.clone(),
            )
        });
        let mut applied = applied;
        if let Some(setup) = &staged {
            self.follow_setup(setup);
            let rebuilt = self.refresh_after_setup(setup, None);
            if !rebuilt.is_empty() {
                extend_unique(&mut ids, rebuilt);
                applied = self
                    .history
                    .latest()
                    .map_or_else(Vec::new, |c| c.changes.clone());
            }
        }
        let nets = NetListChange {
            added: self.new_nets(&removed),
            renamed,
            removed,
        };
        let (mut mutation, set) =
            self.changed(&applied, &ids, nets, staged.as_ref(), origin, at)?;
        mutation.fonts_used = fonts_used;
        Ok((mutation, Some(set)))
    }

    /// After a step whose setup changed the project, which the board takes only in
    /// [`Document::follow_setup`], after the step's own table refresh: rebuilds the generated
    /// tables again, as they read the project's net classes, and folds what changed into the
    /// step (`inverse`, for an undo, or else the latest commit). Gives the rebuilt tables' IDs.
    fn refresh_after_setup(
        &mut self,
        setup: &SetupChange,
        inverse: Option<&mut Commit>,
    ) -> Vec<ItemId> {
        if setup.project.is_none() {
            return Vec::new();
        }
        let rebuilt = match inverse {
            Some(inverse) => self.history.refresh_undone(&mut self.board, inverse),
            None => self.history.refresh_latest(&mut self.board),
        };
        rebuilt.iter().map(|c| c.id).collect()
    }

    /// The items the latest commit changed that now touch copper of another net, with what
    /// each touches, in the commit's order.
    fn shorted(&self) -> Vec<Short> {
        let Some(commit) = self.history.latest() else {
            return Vec::new();
        };
        let mut shorts = Vec::new();
        // A pair whose two ends both changed is listed once, from the end that comes first.
        let mut seen: HashSet<(ItemId, ItemId)> = HashSet::new();
        for change in &commit.changes {
            // An empty name is no net, as `None` is.
            let net_of = |id: &ItemId| {
                self.board
                    .item(id)
                    .and_then(BoardItem::net)
                    .filter(|n| !n.is_empty())
            };
            let Some(net) = net_of(&change.id) else {
                continue;
            };
            for other in self.connectivity.touching(&change.id) {
                if let Some(other_net) = net_of(&other)
                    && other_net != net
                    && seen.insert((change.id.min(other), change.id.max(other)))
                {
                    shorts.push(Short {
                        id: change.id.to_string(),
                        net: net.to_string(),
                        touches: other.to_string(),
                        other_net: other_net.to_string(),
                    });
                }
            }
        }
        shorts
    }

    /// The nets the board gained since clients were last told, in its order, which are then
    /// counted as told. Nets are added at the end of the board's list. `removed`, the nets the
    /// step took off, which clients are told of with its change set, had been told, so they
    /// are taken off the count first.
    fn new_nets(&mut self, removed: &[String]) -> Vec<String> {
        self.nets_sent = self.nets_sent.saturating_sub(removed.len());
        let from = self.nets_sent.min(self.board.nets.len());
        self.nets_sent = self.board.nets.len();
        self.board.nets[from..]
            .iter()
            .map(|n| n.name.clone())
            .collect()
    }

    /// Brings the engine up to date after an undo or a redo made `changes`, and gives the
    /// items the query index must follow. The step restored the nets it recorded, so none
    /// spread.
    fn follow_recorded(&mut self, changes: &[Change]) -> Vec<ItemId> {
        forget_changed_text(&mut self.footprint_texts, changes);
        self.connectivity
            .update(&self.board, &followed_ids(changes));
        let mut ids: Vec<ItemId> = changes.iter().map(|c| c.id).collect();
        ids.extend(self.connectivity.take_flash_changes());
        ids
    }

    /// Marks the zones `changes`, now on the board, leave stale and brings the query index up
    /// to date for the items `ids`, then gives the result and change set of the changes. The
    /// result is in the frame; the change set is in page coordinates, as every client keeps
    /// the board.
    fn changed(
        &mut self,
        changes: &[Change],
        ids: &[ItemId],
        nets: NetListChange,
        setup: Option<&SetupChange>,
        origin: Origin,
        at: &InFrame,
    ) -> Result<(Mutation, ChangeSet), ApiError> {
        let written = self.settle(changes, ids, |texts, board| {
            change_set_texts(texts, board, changes)
        })?;
        let mut items = Vec::with_capacity(written.len());
        let mut summaries = Vec::with_capacity(written.len());
        for (id, kind, sexpr) in written {
            match (self.board.item(&id), sexpr) {
                (Some(item), Some(sexpr)) => {
                    items.push(ChangedItem {
                        id: id.to_string(),
                        deleted: false,
                        sexpr,
                    });
                    summaries.push(self.item_summary(&id, item, &at.resolved));
                }
                _ => {
                    items.push(ChangedItem {
                        id: id.to_string(),
                        deleted: true,
                        sexpr: None,
                    });
                    summaries.push(ItemSummary {
                        id: id.to_string(),
                        kind: kind.to_string(),
                        deleted: true,
                        reference: None,
                        position_mm: None,
                        rotation_deg: None,
                    });
                }
            }
        }
        let revision = self.revision();
        let mutation = Mutation {
            revision,
            changed: summaries,
            frame: at.echo,
            fonts_used: BTreeMap::new(),
        };
        let change_set = ChangeSet {
            stale_fills: self.stale_fills(),
            revision,
            origin,
            items,
            nets: nets.added,
            nets_renamed: nets.renamed,
            nets_removed: nets.removed,
            setup: setup.map(|s| {
                // What the board reads from the project, which isn't the tree itself for a
                // board with no project file whose settings are as they were read.
                let (net_settings, text_variables) =
                    crate::document::index_settings(self.project_view.as_ref());
                let project = s.project.is_some();
                SetupChanged {
                    board: s
                        .board
                        .as_ref()
                        .map(|_| lf_pcb_io::write_board_header_transport(&self.board)),
                    embedded: s
                        .embedded
                        .as_ref()
                        .map(|_| lf_pcb_io::write_board_embedded_transport(&self.board)),
                    project: s.project.as_ref().map(|(_, after)| (**after).clone()),
                    text_variables: project.then_some(text_variables),
                    net_settings: project
                        .then(|| serde_json::to_value(&net_settings).unwrap_or_default()),
                    project_classes: project.then_some(self.project_view.is_some()),
                }
            }),
        };
        Ok((mutation, change_set))
    }

    fn item_summary(&self, id: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> ItemSummary {
        let mut summary = ItemSummary {
            id: id.to_string(),
            kind: view::kind_name(item).to_string(),
            deleted: false,
            reference: None,
            position_mm: None,
            rotation_deg: None,
        };
        if let BoardItem::Footprint(fp) = item {
            summary.reference = Some(view::field_text(&self.board, fp, "Reference"));
            summary.position_mm = Some(frame.to_frame(fp.position()));
            summary.rotation_deg = Some(frame.angle_to_frame(fp.orientation()));
        }
        summary
    }

    /// The changes of a batch: each command is staged and applied in turn, so the next sees
    /// it, then all are taken back off and merged into one set of changes. A change to Board
    /// Setup is merged as one change, from the setup before the batch to the setup after it.
    fn stage_batch(
        &mut self,
        commands: &[Command],
        at: &InFrame,
    ) -> Result<(Vec<Change>, NetListChange, Option<SetupChange>), ApiError> {
        let mut applied: Vec<Commit> = Vec::new();
        // The board's setup and the project's settings as the batch found them, once a step
        // changes either. Taking the steps off puts the board's back; the project's is put back
        // from here.
        let mut setup_before: Option<(lf_board::BoardSetup, Value)> = None;
        // Taken only for a step that changes the embedded files, whose data is large.
        let mut embedded_before = None;
        let mut failure = None;
        // The names of the nets the steps so far added, renamed or deleted. A commit renames
        // and adds nets before its items change and deletes them after, so no two steps may
        // touch a net of the same name.
        let mut touched: HashSet<String> = HashSet::new();
        // Taking a step off puts a net it deleted back at the end of the list, so the list as
        // it was is put back whole once every step is off.
        let nets = self.board.nets.clone();
        for (index, command) in commands.iter().enumerate() {
            let mut staged = None;
            let step = if let Command::SetBoardSetup { page, fields } = command {
                setup::staged_change(self, page, fields).map(|(changes, setup)| {
                    staged = setup;
                    (changes, NetListChange::default())
                })
            } else if is_net_command(command) {
                stage_net_command(&self.board, command, &at.resolved).map(|s| {
                    let nets = NetListChange {
                        added: Vec::new(),
                        renamed: s.renamed,
                        removed: s.removed,
                    };
                    (s.changes, nets)
                })
            } else {
                self.stage_batch_step(command, at, &applied)
                    .map(|(changes, added)| (changes, NetListChange::added(added)))
            };
            let step = step.and_then(|(changes, nets)| {
                let names = nets.names();
                if let Some(name) = names.iter().find(|n| touched.contains(*n)) {
                    return Err(ApiError::invalid(format!(
                        "another command of the batch adds, renames or deletes a net named \
                         {name:?}; do this one in a batch of its own"
                    )));
                }
                touched.extend(names);
                Ok((changes, nets))
            });
            let result = step.and_then(|(changes, nets)| {
                // Each step records where the items it removes sit, so taking it back off
                // leaves the board's order as it was.
                let mut commit = Commit::new(command.name(), Origin::Server, changes)
                    .with_nets_added(nets.added)
                    .with_nets_renamed(nets.renamed)
                    .with_nets_removed(&self.board, nets.removed)
                    .with_places(&self.board);
                if let Some(staged) = staged.take() {
                    if setup_before.is_none() {
                        setup_before =
                            Some((self.board.setup(), self.project().settings().clone()));
                    }
                    if staged.embedded.is_some() && embedded_before.is_none() {
                        embedded_before = Some(self.board.embedded());
                    }
                    commit = commit.with_setup(staged);
                }
                apply(&mut self.board, &commit)
                    .map(|()| {
                        // The board took its setup with the commit; the project takes its own,
                        // so the steps after this one read it.
                        if let Some((_, after)) =
                            commit.setup.as_ref().and_then(|s| s.project.as_ref())
                        {
                            self.set_project_settings(after);
                        }
                        commit
                    })
                    .map_err(|e| ApiError::internal(format!("the change was refused: {e}")))
            });
            match result {
                Ok(commit) => applied.push(commit),
                Err(e) => {
                    failure = Some(e.in_batch(index));
                    break;
                }
            }
        }
        // The merged change to the setup, from before the batch to now.
        let staged = setup_before.map(|(board, project)| {
            let setup = SetupChange {
                board: Some((Box::new(board), Box::new(self.board.setup()))),
                project: Some((
                    Box::new(project),
                    Box::new(self.project().settings().clone()),
                )),
                embedded: embedded_before
                    .map(|before| (Box::new(before), Box::new(self.board.embedded()))),
            };
            SetupChange {
                board: setup.board.filter(|(a, b)| a != b),
                project: setup.project.filter(|(a, b)| a != b),
                embedded: setup.embedded.filter(|(a, b)| a != b),
            }
        });
        let project_before = staged
            .as_ref()
            .and_then(|s| s.project.as_ref())
            .map(|(before, _)| before.clone());
        let unstaged = self.unstage_batch(applied, failure, nets);
        if let Some(before) = project_before {
            self.set_project_settings(&before);
        }
        let (changes, nets) = unstaged?;
        Ok((changes, nets, staged.filter(|s| !s.is_empty())))
    }

    /// The changes and new nets of one step of a batch that isn't a net command. `applied` are
    /// the steps that went on before it.
    fn stage_batch_step(
        &mut self,
        command: &Command,
        at: &InFrame,
        applied: &[Commit],
    ) -> Result<(Vec<Change>, Vec<String>), ApiError> {
        let first = applied.is_empty();
        match command {
            Command::MoveFootprint { .. }
            | Command::RotateFootprint { .. }
            | Command::MoveGroup { .. } => self.stage(command, at).map(|c| (c, Vec::new())),
            Command::SetProperties { .. } => match Request::of(command) {
                Some(request) => stage_set_properties(&mut self.board, request, &at.resolved)
                    .and_then(|s| {
                        check_layout(&self.board, &s.changes, self.fonts().map(|f| f.as_ref()))?;
                        Ok((s.changes, s.nets_added))
                    }),
                None => Err(ApiError::internal("set_properties has no request")),
            },
            Command::AddItems { .. } => match AddRequest::of(command) {
                Some(request) => {
                    let defaults = NewItemDefaults::of(&self.board, self.project_view.as_ref());
                    let fonts = self.fonts().cloned();
                    stage_add_items(
                        &mut self.board,
                        request,
                        &defaults,
                        &at.resolved,
                        fonts.as_deref(),
                    )
                    .map(|s| (s.changes, s.nets_added))
                }
                None => Err(ApiError::internal("add_items has no request")),
            },
            Command::DeleteItems { .. } => match DeleteRequest::of(command) {
                Some(request) => stage_delete_items(&self.board, request, &at.resolved)
                    .map(|changes| (changes, Vec::new())),
                None => Err(ApiError::internal("delete_items has no request")),
            },
            Command::SetFootprintModels { .. } => stage_set_footprint_models(&self.board, command)
                .map(|changes| (changes, Vec::new())),
            Command::SetZoneSettings { .. } => {
                stage_set_zone_settings(&self.board, command, &at.resolved)
                    .map(|changes| (changes, Vec::new()))
            }
            Command::SetPadstack { .. } => stage_set_padstack(&self.board, command, &at.resolved)
                .map(|changes| (changes, Vec::new())),
            Command::DuplicateItems { .. } => {
                let fonts = self.fonts().cloned();
                stage_duplicate(&mut self.board, command, &at.resolved, fonts.as_deref())
                    .map(|s| (s.changes, Vec::new()))
            }
            Command::GroupItems { .. } => stage_group_items(&self.board, command, &at.resolved)
                .map(|s| (s.changes, Vec::new())),
            Command::Paste { .. } => {
                let fonts = self.fonts().cloned();
                stage_paste(&mut self.board, command, &at.resolved, fonts.as_deref())
                    .map(|s| (s.changes, s.nets_added))
            }
            Command::PlaceFootprint { .. } => self
                .stage_place_footprint(command, &at.resolved)
                .map(|s| (s.changes, Vec::new())),
            Command::ExchangeFootprints {
                dry_run: Some(true),
                ..
            } => Err(ApiError::invalid(
                "exchange_footprints with dry_run: true changes nothing, so it can't go in a \
                 batch",
            )),
            Command::ExchangeFootprints { .. } => self
                .stage_exchange_footprints(command, &at.resolved)
                .map(|s| (s.changes, Vec::new())),
            Command::EditTracksAndVias { .. } => stage_edit_tracks_and_vias(
                &self.board,
                self.inspector(),
                self.project_view.as_ref(),
                command,
                &at.resolved,
            )
            .map(|s| (s.changes, Vec::new())),
            Command::EditTextAndGraphics { .. } => stage_edit_text_and_graphics(
                &self.board,
                self.inspector(),
                self.project_view.as_ref(),
                self.fonts().map(|f| f.as_ref()),
                command,
                &at.resolved,
            )
            .map(|s| (s.changes, Vec::new())),
            Command::Ungroup { .. } => stage_ungroup(&self.board, command, &at.resolved)
                .map(|changes| (changes, Vec::new())),
            Command::JustifyText { .. } => stage_justify_text(&self.board, command, &at.resolved)
                .map(|changes| (changes, Vec::new())),
            // The engine follows the board as the batch began, so after other steps it
            // is built again on the board as they left it.
            Command::SwapPadNets { .. } if first => {
                stage_swap_pad_nets(&self.board, &self.connectivity, command, &at.resolved)
                    .map(|changes| (changes, Vec::new()))
            }
            Command::SwapPadNets { .. } => {
                let connectivity = lf_connectivity::Connectivity::build(&self.board);
                stage_swap_pad_nets(&self.board, &connectivity, command, &at.resolved)
                    .map(|changes| (changes, Vec::new()))
            }
            Command::CleanupTracksAndVias {
                dry_run: Some(true),
                ..
            } => Err(ApiError::invalid(
                "cleanup_tracks_and_vias with dry_run: true changes nothing, so it can't go \
                 in a batch",
            )),
            Command::CleanupTracksAndVias { .. } if first => stage_cleanup_tracks_and_vias(
                &self.board,
                &self.connectivity,
                command,
                &at.resolved,
                &self.stale_zones,
            )
            .map(|s| (s.changes, Vec::new())),
            Command::CleanupTracksAndVias { .. } => {
                let connectivity = lf_connectivity::Connectivity::build(&self.board);
                // The fills the earlier steps left stale count too.
                let earlier: Vec<Change> = applied
                    .iter()
                    .flat_map(|c| c.changes.iter().cloned())
                    .collect();
                let zones = crate::stale_zones::top_level_zones(&self.board);
                let mut stale = crate::stale_zones::damaged_zones(&self.board, &zones, &earlier);
                stale.extend(self.stale_zones.iter().copied());
                stage_cleanup_tracks_and_vias(
                    &self.board,
                    &connectivity,
                    command,
                    &at.resolved,
                    &stale,
                )
                .map(|s| (s.changes, Vec::new()))
            }
            Command::RemoveUnusedPads { .. } => {
                stage_remove_unused_pads(&self.board, command, &at.resolved)
                    .map(|s| (s.changes, Vec::new()))
            }
            Command::ChangeTrackWidth { .. } => stage_change_track_width(
                &self.board,
                self.inspector(),
                self.project_view.as_ref(),
                command,
                &at.resolved,
            )
            .map(|s| (s.changes, Vec::new())),
            Command::ChangeTrackLayer { .. } => {
                stage_change_track_layer(&self.board, command, &at.resolved)
                    .map(|s| (s.changes, Vec::new()))
            }
            command if is_transform(command) => {
                stage_transform(&self.board, self.inspector(), command, &at.resolved)
                    .map(|s| (s.changes, Vec::new()))
            }
            other => Err(ApiError::unsupported(format!(
                "{} can't go in a batch; only commands that edit the board can, but not \
                 undo and redo",
                other.name()
            ))),
        }
    }

    /// Takes the steps of a batch back off the board and merges them into one set of changes,
    /// or gives the step's failure.
    fn unstage_batch(
        &mut self,
        applied: Vec<Commit>,
        failure: Option<ApiError>,
        nets: Vec<lf_board::NetInfo>,
    ) -> Result<(Vec<Change>, NetListChange), ApiError> {
        // Back to the board as it was, whatever happened: every step is tried, so one that
        // won't come off doesn't leave the others on.
        let mut stuck = Vec::new();
        let mut left_on = Vec::new();
        for (index, commit) in applied.iter().enumerate().rev() {
            if let Err(e) = revert(&mut self.board, commit) {
                stuck.push(format!("step {index}: {e}"));
                left_on.extend(commit.changes.iter().cloned());
            }
        }
        if !stuck.is_empty() {
            // The board keeps those steps, so the engine and the index follow them.
            let ids = self.follow_recorded(&left_on);
            self.index_changed(&ids);
            return Err(ApiError::internal(format!(
                "batch steps couldn't be taken back: {}",
                stuck.join("; ")
            )));
        }
        self.board.nets = nets;
        if let Some(e) = failure {
            return Err(e);
        }
        let nets = NetListChange {
            added: applied.iter().flat_map(|c| c.nets_added.clone()).collect(),
            renamed: applied
                .iter()
                .flat_map(|c| c.nets_renamed.clone())
                .collect(),
            removed: applied
                .iter()
                .flat_map(|c| c.nets_removed.clone())
                .collect(),
        };
        Ok((merge(applied.into_iter().flat_map(|c| c.changes)), nets))
    }

    /// The changes one edit command would make, its coordinates in the frame. The board is left
    /// as it was.
    fn stage(&mut self, command: &Command, at: &InFrame) -> Result<Vec<Change>, ApiError> {
        match command {
            Command::MoveFootprint { id, x, y } => {
                let target = self.resolve_footprint(id)?;
                let pos = match at.echo {
                    None => Vector2I::new(coordinate("x", *x)?, coordinate("y", *y)?),
                    Some(_) => framed_point(&at.resolved, *x, *y)?,
                };
                self.staged(&target, |board| board.set_footprint_position(&target, pos))
            }
            Command::RotateFootprint { id, angle } => {
                let target = self.resolve_footprint(id)?;
                if !angle.is_finite() {
                    return Err(ApiError::invalid(format!("angle {angle} is not finite")));
                }
                let mut angle = EdaAngle::from_degrees(*angle);
                angle.normalize180();
                self.staged(&target, |board| {
                    board.set_footprint_orientation(&target, angle)
                })
            }
            Command::MoveGroup { id, dx, dy } => {
                let target = self.resolve_group(id)?;
                // A delta: only the Y sign of the frame applies, not its origin.
                let sign = if at.resolved.frame().y_up { -1 } else { 1 };
                let offset = Vector2I::new(coordinate("dx", *dx)?, sign * coordinate("dy", *dy)?);
                // `moved_copies` finds the members (nested groups and footprints' children
                // included) and refuses before anything is touched; the board is never
                // changed here, the commit applies the copies.
                let moved = self
                    .board
                    .moved_copies(&[target], offset)
                    .map_err(|e| board_error(&e))?;
                Ok(moved
                    .into_iter()
                    .filter_map(|(key, after)| {
                        let before = self.board.item(&key)?.clone();
                        (before != after).then_some(Change {
                            id: key,
                            before: Some(before),
                            after: Some(after),
                        })
                    })
                    .collect())
            }
            other => Err(ApiError::internal(format!(
                "{} is not an edit",
                other.name()
            ))),
        }
    }

    /// Runs a transform of the footprint `id` and gives the changes it makes to the footprint
    /// and everything it owns, putting those items back as they were.
    fn staged(
        &mut self,
        id: &ItemId,
        transform: impl FnOnce(&mut Board) -> Result<(), BoardError>,
    ) -> Result<Vec<Change>, ApiError> {
        let ids = subtree(&self.board, id);
        let before: Vec<(ItemId, BoardItem)> = ids
            .iter()
            .filter_map(|k| self.board.item(k).map(|item| (*k, item.clone())))
            .collect();
        let result = transform(&mut self.board);
        let mut changes = Vec::new();
        for (key, old) in before {
            let new = self.board.replace_item(&key, old.clone());
            if let Some(new) = new
                && new != old
                && result.is_ok()
            {
                changes.push(Change {
                    id: key,
                    before: Some(old),
                    after: Some(new),
                });
            }
        }
        result.map_err(|e| board_error(&e))?;
        Ok(changes)
    }

    /// One end of a `measure`: a point in the frame, or the item that `id` names.
    fn measure_target(&self, end: &MeasureEnd) -> Result<MeasureTarget, ApiError> {
        Ok(match end {
            MeasureEnd::Point([x, y]) => MeasureTarget::Point(PointMm { x: *x, y: *y }),
            MeasureEnd::Item(id) => MeasureTarget::Item(resolve(&self.board, id)?),
        })
    }

    /// A footprint by UUID or by a reference only one footprint has.
    fn resolve_footprint(&self, id: &str) -> Result<ItemId, ApiError> {
        let key = resolve(&self.board, id)?;
        match self.board.item(&key) {
            Some(BoardItem::Footprint(_)) => Ok(key),
            Some(item) => Err(ApiError::invalid(format!(
                "{id} is a {}, not a footprint",
                view::kind_name(item)
            ))),
            None => Err(ApiError::not_found(format!("no item {id}"))),
        }
    }

    /// A group by UUID or by a name only one group has.
    fn resolve_group(&self, id: &str) -> Result<ItemId, ApiError> {
        resolve_group(&self.board, id)
    }

    fn summary(&self, at: &InFrame) -> Result<BoardSummary, ApiError> {
        let board = &self.board;
        let layers = board
            .layers
            .iter()
            .map(|(id, def)| LayerInfo {
                name: def.name.clone(),
                user_name: (!def.user_name.is_empty()).then(|| def.user_name.clone()),
                kind: if id.is_copper() {
                    def.layer_type.show().to_string()
                } else {
                    "user".to_string()
                },
            })
            .collect();
        let mut counts = std::collections::BTreeMap::new();
        for (_, item) in board.items() {
            *counts.entry(view::kind_name(item).to_string()).or_insert(0) += 1;
        }
        let aux = board.design_settings.aux_origin;
        let grid = board.design_settings.grid_origin;
        Ok(BoardSummary {
            board: self.key.clone(),
            revision: self.revision(),
            dirty: self.dirty,
            layers,
            copper_layers: board.layers.copper_layer_count(),
            outline_bbox_mm: view::outline_extent(board).to_frame(&at.resolved),
            counts,
            raw_nodes: board.raw_node_count(),
            // The unconnected net (code 0, no name) isn't a net.
            nets: board.nets.iter().filter(|n| !n.name.is_empty()).count(),
            unconnected: self.unconnected_engine()?.unconnected_count(),
            aux_origin_mm: at.resolved.to_frame(Vector2I::new(aux.0, aux.1)),
            grid_origin_mm: at.resolved.to_frame(Vector2I::new(grid.0, grid.1)),
            project_loaded: self.project_view.is_some(),
            frame: at.echo,
        })
    }

    fn footprints(&self, filter: Option<&str>, at: &InFrame) -> FootprintList {
        let needle = filter.map(str::to_lowercase);
        let footprints = self
            .board
            .children
            .iter()
            .filter_map(|child| match child {
                BoardChild::Item(id) => match self.board.item(id) {
                    Some(BoardItem::Footprint(fp)) => {
                        Some(view::footprint_summary(&self.board, id, fp, &at.resolved))
                    }
                    _ => None,
                },
                BoardChild::Raw(_) => None,
            })
            .filter(|f| {
                needle.as_deref().is_none_or(|n| {
                    [&f.reference, &f.value, &f.lib_id]
                        .iter()
                        .any(|s| s.to_lowercase().contains(n))
                })
            })
            .collect();
        FootprintList {
            revision: self.revision(),
            footprints,
            frame: at.echo,
        }
    }

    fn item_detail(
        &self,
        id: &str,
        include_fill: bool,
        at: &InFrame,
    ) -> Result<ItemDetail, ApiError> {
        let key = resolve(&self.board, id)?;
        let item = self
            .board
            .item(&key)
            .ok_or_else(|| ApiError::not_found(format!("no item {id}")))?;
        let owner = self.board.index().listed_by(&key).first().copied();
        let sexpr = written(&self.board, &key)
            .map_err(|e| ApiError::unsupported(format!("item {id} can't be written yet: {e}")))?;
        let mut detail = ItemDetail {
            id: key.to_string(),
            kind: view::kind_name(item).to_string(),
            owner: owner.map(|o| o.to_string()),
            sexpr,
            footprint: None,
            pad: None,
            padstack: None,
            zone_settings: None,
            geometry: self.inspector().geometry(
                &self.board,
                &key,
                &at.resolved,
                &GeometryOptions { include_fill },
            ),
            properties: Some(item_properties(&self.board, &key, &at.resolved)),
            approximate: Some(self.inspector().is_approximate(&self.board, &key)),
            net_classes: item_net(item).map(|net| self.inspector().net_classes(net)),
            copper_layers: matches!(item, BoardItem::Pad(_) | BoardItem::Via(_)).then(|| {
                self.connectivity
                    .flashing()
                    .copper_layers(&self.board, &key)
                    .seq()
                    .into_iter()
                    .map(lf_board::PcbLayerId::name)
                    .collect()
            }),
            fill_stale: match item {
                BoardItem::Zone(zone) => Some(self.fill_stale(&key, zone)),
                _ => None,
            },
            frame: at.echo,
        };
        match item {
            BoardItem::Via(via) => detail.padstack = Some(via_stack(via)),
            BoardItem::Zone(zone) => detail.zone_settings = zone_settings(zone).map(Box::new),
            BoardItem::Footprint(fp) => {
                detail.footprint =
                    Some(view::footprint_detail(&self.board, &key, fp, &at.resolved));
            }
            BoardItem::Pad(pad) => {
                let transform = owner.and_then(|o| match self.board.item(&o) {
                    Some(BoardItem::Footprint(fp)) => Some(fp.transform),
                    _ => None,
                });
                detail.pad = Some(view::pad_info(&key, pad, transform.as_ref(), &at.resolved));
                detail.padstack = Some(pad_stack(pad, transform.as_ref()));
            }
            _ => {}
        }
        Ok(detail)
    }
}

/// The item as the board file writes it, but with every item's key written as its UUID, or
/// `None` when KiCad writes nothing for it. A pad or a field is written on its own, as on the
/// clipboard.
fn written(board: &Board, id: &ItemId) -> Result<Option<String>, lf_pcb_io::WriteError> {
    lf_pcb_io::item_to_sexpr_in_keyed(board, id).map(|text| (!text.is_empty()).then_some(text))
}

/// [`written`] for a change set: the item's keys are written as its UUIDs, so a replica reads
/// the keys the board has, also for items the file gave no UUID.
/// The top-level items `changes` touched, each with its kind and, unless it is gone from the
/// board, its text for the change set.
#[allow(clippy::type_complexity)]
fn change_set_texts(
    texts: &mut FootprintTexts,
    board: &Board,
    changes: &[Change],
) -> Result<Vec<(ItemId, &'static str, Option<Option<String>>)>, ApiError> {
    forget_changed_text(texts, changes);
    let roots = top_level_roots(board, changes);
    let mut written = Vec::with_capacity(roots.len());
    for (id, kind) in roots {
        let sexpr = match board.item(&id) {
            Some(_) => Some(
                transported(texts, board, &id)
                    .map_err(|e| ApiError::internal(format!("item {id} can't be written: {e}")))?,
            ),
            None => None,
        };
        written.push((id, kind, sexpr));
    }
    Ok(written)
}

fn transported(
    texts: &mut FootprintTexts,
    board: &Board,
    id: &ItemId,
) -> Result<Option<String>, lf_pcb_io::WriteError> {
    texts
        .transport(board, id)
        .map(|text| (!text.is_empty()).then_some(text))
}

/// Forgets the kept text of every item `changes` changed, and of each child that joined or
/// left a footprint they changed. A footprint whose own values changed keeps its children's
/// text: what of the footprint that text reads, its transform, is checked when it is written.
fn forget_changed_text(texts: &mut FootprintTexts, changes: &[Change]) {
    for change in changes {
        match (&change.before, &change.after) {
            (Some(BoardItem::Footprint(before)), Some(BoardItem::Footprint(after))) => {
                for child in came_or_went(before, after) {
                    texts.forget(&child);
                }
            }
            _ => texts.forget(&change.id),
        }
    }
}

/// The children `before` lists and `after` doesn't, then those `after` lists and `before`
/// doesn't, each in its footprint's order.
fn came_or_went(before: &Footprint, after: &Footprint) -> Vec<ItemId> {
    let mut children = Vec::new();
    for (b, a) in [
        (&before.fields, &after.fields),
        (&before.drawings, &after.drawings),
        (&before.pads, &after.pads),
        (&before.zones, &after.zones),
        (&before.points, &after.points),
        (&before.groups, &after.groups),
        (&before.constraints, &after.constraints),
    ] {
        if b == a {
            continue;
        }
        // What both lists start and end with is in both; only the rest is looked through.
        let head = b.iter().zip(a).take_while(|(x, y)| x == y).count();
        let tail = b[head..]
            .iter()
            .rev()
            .zip(a[head..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        let (mid_b, mid_a) = (&b[head..b.len() - tail], &a[head..a.len() - tail]);
        let (in_b, in_a): (FxHashSet<&ItemId>, FxHashSet<&ItemId>) =
            (mid_b.iter().collect(), mid_a.iter().collect());
        // One missing from the other's middle could still be at its ends, were it listed twice.
        let at_ends = |list: &[ItemId], id: &ItemId| {
            list[..head].contains(id) || list[list.len() - tail..].contains(id)
        };
        children.extend(
            mid_b
                .iter()
                .filter(|id| !in_a.contains(id) && !at_ends(a, id)),
        );
        children.extend(
            mid_a
                .iter()
                .filter(|id| !in_b.contains(id) && !at_ends(b, id)),
        );
    }
    children
}

/// The items the connectivity engine follows for `changes`: each item they changed, except
/// that a footprint whose change only added or removed children, every value of its own the
/// same, stands for those children instead of for every pad it has. The engine follows such
/// a footprint whole after all when its pads' order needs it.
/// Adds the IDs of `more` that `ids` lacks.
fn extend_unique(ids: &mut Vec<ItemId>, more: Vec<ItemId>) {
    for id in more {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
}

fn followed_ids(changes: &[Change]) -> Vec<ItemId> {
    let mut ids = Vec::with_capacity(changes.len());
    for change in changes {
        match (&change.before, &change.after) {
            (Some(BoardItem::Footprint(before)), Some(BoardItem::Footprint(after)))
                if before.same_apart_from_children(after) =>
            {
                ids.extend(came_or_went(before, after));
            }
            _ => ids.push(change.id),
        }
    }
    ids
}

/// A group by UUID or by a name only one group has.
pub(crate) fn resolve_group(board: &Board, id: &str) -> Result<ItemId, ApiError> {
    if Kiid::sniff_test(id)
        && let Some(kiid) = Kiid::parse(id)
    {
        return match board.item(&kiid) {
            Some(BoardItem::Group(_)) => Ok(kiid),
            Some(item) => Err(ApiError::invalid(format!(
                "{id} is a {}, not a group",
                view::kind_name(item)
            ))),
            None => Err(ApiError::not_found(format!("no item has the UUID {id}"))),
        };
    }
    let matches: Vec<ItemId> = board
        .items()
        .filter_map(|(key, item)| match item {
            BoardItem::Group(g) if g.name == id => Some(*key),
            _ => None,
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(*one),
        [] => Err(ApiError::not_found(format!(
            "no group has the UUID or name {id:?}"
        ))),
        many => Err(ApiError::invalid(format!(
            "{} groups are named {id:?}; use a UUID: {}",
            many.len(),
            many.iter()
                .map(|k| k.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// Finds an item by UUID, or a footprint by a reference designator only one footprint has.
pub fn resolve(board: &Board, id: &str) -> Result<ItemId, ApiError> {
    if Kiid::sniff_test(id)
        && let Some(kiid) = Kiid::parse(id)
    {
        return if board.item(&kiid).is_some() {
            Ok(kiid)
        } else {
            Err(ApiError::not_found(format!("no item has the UUID {id}")))
        };
    }
    if id.is_empty() {
        return Err(ApiError::not_found("an empty id names nothing"));
    }
    let matches = board.index().footprints_with_reference(board, id);
    match matches.as_slice() {
        [one] => Ok(*one),
        [] => Err(ApiError::not_found(format!(
            "no item has the UUID or reference {id:?}"
        ))),
        many => Err(ApiError::new(
            ErrorCode::AmbiguousRef,
            format!(
                "{} footprints have the reference {id:?}; use a UUID: {}",
                many.len(),
                many.iter()
                    .map(|k| k.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
    }
}

/// [`resolve`], for a footprint.
pub fn resolve_footprint(board: &Board, id: &str) -> Result<ItemId, ApiError> {
    let key = resolve(board, id)?;
    match board.item(&key) {
        Some(BoardItem::Footprint(_)) => Ok(key),
        _ => Err(ApiError::invalid(format!("{id} is not a footprint"))),
    }
}

/// A coordinate in millimetres as internal units, if it is on the board's range.
pub(crate) fn coordinate(name: &str, mm: f64) -> Result<i32, ApiError> {
    if !mm.is_finite() || mm.abs() > MAX_MM {
        return Err(ApiError::invalid(format!(
            "{name} = {mm} mm is not a finite number within ±{MAX_MM} mm"
        )));
    }
    Ok(mm_to_iu(mm))
}

/// A point given in a frame, as a board point, if it lies on the board's range.
pub(crate) fn framed_point(frame: &ResolvedFrame, x: f64, y: f64) -> Result<Vector2I, ApiError> {
    frame.from_frame(PointMm { x, y }).map_err(|e| {
        ApiError::invalid(format!(
            "({x}, {y}) mm in the frame: {e}; a board point lies within ±{MAX_MM} mm of the page's corner"
        ))
    })
}

/// A frame whose point origin is off the board's range, as the error it gives.
pub fn frame_check(frame: &Frame) -> Result<(), ApiError> {
    frame.check().map_err(|e| {
        ApiError::invalid(format!(
            "the frame's origin: {e}; a point origin lies within ±{MAX_MM} mm of the page's corner"
        ))
    })
}

/// A query `find_items` can't run, as the error it gives.
fn query_error(e: &QueryError) -> ApiError {
    match e {
        QueryError::UnknownKind(_) => {
            ApiError::invalid(format!("{e}; the kinds are {}", KINDS.join(", ")))
        }
        _ => ApiError::invalid(e.to_string()),
    }
}

/// A `list_unconnected` or `list_connected` that can't answer, as the error it gives.
pub(crate) fn connection_error(e: &ConnectionError) -> ApiError {
    let code = match e {
        ConnectionError::LimitTooLarge(_) | ConnectionError::NotCopper(..) => {
            ErrorCode::InvalidArgument
        }
        ConnectionError::UnknownNet(_) | ConnectionError::UnknownItem(_) => ErrorCode::NotFound,
        ConnectionError::AmbiguousRef(..) | ConnectionError::SharedPadNumber(..) => {
            ErrorCode::AmbiguousRef
        }
    };
    ApiError::new(code, e.to_string())
}

pub(crate) fn board_error(e: &BoardError) -> ApiError {
    match e {
        BoardError::NoSuchItem(_) => ApiError::not_found(e.to_string()),
        BoardError::NotAFootprint(_)
        | BoardError::OutOfRange { .. }
        | BoardError::MoveOutOfRange(_)
        | BoardError::TransformOutOfRange(_)
        | BoardError::InFootprint { .. } => ApiError::invalid(e.to_string()),
        BoardError::UntypedFootprintChild { .. } | BoardError::ImageUnreadable(_) => {
            ApiError::unsupported(e.to_string())
        }
        BoardError::DuplicateId(_) => ApiError::internal(e.to_string()),
    }
}

/// The item and everything it owns, at any depth.
fn subtree(board: &Board, id: &ItemId) -> Vec<ItemId> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![*id];
    while let Some(key) = stack.pop() {
        if !seen.insert(key) {
            continue;
        }
        out.push(key);
        if let Some(item) = board.item(&key) {
            stack.extend(Board::referenced_ids(item));
        }
    }
    out
}

/// Merges successive changes: one change per item, from its first state to its last. An item
/// that ends as it began drops out.
fn merge(changes: impl Iterator<Item = Change>) -> Vec<Change> {
    let mut order: Vec<ItemId> = Vec::new();
    let mut merged: HashMap<ItemId, Change> = HashMap::new();
    for change in changes {
        match merged.get_mut(&change.id) {
            Some(existing) => existing.after = change.after,
            None => {
                order.push(change.id);
                merged.insert(change.id, change);
            }
        }
    }
    order
        .into_iter()
        .filter_map(|id| merged.remove(&id))
        .filter(|c| c.before != c.after)
        .collect()
}

/// The owner of each item that the changes' states list: for an item that is gone, its owner is
/// known only from them.
fn owners_in(changes: &[Change]) -> FxHashMap<ItemId, ItemId> {
    let mut owners = FxHashMap::default();
    for change in changes {
        for state in [&change.before, &change.after].into_iter().flatten() {
            for child in Board::referenced_ids(state) {
                owners.insert(child, change.id);
            }
        }
    }
    owners
}

/// The item that owns `id`: from the changes' states, else from the board's index, so no item
/// is looked at but those the changes name.
fn owner_of(board: &Board, owners: &FxHashMap<ItemId, ItemId>, id: &ItemId) -> Option<ItemId> {
    owners
        .get(id)
        .copied()
        .or_else(|| board.index().listed_by(id).first().copied())
}

/// The top-level items the changes touch, each once, in the order first touched, with the
/// kind each had.
fn top_level_roots(board: &Board, changes: &[Change]) -> Vec<(ItemId, &'static str)> {
    let owners = owners_in(changes);
    let mut seen = HashSet::new();
    let mut roots = Vec::new();
    for change in changes {
        let mut root = change.id;
        let mut steps = 0;
        while let Some(owner) = owner_of(board, &owners, &root) {
            root = owner;
            steps += 1;
            if steps > 64 {
                break; // An ownership loop; the model forbids it.
            }
        }
        if seen.insert(root) {
            let kind = board
                .item(&root)
                .or_else(|| {
                    changes
                        .iter()
                        .find(|c| c.id == root)
                        .and_then(|c| c.before.as_ref().or(c.after.as_ref()))
                })
                .map_or("item", view::kind_name);
            roots.push((root, kind));
        }
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The children one list has and the other lacks, each list hashed whole.
    fn came_or_went_whole(b: &[ItemId], a: &[ItemId]) -> Vec<ItemId> {
        let (in_b, in_a): (HashSet<&ItemId>, HashSet<&ItemId>) =
            (b.iter().collect(), a.iter().collect());
        let mut out: Vec<ItemId> = b.iter().filter(|id| !in_a.contains(id)).copied().collect();
        out.extend(a.iter().filter(|id| !in_b.contains(id)));
        out
    }

    /// Lists that share a start and an end, differ in the middle, or list a child twice give
    /// the children that came or went as hashing each list whole does.
    #[test]
    fn the_children_that_came_or_went_are_those_whole_lists_give() {
        let k = |n: u8| Kiid::from_bytes([n; 16]);
        let lists: Vec<Vec<ItemId>> = vec![
            vec![],
            vec![k(1)],
            vec![k(1), k(2), k(3), k(4), k(5)],
            vec![k(1), k(2), k(4), k(5)],
            vec![k(1), k(2), k(6), k(4), k(5)],
            vec![k(5), k(4), k(3), k(2), k(1)],
            vec![k(1), k(3), k(2), k(3), k(5)],
            vec![k(1), k(1), k(2)],
            vec![k(2), k(1), k(1)],
            vec![k(1), k(2), k(3), k(1)],
            vec![k(7), k(8)],
        ];
        for b in &lists {
            for a in &lists {
                let before = Footprint {
                    pads: b.clone(),
                    ..Footprint::default()
                };
                let after = Footprint {
                    pads: a.clone(),
                    ..Footprint::default()
                };
                assert_eq!(
                    came_or_went(&before, &after),
                    came_or_went_whole(b, a),
                    "{b:?} to {a:?}"
                );
            }
        }
    }

    #[test]
    fn coordinates_beyond_the_range_are_refused() {
        assert_eq!(coordinate("x", MAX_MM).unwrap(), i32::MAX);
        assert!(coordinate("x", MAX_MM * 1.000_001).is_err());
        assert!(coordinate("x", f64::NAN).is_err());
        assert_eq!(coordinate("x", -0.000_000_5).unwrap(), -1);
    }

    #[test]
    fn merging_keeps_the_first_before_and_the_last_after() {
        let id = Kiid::from_bytes([1; 16]);
        let a = BoardItem::Group(Box::default());
        let b = BoardItem::Group(Box::new(lf_board::Group {
            name: "b".into(),
            ..Default::default()
        }));
        let change = |before: &BoardItem, after: &BoardItem| Change {
            id,
            before: Some(before.clone()),
            after: Some(after.clone()),
        };
        let merged = merge([change(&a, &b), change(&b, &a)].into_iter());
        assert!(merged.is_empty(), "back where it began");
        let merged = merge([change(&a, &b), change(&b, &b)].into_iter());
        assert_eq!(merged, vec![change(&a, &b)]);
    }

    /// An empty group is on the board, but KiCad writes nothing for it: no text, not an empty
    /// one.
    #[test]
    fn an_item_kicad_writes_nothing_for_has_no_text() {
        let mut board = Board::new(lf_board::Header {
            version: lf_pcb_io::SEXPR_BOARD_FILE_VERSION,
            generator: "pcbnew".into(),
            generator_version: None,
        });
        let id = Kiid::from_bytes([7; 16]);
        board
            .add_item(id, BoardItem::Group(Box::default()))
            .unwrap();
        assert_eq!(written(&board, &id).unwrap(), None);
    }
}
