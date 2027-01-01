// Ported from KiCad: none (Leadframe's open document: the server's copy of a board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! One open board: the model, its shared history and what is known of its file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;

use lf_board::effective_shape::board_net_settings;
use lf_board::net_settings::{CompiledNetSettings, NetSettings};
use lf_board::{
    Board, BoardChild, BoardItem, EmbeddedFileType, Flashing, FontResolver, ItemId,
    ProjectSettings, RelayoutReport, Zone,
};
use lf_commit::{Change, History, SetupChange};
use lf_connectivity::Connectivity;
use lf_geom::EdaAngle;
use lf_inspect::{Inspector, item_net};
use lf_library::Libraries;
use lf_pcb_io::{FootprintTexts, WriteError, read_board, read_board_reporting, save_board};
use lf_project::ProjectFile;
use sha2::{Digest, Sha256};

use crate::error::{ApiError, ErrorCode};
use crate::result::ReadWarning;
use crate::stale_zones;

/// An open board.
#[derive(Debug, Clone)]
pub struct Document {
    /// The board file, absolute.
    pub path: PathBuf,
    /// The handle clients name the board by: the path relative to the workspace directory.
    pub key: String,
    /// The board as it is now. Change it through the document's commands: a change made
    /// directly leaves the connectivity engine and the query index behind.
    pub board: Board,
    /// The sibling `.kicad_pro` as read and since changed, or KiCad's default project (with what
    /// an old board file holds of it) when there is none. A save writes it when KiCad's would.
    project: ProjectFile,
    /// The SHA-256 of the `.kicad_pro` as it was read or last written; `None` when there was
    /// none.
    pub project_on_disk: Option<[u8; 32]>,
    /// What the board reads from its project when there is a project file: the `.kicad_pro`'s
    /// settings, or the project a legacy `.pro` migrates into (with what an old board file holds
    /// of the project).
    pub(crate) project_view: Option<ProjectSettings>,
    /// What the board read from its project when it was opened with no `.kicad_pro`, for when
    /// the project's settings are put back as they were (an undo of every change to them).
    view_without_project: Option<ProjectSettings>,
    /// The edits that can be undone and redone. Undoing or redoing through it directly
    /// changes the board without the connectivity engine and the query index following.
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
    /// What the board's copper joins, current with the board. Built when the board is read,
    /// spreading nets as KiCad does; every edit, undo and redo brings it up to date.
    pub(crate) connectivity: Connectivity,
    /// The query index of the board, with the project's net settings and text variables. It is
    /// built on a thread of its own from a copy of the board taken at open, so opening doesn't
    /// wait for it; [`Document::inspector`] does. Every change the document makes (commits, undo
    /// and redo) updates it; a reload builds it again.
    index: QueryIndex,
    /// How many of the board's nets clients have been told of: those it had when it was read,
    /// and those change sets have listed since, less those they have listed as removed. Nets
    /// are added at the end; a rename keeps the count.
    pub(crate) nets_sent: usize,
    /// The zones whose stored fills edits since the board was read have left stale: zones they
    /// changed, and zones on copper they changed nearby. Undo leaves a zone stale, and a save
    /// doesn't clear it, since neither refills it. It isn't in the history; change sets list
    /// [`Document::stale_fills`].
    pub stale_zones: HashSet<ItemId>,
    /// The board's top-level zones, which edits can leave stale, so a commit needn't look
    /// through every item for them.
    zones: BTreeSet<ItemId>,
    /// The text of footprints' children as change sets last carried them, so a change to a
    /// few children of a large footprint writes only those again.
    pub(crate) footprint_texts: FootprintTexts,
    /// The footprint libraries this board sees, when they aren't this machine's KiCad's.
    libraries: Option<Arc<Libraries>>,
    /// The font lookup outline-font text is laid out with, if there is one here.
    fonts: Fonts,
}

/// A document's or workspace's font lookup, if it has one.
#[derive(Clone, Default)]
pub(crate) struct Fonts(pub(crate) Option<Arc<dyn FontResolver>>);

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Fonts(set)"
        } else {
            "Fonts(none)"
        })
    }
}

/// The work the index thread does before it builds, for tests that need it held back or failed.
pub type IndexHook = Box<dyn FnOnce() + Send>;

/// A query index that may still be building.
struct QueryIndex {
    ready: OnceLock<Inspector>,
    /// The build under way, until [`Document::inspector`] collects it. With none, and no index
    /// ready, the index is built on the spot from the board as it is.
    building: Mutex<Option<Building>>,
}

struct Building {
    thread: JoinHandle<Inspector>,
    /// The items changed since the board was copied, in order, for the index to catch up on.
    /// Only edits made before the index is ready land here.
    changed: Vec<ItemId>,
}

impl QueryIndex {
    /// Starts building the index of `board` on its own thread, from a copy of it. When no thread
    /// can be started, the index is built when it is first needed.
    fn start(
        board: &Board,
        flashing: &Flashing,
        nets: NetSettings,
        variables: BTreeMap<String, String>,
        hook: Option<IndexHook>,
    ) -> QueryIndex {
        let copy = board.clone();
        let flashing = flashing.clone();
        let thread = std::thread::Builder::new()
            .name("query-index".into())
            .spawn(move || {
                if let Some(hook) = hook {
                    hook();
                }
                // The copy is dropped here too, off the thread that opened the board.
                Inspector::with_text_variables(&copy, &flashing, nets, variables)
            })
            .ok();
        QueryIndex {
            ready: OnceLock::new(),
            building: Mutex::new(thread.map(|thread| Building {
                thread,
                changed: Vec::new(),
            })),
        }
    }
}

impl Clone for QueryIndex {
    /// A clone of an index that isn't ready yet is built again from the clone's board when it is
    /// first needed.
    fn clone(&self) -> QueryIndex {
        QueryIndex {
            ready: self.ready.clone(),
            building: Mutex::new(None),
        }
    }
}

impl std::fmt::Debug for QueryIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueryIndex")
            .field("ready", &self.ready.get().is_some())
            .finish_non_exhaustive()
    }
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
        Document::from_bytes_with(path, key, bytes, None)
    }

    /// [`Document::open`], with `hook` run on the index thread before the index is built.
    #[doc(hidden)]
    pub fn open_with_index_hook(
        path: &Path,
        key: String,
        hook: IndexHook,
    ) -> Result<Document, ApiError> {
        let bytes = std::fs::read(path).map_err(|e| file_error(path, &e))?;
        Document::from_bytes_with(path, key, bytes, Some(hook))
    }

    fn from_bytes_with(
        path: &Path,
        key: String,
        bytes: Vec<u8>,
        hook: Option<IndexHook>,
    ) -> Result<Document, ApiError> {
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| ApiError::io(format!("{} is not UTF-8 text", path.display())))?;
        let (mut board, drops) = read_board_reporting(&text)
            .map_err(|e| ApiError::io(format!("can't read {}: {e}", path.display())))?;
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
        let ReadProject {
            mut project,
            on_disk: project_on_disk,
            view: mut project_view,
        } = read_project(path)?;
        // `BOARD::SetProject`: a board file's own net classes replace the project's, and its
        // own design settings are the project's (which isn't loaded into them). With a project
        // file, that changes the project, which the first save writes, as KiCad's does. With
        // none, it is the project as loaded, which every save writes.
        let legacy_settings = board.design_settings.legacy.loaded;
        if legacy_settings {
            project.take_board_design_settings(&board.design_settings.legacy);
        }
        let legacy_classes = board.design_settings.net_settings.legacy_loaded;
        if legacy_classes {
            project.take_board_net_classes(&board.design_settings.net_settings);
        }
        if project_on_disk.is_some() && (legacy_settings || legacy_classes) {
            project_view = Some(project.view());
        }
        if project_on_disk.is_none() {
            project.saved();
            // With a legacy `.pro`, the board reads the project KiCad migrates it into, with
            // the board's own classes and design settings.
            if project_view.is_some() {
                project_view = Some(project.view());
            }
        }
        // The design settings take their maximum error from the project, as KiCad's do.
        let file_max_error = board.design_settings.legacy.max_error;
        if let Some(max_error) = project_view.as_ref().and_then(project_max_error) {
            board.design_settings.legacy.max_error = max_error;
        }
        // The board reads its nets' classes (a via's drill) from the project.
        if let Some(view) = &project_view {
            board.set_project_net_settings(view.net_settings.clone());
        }
        // `BOARD::BuildConnectivity`, as KiCad does when it loads a board: nets spread through
        // copper. The board isn't marked as changed, but the copy the index takes and the round
        // trip below see the new nets, and a save writes them.
        let (mut connectivity, spread) = Connectivity::load_on(&mut board, LOAD_THREADS);
        connectivity.set_threads(lf_connectivity::default_threads());
        if !spread.is_empty() {
            warnings.push(ReadWarning {
                kind: WARN_NET_REASSIGNED.to_string(),
                count: spread.len() as u64,
            });
        }
        // The index builds while the round trip below checks the board.
        let (nets, variables) = index_settings(project_view.as_ref());
        let index = QueryIndex::start(&board, connectivity.flashing(), nets, variables, hook);
        // The round trip is of the file, whose maximum error a save leaves as it was. A board
        // file's own net classes and design settings, which a save drops from it, aren't lost
        // when they moved into the project file, which a save writes.
        let max_error =
            std::mem::replace(&mut board.design_settings.legacy.max_error, file_max_error);
        let moved_classes = board
            .design_settings
            .net_settings
            .legacy_loaded
            .then(|| std::mem::take(&mut board.design_settings.net_settings));
        let moved_settings =
            legacy_settings.then(|| std::mem::take(&mut board.design_settings.legacy));
        let lossy = lossy_reason(&board);
        if let Some(settings) = moved_settings {
            board.design_settings.legacy = settings;
        }
        board.design_settings.legacy.max_error = max_error;
        if let Some(classes) = moved_classes {
            board.design_settings.net_settings = classes;
        }
        let nets_sent = board.nets.len();
        let zones = stale_zones::top_level_zones(&board);
        let view_without_project = project_on_disk
            .is_none()
            .then(|| project_view.clone())
            .flatten();
        Ok(Document {
            path: path.to_path_buf(),
            key,
            board,
            project,
            project_on_disk,
            project_view,
            view_without_project,
            history: History::default(),
            dirty: false,
            disk_hash: sha256(&bytes),
            lossy,
            warnings,
            connectivity,
            index,
            nets_sent,
            stale_zones: HashSet::new(),
            zones,
            footprint_texts: FootprintTexts::default(),
            libraries: None,
            fonts: Fonts::default(),
        })
    }

    /// The board's project file: the `.kicad_pro` as read and since changed, or KiCad's default
    /// project when there is none.
    pub fn project(&self) -> &ProjectFile {
        &self.project
    }

    /// What the board reads from its project, when it has a project file (or a legacy `.pro`,
    /// which is migrated into one).
    pub fn project_settings(&self) -> Option<&ProjectSettings> {
        self.project_view.as_ref()
    }

    /// Makes `tree` the project's settings, and what the board reads from them follow. The query
    /// index and the connectivity are left alone: see [`Document::follow_setup`].
    pub(crate) fn set_project_settings(&mut self, tree: &serde_json::Value) {
        if self.project.settings() != tree {
            *self.project.settings_mut() = tree.clone();
        }
        // A board with no project file reads what it read when it was opened until a setting
        // differs, and again once an undo takes the settings back to those it opened with.
        self.project_view = if self.project_on_disk.is_none() && !self.project.changed() {
            self.view_without_project.clone()
        } else {
            Some(self.project.view())
        };
    }

    /// After the board took a setup change (a commit, its undo or its redo): the project's
    /// settings become the change's, and the connectivity and the query index follow the
    /// board's setup and the project.
    pub(crate) fn follow_setup(&mut self, setup: &SetupChange) {
        if let Some((_, after)) = &setup.project {
            self.set_project_settings(after);
        }
        let board = setup.board.as_ref();
        let layers = board.is_some_and(|(before, after)| before.layers != after.layers);
        // A via's layers take in the mask of each side it isn't tented on, which the board's
        // tenting decides for a via without its own.
        let tenting = board.is_some_and(|(before, after)| {
            let tents = |s: &lf_board::BoardSetup| {
                (
                    s.design_settings.tent_vias_front,
                    s.design_settings.tent_vias_back,
                )
            };
            tents(before) != tents(after)
        });
        if layers || tenting {
            // The copper layers decide what joins what.
            self.connectivity = Connectivity::build(&self.board);
            self.connectivity
                .set_threads(lf_connectivity::default_threads());
        }
        if layers || setup.embedded.is_some() {
            // Each footprint child's text is written for the board's layers, and outline-font
            // text for the fonts the board embeds.
            self.footprint_texts = FootprintTexts::default();
        }
        let (nets, variables) = index_settings(self.project_view.as_ref());
        // When the net classes change, everything that reads a net's class follows: a via
        // without a drill of its own, which changes what copper joins, and the fills of zones
        // near copper whose clearance changed.
        // A board whose project is as it was read, with no project file, reads its own classes
        // again: an undo back to that takes the project's classes off the board.
        let classes_changed = match &self.project_view {
            Some(_) => self
                .board
                .project_net_settings()
                .is_none_or(|old| old.settings() != &nets),
            None => self.board.project_net_settings().is_some(),
        };
        let mut drills = false;
        if classes_changed {
            let old = self
                .board
                .project_net_settings()
                .cloned()
                .unwrap_or_else(|| CompiledNetSettings::new(board_net_settings(&self.board)));
            if self.project_view.is_some() {
                self.board.set_project_net_settings(nets.clone());
            } else {
                self.board.clear_project_net_settings();
            }
            drills = self
                .board
                .items()
                .any(|(_, item)| matches!(item, BoardItem::Via(via) if via.drill() <= 0));
            if drills && !layers && !tenting {
                self.connectivity = Connectivity::build(&self.board);
                self.connectivity
                    .set_threads(lf_connectivity::default_threads());
            }
            self.mark_clearance_changes(&old);
        }
        if layers || drills || board.is_some_and(|(b, a)| b.design_settings != a.design_settings) {
            // Shapes are measured with the design settings: index the board again.
            let inspector = Inspector::with_text_variables(
                &self.board,
                self.connectivity.flashing(),
                nets,
                variables,
            );
            self.index = QueryIndex {
                ready: OnceLock::from(inspector),
                building: Mutex::new(None),
            };
            return;
        }
        let properties = board.is_some_and(|(b, a)| b.properties != a.properties);
        self.inspector();
        if let Some(inspector) = self.index.ready.get_mut() {
            if setup.project.is_some() {
                inspector.set_net_settings(nets);
            }
            // Text reads the board's properties as well as the project's variables.
            if properties {
                inspector.remeasure_text(&self.board, variables);
            } else {
                inspector.set_text_variables(&self.board, variables);
            }
        }
    }

    /// Marks stale the fills of zones that a change of net classes leaves out of date: those
    /// near copper of a net whose clearance changed, and those of that net, as an edit of that
    /// copper would.
    fn mark_clearance_changes(&mut self, old: &CompiledNetSettings) {
        let own;
        let new = match self.board.project_net_settings() {
            Some(new) => new,
            None => {
                own = CompiledNetSettings::new(board_net_settings(&self.board));
                &own
            }
        };
        let mut nets: HashMap<&str, bool> = HashMap::new();
        let changes: Vec<Change> = self
            .board
            .items()
            .filter(|(_, item)| {
                item_net(item).is_some_and(|net| {
                    *nets.entry(net).or_insert_with(|| {
                        old.effective_class(net).clearance != new.effective_class(net).clearance
                    })
                })
            })
            .map(|(id, item)| Change {
                id: *id,
                before: Some(item.clone()),
                after: Some(item.clone()),
            })
            .collect();
        if !changes.is_empty() {
            self.stale_zones.extend(stale_zones::damaged_zones(
                &self.board,
                &self.zones,
                &changes,
            ));
        }
    }

    /// Whether the fill of `zone`, the item `id`, is out of date: a setting it depends on
    /// changed, or an edit changed copper near it. A rule area has no fill.
    pub(crate) fn fill_stale(&self, id: &ItemId, zone: &Zone) -> bool {
        !zone.is_rule_area && (zone.fill_stale || self.stale_zones.contains(id))
    }

    /// The UUIDs of the zones whose fills are out of date, sorted.
    pub fn stale_fills(&self) -> Vec<String> {
        // A setting that leaves a fill stale is an edit of its zone, so every stale zone is in
        // `stale_zones`; the top-level zones are looked at too for their own flags.
        let ids: BTreeSet<&ItemId> = self.zones.iter().chain(&self.stale_zones).collect();
        ids.into_iter()
            .filter(|id| {
                matches!(self.board.item(id), Some(BoardItem::Zone(zone)) if self.fill_stale(id, zone))
            })
            .map(ToString::to_string)
            .collect()
    }

    /// The project file, absolute: the board's path with the `.kicad_pro` extension.
    pub fn project_path(&self) -> PathBuf {
        self.path.with_extension("kicad_pro")
    }

    /// The project file's path relative to the workspace, as [`Document::key`] is the board's.
    pub fn project_key(&self) -> String {
        Path::new(&self.key)
            .with_extension("kicad_pro")
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Reads libraries from `libraries` instead of this machine's KiCad configuration.
    pub fn set_libraries(&mut self, libraries: Arc<Libraries>) {
        self.libraries = Some(libraries);
    }

    /// Finds outline fonts with `fonts`. Without it the board finds none, and text keeps the
    /// stroke font or the glyphs the file cached.
    ///
    /// The board's outline-font text is laid out again in the fonts it finds, as KiCad lays it
    /// out again after clearing the caches as it loads a board. That isn't an edit: nothing is
    /// committed, the board isn't marked modified and there is nothing to undo.
    pub fn set_fonts(&mut self, fonts: Arc<dyn FontResolver>) {
        self.fonts = Fonts(Some(fonts));
        self.relayout_outline_text();
    }

    /// Lays the board's outline-font text out again with the font lookup, if there is one,
    /// outside the history, and brings the query index up to date.
    fn relayout_outline_text(&mut self) -> Option<RelayoutReport> {
        let fonts = self.fonts.0.clone()?;
        let (_, variables) = index_settings(self.project_view.as_ref());
        let report = self
            .board
            .relayout_outline_text(fonts.as_ref(), |board, placement| {
                placement.resolved_text(board, &variables)
            });
        self.index_changed(&report.items);
        Some(report)
    }

    /// The font lookup given to [`Document::set_fonts`], if any.
    pub fn fonts(&self) -> Option<&Arc<dyn FontResolver>> {
        self.fonts.0.as_ref()
    }

    /// The footprint libraries this board sees: those given to [`Document::set_libraries`], or
    /// else one process-wide set made from the environment on first use.
    pub fn libraries(&self) -> Arc<Libraries> {
        self.libraries
            .clone()
            .unwrap_or_else(crate::library::default_libraries)
    }

    /// The query index, current with the board. Waits for it if it is still building. Should
    /// the build have failed, the index is built here instead.
    pub fn inspector(&self) -> &Inspector {
        self.index.ready.get_or_init(|| {
            let building = self
                .index
                .building
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(Building { thread, changed }) = building
                && let Ok(mut inspector) = thread.join()
            {
                if !changed.is_empty() {
                    inspector.update(&self.board, self.connectivity.flashing(), &changed);
                }
                return inspector;
            }
            let (nets, variables) = index_settings(self.project_view.as_ref());
            Inspector::with_text_variables(
                &self.board,
                self.connectivity.flashing(),
                nets,
                variables,
            )
        })
    }

    /// What the board's copper joins. After an edit, its missing connections are read only once
    /// [`Document::refresh_unconnected`] has worked them out.
    pub fn connectivity(&self) -> &Connectivity {
        &self.connectivity
    }

    /// Works out the missing connections that edits since they were last asked for may have
    /// changed, so they are those of the board as it is now. Returns at once when there are
    /// none.
    pub fn refresh_unconnected(&mut self) {
        self.connectivity.refresh_unconnected(&self.board);
    }

    /// The engine, for a reader of its missing connections. An edit that has left them to be
    /// worked out makes this an internal error, where reading them would fail.
    pub fn unconnected_engine(&self) -> Result<&Connectivity, ApiError> {
        if self.connectivity.unconnected_current() {
            Ok(&self.connectivity)
        } else {
            Err(ApiError::internal(
                "the missing connections are out of date; they weren't worked out after an edit",
            ))
        }
    }

    /// True once the query index is ready, so [`Document::inspector`] returns at once.
    pub fn query_index_ready(&self) -> bool {
        self.index.ready.get().is_some()
    }

    /// Brings the query index up to date after the items `ids` changed on the board. While it
    /// is still building, the IDs wait for it.
    pub(crate) fn index_changed(&mut self, ids: &[ItemId]) {
        if self.index_to_update(ids)
            && let Some(inspector) = self.index.ready.get_mut()
        {
            inspector.update(&self.board, self.connectivity.flashing(), ids);
        }
    }

    /// True when the query index is ready for the items `ids` that changed on the board. While
    /// it is still building, the IDs wait for it, and this is false.
    fn index_to_update(&mut self, ids: &[ItemId]) -> bool {
        if self.index.ready.get().is_none() {
            let building = self
                .index
                .building
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(building) = building
                && !building.thread.is_finished()
            {
                building.changed.extend_from_slice(ids);
                return false;
            }
            // Built, or never to be: collect it now, so changes don't pile up.
            self.inspector();
        }
        true
    }

    /// After `changes` went onto the board and the engine followed them: marks the zones they
    /// leave stale and brings the query index up to date for the items `ids`, while `write`
    /// puts the change set's text together. For large changes the three run side by side, as
    /// none changes the board or reads what another changes.
    pub(crate) fn settle<T: Send>(
        &mut self,
        changes: &[Change],
        ids: &[ItemId],
        write: impl FnOnce(&mut FootprintTexts, &Board) -> T + Send,
    ) -> T {
        let index_ready = self.index_to_update(ids);
        let Document {
            board,
            connectivity,
            index,
            stale_zones,
            zones,
            footprint_texts,
            ..
        } = self;
        let board = &*board;
        let flashing = connectivity.flashing();
        let inspector = index_ready.then(|| index.ready.get_mut()).flatten();
        let mut stale = move || mark_stale(stale_zones, zones, board, changes);
        let index = move || {
            if let Some(inspector) = inspector {
                inspector.update(board, flashing, ids);
            }
        };
        let write = || write(footprint_texts, board);
        if cfg!(target_arch = "wasm32")
            || lf_board::threads::forced() == Some(1)
            || work_of(changes) < SIDE_BY_SIDE_FROM
        {
            stale();
            index();
            return write();
        }
        std::thread::scope(|scope| {
            let written = scope.spawn(write);
            let marked = scope.spawn(stale);
            index();
            marked
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e));
            written
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e))
        })
    }

    /// The board's revision.
    pub fn revision(&self) -> u64 {
        self.history.revision()
    }

    /// Replaces the board with the one in `bytes`, read from its file, discarding unsaved
    /// edits and the undo history. The revision rises by one, so it never repeats one that
    /// clients have seen. The font lookup stays. On an error nothing changes.
    pub fn reload_from(&mut self, bytes: Vec<u8>) -> Result<(), ApiError> {
        let mut fresh = Document::from_bytes(&self.path, self.key.clone(), bytes)?;
        fresh.history = History::starting_at(self.revision() + 1);
        fresh.fonts = std::mem::take(&mut self.fonts);
        fresh.relayout_outline_text();
        *self = fresh;
        Ok(())
    }

    /// Reads the board's file again. See [`Document::reload_from`].
    pub fn reload(&mut self) -> Result<(), ApiError> {
        let bytes = std::fs::read(&self.path).map_err(|e| file_error(&self.path, &e))?;
        self.reload_from(bytes)
    }

    /// Writes the board to its file, and its project file when KiCad's save would write it.
    /// See [`crate::Command::Save`].
    ///
    /// Both files are checked for outside changes before either is written, so a refused save
    /// writes nothing. The project is written first, then the board, as KiCad's
    /// `SavePcbFile` writes them.
    pub fn save(&mut self, force: bool) -> Result<SavedFiles, ApiError> {
        if let Some(reason) = &self.lossy {
            return Err(ApiError::new(
                ErrorCode::LossySave,
                format!("saving would lose data: {reason}"),
            ));
        }
        // As `BOARD_LOADER::SaveBoard`: the file's generated tables say what the board says.
        let with_fonts = crate::setup::embedded_files::with_used_fonts(self);
        let text = save_board(with_fonts.as_ref().unwrap_or(&self.board)).map_err(|e| match e {
            WriteError::Lossy { .. } => ApiError::new(ErrorCode::LossySave, e.to_string()),
            _ => ApiError::internal(format!("the board can't be written: {e}")),
        })?;
        // The files are checked after the board is written out, which takes seconds for a
        // large board, so an edit made meanwhile is still caught. What is left is the moment
        // between this check and the rename: an edit landing there is replaced without a
        // conflict.
        let on_disk = read_if_present(&self.path)?.map(|bytes| sha256(&bytes));
        let project_path = self.project_path();
        let project_write = self.project_to_write(&project_path)?;
        // Every file that changed is named, so a forced save writes over nothing unreported.
        let mut changed = Vec::new();
        if on_disk != Some(self.disk_hash) {
            changed.push((self.path.clone(), self.key.clone()));
        }
        if let Some(write) = &project_write
            && write.on_disk != self.project_on_disk
        {
            changed.push((project_path.clone(), self.project_key()));
        }
        if !changed.is_empty() && !force {
            return Err(conflict(&changed));
        }

        if let Some(write) = &project_write {
            let before = self.project_on_disk.replace(sha256(write.text.as_bytes()));
            if let Err(e) = write_file(&project_path, &write.text) {
                self.project_on_disk = before;
                return Err(file_error(&project_path, &e));
            }
            self.project.saved();
            self.project_view = Some(self.project.view());
        }
        // The hash is the new file's before the rename puts it in place, so a watcher that
        // sees the rename finds the file it expects. A failed write puts the old hash back.
        let before = std::mem::replace(&mut self.disk_hash, sha256(text.as_bytes()));
        if let Err(e) = write_file(&self.path, &text) {
            self.disk_hash = before;
            return Err(file_error(&self.path, &e));
        }
        self.dirty = false;
        Ok(SavedFiles {
            warnings: self.save_warnings(),
            project_written: project_write.is_some(),
        })
    }

    /// What a save writes to the project file, or `None` when it leaves the file alone. As KiCad's
    /// `JSON_SETTINGS::SaveToFile`: an existing file is written when `flushToStore` finds the
    /// settings changed and the text differs from the file's bytes. A board with no project
    /// file gets one on every save, as KiCad's `SavePcbFile` gives it one. A file from a newer
    /// KiCad is never written: a save that would write it is refused, where KiCad's explicit
    /// save writes it anyway.
    fn project_to_write(&self, path: &Path) -> Result<Option<ProjectWrite>, ApiError> {
        let project = &self.project;
        let disk = read_if_present(path)?;
        let wanted = match &disk {
            Some(_) if project.is_future_format() => project.changed(),
            Some(_) => project.needs_write(),
            // `SavePcbFile` with `aChangeProject`, and the API's `SaveBoard`: with no project
            // file, every save writes one (`SaveProjectAs`).
            None => true,
        };
        if !wanted {
            return Ok(None);
        }
        let text = project.to_text();
        if disk.as_deref() == Some(text.as_bytes()) {
            return Ok(None);
        }
        if project.is_future_format() {
            return Err(ApiError {
                file: Some(self.project_key()),
                ..ApiError::invalid(format!(
                    "{} was written by a newer version of KiCad and is read-only; nothing was saved",
                    self.project_key()
                ))
            });
        }
        Ok(Some(ProjectWrite {
            text,
            on_disk: disk.map(|bytes| sha256(&bytes)),
        }))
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

fn mark_stale(
    stale: &mut HashSet<ItemId>,
    zones: &mut BTreeSet<ItemId>,
    board: &Board,
    changes: &[Change],
) {
    stale_zones::follow_zones(zones, board, changes);
    stale.extend(stale_zones::damaged_zones(board, zones, changes));
}

/// From this much work on, a commit's change-set text is written and its stale zones are found
/// on threads of their own while the query index follows. Below it, the threads would cost more
/// than they save.
const SIDE_BY_SIDE_FROM: usize = 128;

/// The work `changes` make for the index and the change set's text: one for each item, and
/// one more for each child of a footprint, which is written and indexed with it.
fn work_of(changes: &[Change]) -> usize {
    changes
        .iter()
        .map(|c| match c.after.as_ref().or(c.before.as_ref()) {
            Some(BoardItem::Footprint(fp)) => {
                1 + fp.fields.len()
                    + fp.drawings.len()
                    + fp.pads.len()
                    + fp.zones.len()
                    + fp.points.len()
                    + fp.groups.len()
                    + fp.constraints.len()
            }
            _ => 1,
        })
        .sum()
}

/// The threads the connectivity engine is built on when a board opens. More make opening VCU118
/// about 0.25 s faster, but the memory each thread frees stays with the process: a server holding
/// vme-wren used about 4% more. Edits use them all, which halves the time of an edit to a large
/// part.
const LOAD_THREADS: usize = 1;

/// What a save wrote, besides the board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFiles {
    /// What the writer left out of the board file on purpose.
    pub warnings: Vec<ReadWarning>,
    /// True when the project file was written too.
    pub project_written: bool,
}

/// `save_conflict` about the files that changed on disk, each as its path and its workspace
/// path: `file` names the first, `files` all of them.
fn conflict(changed: &[(PathBuf, String)]) -> ApiError {
    let paths: Vec<String> = changed
        .iter()
        .map(|(path, _)| path.display().to_string())
        .collect();
    let (were, it) = if paths.len() == 1 {
        ("it was", "it")
    } else {
        ("they were", "them")
    };
    ApiError {
        file: changed.first().map(|(_, key)| key.clone()),
        files: changed.iter().map(|(_, key)| key.clone()).collect(),
        ..ApiError::new(
            ErrorCode::SaveConflict,
            format!(
                "{} changed on disk since {were} opened or saved; save with force to write over {it}",
                paths.join(" and ")
            ),
        )
    }
}

/// The project text a save writes, and the hash of the file it replaces (`None` when there is
/// none).
struct ProjectWrite {
    text: String,
    on_disk: Option<[u8; 32]>,
}

/// A board's project as it was read.
struct ReadProject {
    project: ProjectFile,
    /// The `.kicad_pro`'s hash, when there is one.
    on_disk: Option<[u8; 32]>,
    /// What the board reads from it.
    view: Option<ProjectSettings>,
}

/// The project of the board at `path`: its `.kicad_pro`, or when there is none, KiCad's default
/// project, into which a legacy `.pro` beside the board is migrated as KiCad migrates it when it
/// opens the board.
fn read_project(path: &Path) -> Result<ReadProject, ApiError> {
    let project_path = path.with_extension("kicad_pro");
    let name = project_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if project_path.is_file() {
        let bytes = std::fs::read(&project_path).map_err(|e| file_error(&project_path, &e))?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| ApiError::io(format!("{} is not UTF-8 text", project_path.display())))?;
        let project = ProjectFile::parse(text, &name)
            .map_err(|e| ApiError::io(format!("can't read {}: {e}", project_path.display())))?;
        let view = Some(project.view());
        return Ok(ReadProject {
            project,
            on_disk: Some(sha256(&bytes)),
            view,
        });
    }
    let mut project = ProjectFile::new(&name);
    // `PROJECT_FILE::MigrateFromLegacy`: the legacy `.pro`'s settings move into the project,
    // which is then the project as loaded.
    let legacy = std::fs::read(path.with_extension("pro")).ok();
    let folder = path.parent().unwrap_or(path).to_string_lossy().into_owned();
    let view = legacy.map(|bytes| {
        let config = lf_project::LegacyConfig::parse_bytes(&bytes).with_project_dir(&folder);
        project.migrate_from_legacy(&config);
        project.view()
    });
    Ok(ReadProject {
        project,
        on_disk: None,
        view,
    })
}

/// The project's `board.design_settings.rules.max_error`, in internal units.
fn project_max_error(project: &ProjectSettings) -> Option<i32> {
    project
        .design_rules
        .get("max_error")
        .and_then(serde_json::Value::as_f64)
        .map(lf_geom::mm_to_iu)
}

/// The bytes of the file at `path`, or `None` when there is no file.
fn read_if_present(path: &Path) -> Result<Option<Vec<u8>>, ApiError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(file_error(path, &e)),
    }
}

/// The project's net settings and text variables, as the query index takes them.
pub(crate) fn index_settings(
    project: Option<&ProjectSettings>,
) -> (NetSettings, BTreeMap<String, String>) {
    project.map_or_else(Default::default, |p| {
        (p.net_settings.clone(), p.text_variables.clone())
    })
}

/// Items whose net the board was opened with changed, because copper joins them to another
/// net's pads, as KiCad changes them when it reads a board.
pub const WARN_NET_REASSIGNED: &str = "net_reassigned";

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
/// The round trip goes through [`lf_pcb_io::write_board_keyed`], which writes every arena key
/// as the item's UUID, so items the file gave no UUID come back under the keys they have now
/// rather than keys made up in a different read order. Each item's file UUID is then put back,
/// so the comparison sees what a saved file holds. That text differs from the saved file only
/// in those UUIDs, and writing it fails exactly when saving would.
pub fn lossy_reason(board: &Board) -> Option<String> {
    let text = match lf_pcb_io::write_board_keyed(board) {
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
