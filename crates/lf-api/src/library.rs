// Ported from KiCad: pcbnew/dialogs/panel_fp_lib_table.cpp (PANEL_FP_LIB_TABLE::TransferDataFromWindow, PANEL_FP_LIB_TABLE::appendRowHandler), common/libraries/library_manager.cpp (LIBRARY_MANAGER::Table, which makes an empty project table when there is none), common/lib_table_grid_tricks.cpp (LIB_TABLE_GRID_TRICKS::VerifyTable, LIB_TABLE_GRID_TRICKS::AppendRowHandler) @ 97647cd
// Deliberate differences: `set_library_table` edits one row of one table per call where the dialog saves every table it shows, so only the table written is checked, not the other tables of the dialog; a row with an empty URI is refused where the dialog's grid silently deletes it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The footprint libraries of an open board.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use lf_board::footprint::LibId;
use lf_board::footprint_defaults::{FpDefaults, apply_default_settings};
use lf_board::pcb_field::FieldId;
use lf_board::{
    Board, BoardError, BoardItem, Footprint, ItemId, Pad, PadAttrib, PadShape, PcbLayerId,
};
use lf_commit::Change;
use lf_geom::{EdaAngle, FlipDirection, iu_to_mm};
use lf_inspect::ResolvedFrame;
use lf_library::{
    Libraries, LibraryConfig, LibraryError, ResolvedRow, Scope, TableRow, pad_counts, search,
    verify_rows, write_table_file, wx_trim,
};
use lf_pcb_io::read_footprint;

use crate::clipboard::clear_net;
use crate::command::{Command, LibraryTableRow};
use crate::dispatch::{board_error, framed_point};
use crate::document::Document;
use crate::edit::{Entry, Placing, Source, stage_entries};
use crate::error::ApiError;
use crate::result::{
    FootprintHit, FootprintSearch, LibraryFootprint, LibraryList, LibraryPad, LibraryRow,
    LibraryScope, PathVariable, PointMm,
};
use crate::view::{Extent, add_shape, footprint_extent};

/// The most footprints `search_footprints` returns by default.
const DEFAULT_SEARCH_LIMIT: usize = 50;

/// The most footprints `search_footprints` may be asked for.
const MAX_SEARCH_LIMIT: usize = 1000;

/// The libraries of this machine's KiCad, made from the environment on first use. A document
/// without libraries of its own uses these.
pub(crate) fn default_libraries() -> Arc<Libraries> {
    static DEFAULT: OnceLock<Arc<Libraries>> = OnceLock::new();
    DEFAULT
        .get_or_init(|| Arc::new(Libraries::new(LibraryConfig::from_environment())))
        .clone()
}

fn row(resolved: ResolvedRow) -> LibraryRow {
    LibraryRow {
        name: resolved.name,
        scope: match resolved.scope {
            Scope::Global => LibraryScope::Global,
            Scope::Project => LibraryScope::Project,
        },
        kind: resolved.kind,
        uri: resolved.uri,
        description: resolved.description,
        enabled: !resolved.disabled,
        hidden: resolved.hidden,
        loads: resolved.loads,
        error: resolved.error,
    }
}

impl Document {
    /// The libraries KiCad would load for this board, with its project's text variables and
    /// its folder for `${KIPRJMOD}`.
    pub(crate) fn library_list(&self) -> LibraryList {
        let libraries = self.libraries();
        LibraryList {
            libraries: self.library_rows(&libraries).into_iter().map(row).collect(),
            notice: libraries.config().notice.clone(),
            variables: Vec::new(),
        }
    }

    /// `list_libraries` with `table`: one table's own rows and the path variables.
    pub(crate) fn library_table(&self, table: LibraryScope) -> Result<LibraryList, ApiError> {
        let libraries = self.libraries();
        let scope = match table {
            LibraryScope::Global => Scope::Global,
            LibraryScope::Project => Scope::Project,
        };
        let no_variables = Default::default();
        let text_variables = self
            .project_view
            .as_ref()
            .map_or(&no_variables, |p| &p.text_variables);
        let rows = libraries
            .table_rows(scope, self.path.parent(), text_variables)
            .map_err(ApiError::io)?;
        let variables = libraries
            .path_variables(self.path.parent(), rows.iter().map(|r| r.uri.as_str()))
            .into_iter()
            .map(|(name, value)| PathVariable { name, value })
            .collect();
        Ok(LibraryList {
            libraries: rows.into_iter().map(row).collect(),
            notice: libraries.config().notice.clone(),
            variables,
        })
    }

    /// The rows of `libraries` for this board.
    pub(crate) fn library_rows(&self, libraries: &Libraries) -> Vec<ResolvedRow> {
        let no_variables = Default::default();
        let variables = self
            .project_view
            .as_ref()
            .map_or(&no_variables, |p| &p.text_variables);
        libraries.rows(self.path.parent(), variables)
    }

    /// `set_library_table`: one row of the project's or the global table added, changed or
    /// removed, checked as `VerifyTable` checks the grid, and the table written, as Manage
    /// Footprint Libraries' OK does. The board is left as it was.
    pub(crate) fn set_library_table(
        &self,
        action: &str,
        name: &str,
        global: bool,
        fields: Option<&LibraryTableRow>,
        position: Option<usize>,
    ) -> Result<LibraryList, ApiError> {
        let libraries = self.libraries();
        let (scope, which) = if global {
            (Scope::Global, "global")
        } else {
            (Scope::Project, "project")
        };
        let file = libraries
            .table_file(scope, self.path.parent())
            .ok_or_else(|| match (scope, &libraries.config().settings_dir) {
                (Scope::Global, Some(dir)) => ApiError::invalid(format!(
                    "KiCad's settings directory {} doesn't exist, so there is no global library \
                     table to write",
                    dir.display()
                )),
                (Scope::Global, None) => ApiError::invalid(
                    "KiCad's settings directory wasn't found, so there is no global library \
                     table to write",
                ),
                (Scope::Project, _) => {
                    ApiError::invalid("the board has no folder to hold its fp-lib-table")
                }
            })?;
        let mut table = libraries
            .table_for_edit(&file, scope)
            .map_err(ApiError::io)?;
        let find = |rows: &[TableRow]| {
            rows.iter().position(|r| r.name == name).ok_or_else(|| {
                ApiError::not_found(format!(
                    "The {which} library table has no row named '{name}'"
                ))
            })
        };

        match action {
            "add" => {
                let fields = fields.ok_or_else(|| {
                    ApiError::invalid("add needs `row`, with the new row's `uri`")
                })?;
                if fields.name.is_some() {
                    return Err(ApiError::invalid(
                        "add takes the new row's nickname as `name`, not `row.name`",
                    ));
                }
                let uri = fields
                    .uri
                    .clone()
                    .ok_or_else(|| ApiError::invalid("add needs `row.uri`"))?;
                // `AppendRowHandler`: a new row is of KiCad's own type.
                let row = TableRow {
                    name: name.to_string(),
                    kind: fields.kind.clone().unwrap_or_else(|| "KiCad".to_string()),
                    uri,
                    options: fields.options.clone().unwrap_or_default(),
                    description: fields.description.clone().unwrap_or_default(),
                    disabled: !fields.enabled.unwrap_or(true),
                    hidden: fields.hidden.unwrap_or(false),
                };
                let at = position.unwrap_or(table.rows.len());
                if at > table.rows.len() {
                    return Err(past_the_end(at, table.rows.len()));
                }
                table.rows.insert(at, row);
            }
            "change" => {
                if fields.is_none() && position.is_none() {
                    return Err(ApiError::invalid(
                        "change needs `row`, with the fields to set, or `position`",
                    ));
                }
                let index = find(&table.rows)?;
                if let Some(at) = position
                    && at >= table.rows.len()
                {
                    return Err(past_the_end(at, table.rows.len()));
                }
                let mut row = table.rows.remove(index);
                if let Some(fields) = fields {
                    set_fields(&mut row, fields);
                }
                table.rows.insert(position.unwrap_or(index), row);
            }
            "remove" => {
                if fields.is_some() || position.is_some() {
                    return Err(ApiError::invalid(
                        "remove takes only the row's `name`, not `row` or `position`",
                    ));
                }
                let index = find(&table.rows)?;
                table.rows.remove(index);
            }
            other => {
                return Err(ApiError::invalid(format!(
                    "action {other:?}: a row is \"add\"ed, \"change\"d or \"remove\"d"
                )));
            }
        }

        // `VerifyTable`: the checks, then the trimmed nicknames and URIs are what is saved.
        verify_rows(&table.rows).map_err(|e| ApiError::invalid(e.message))?;
        for row in &mut table.rows {
            row.name = wx_trim(&row.name).to_string();
            row.uri = wx_trim(&row.uri).to_string();
        }
        write_table_file(&file, &table).map_err(ApiError::io)?;
        Ok(self.library_list())
    }

    /// `get_library_footprint`: one footprint of a library, read from its file.
    pub(crate) fn library_footprint(
        &self,
        library: &str,
        name: &str,
    ) -> Result<LibraryFootprint, ApiError> {
        let sexpr = self.library_text(library, name)?;
        let (scratch, id) = read_library_footprint(&sexpr, name)?;
        let Some(BoardItem::Footprint(footprint)) = scratch.item(&id) else {
            return Err(ApiError::internal(format!("{id} is not a footprint")));
        };

        let (pad_count, unique_pad_count) = pad_counts(&scratch, footprint);
        let pads = footprint
            .pads
            .iter()
            .filter_map(|key| match scratch.item(key) {
                Some(BoardItem::Pad(pad)) => Some(library_pad(pad)),
                _ => None,
            })
            .collect();
        Ok(LibraryFootprint {
            lib_id: format!("{library}:{name}"),
            description: footprint.lib_description.clone(),
            keywords: footprint.keywords.clone(),
            pad_count,
            unique_pad_count,
            size: size(&scratch, footprint),
            pads,
            sexpr,
        })
    }

    /// The text of footprint `name` of the library `library`, as its file holds it.
    pub(crate) fn library_text(&self, library: &str, name: &str) -> Result<String, ApiError> {
        let libraries = self.libraries();
        let rows = self.library_rows(&libraries);
        let row = rows
            .iter()
            .find(|r| r.name == library)
            .ok_or_else(|| ApiError::not_found(format!("No library named '{library}'")))?;
        libraries.footprint_text(row, name).map_err(|e| match e {
            LibraryError::Io(message) => ApiError::io(message),
            other => ApiError::not_found(other.to_string()),
        })
    }

    /// `place_footprint`: the footprint `PlaceFootprint` adds, staged off the board, which is
    /// left as it was.
    pub(crate) fn stage_place_footprint(
        &mut self,
        command: &Command,
        frame: &ResolvedFrame,
    ) -> Result<StagedPlacement, ApiError> {
        let Command::PlaceFootprint {
            library,
            name,
            x,
            y,
            side,
            angle,
            reference,
        } = command
        else {
            return Err(ApiError::internal(format!(
                "{} is not place_footprint",
                command.name()
            )));
        };
        let back = match side.as_deref() {
            None | Some("front") => false,
            Some("back") => true,
            Some(other) => {
                return Err(ApiError::invalid(format!(
                    "side {other:?}: a footprint goes on the \"front\" or the \"back\""
                )));
            }
        };
        let angle = angle.unwrap_or(0.0);
        if !angle.is_finite() {
            return Err(ApiError::invalid(format!("angle {angle} is not finite")));
        }
        let to = framed_point(frame, *x, *y)?;

        // `LoadFootprintFromProject`: the footprint as its file holds it, with no nets.
        let sexpr = self.library_text(library, name)?;
        let lib_id = LibId {
            nickname: library.clone(),
            item_name: name.clone(),
        };
        let mut changes = self.staged_library_footprint(&sexpr, &lib_id, frame, true)?;
        let fp = changes
            .first()
            .map(|c| c.id)
            .ok_or_else(|| ApiError::internal(format!("footprint '{name}' added nothing")))?;
        let defaults = FpDefaults::of(&self.board, self.project_view.as_ref());
        place_new(&self.board, &mut changes, |work| {
            apply_default_settings(work, fp, &defaults);
            if let Some(BoardItem::Footprint(footprint)) = work.item_mut(&fp) {
                footprint.fpid = LibId {
                    nickname: library.clone(),
                    item_name: name.clone(),
                };
            }
            // `PlaceFootprint`: to the front if the library stored it flipped, at angle 0, at
            // the point.
            let Some(BoardItem::Footprint(footprint)) = work.item(&fp) else {
                return Err(BoardError::NotAFootprint(fp));
            };
            let (flipped, at) = (footprint.is_flipped(), footprint.position());
            if flipped {
                work.flip_footprint(&fp, at, FlipDirection::LeftRight)?;
            }
            work.set_footprint_orientation(&fp, EdaAngle::from_degrees(0.0))?;
            work.set_footprint_position(&fp, to)?;
            if let Some(reference) = reference {
                set_reference(work, &fp, reference);
            }
            // `R` and `F` pressed while placing: turned, then flipped, about the position.
            work.rotate_footprint(&fp, to, EdaAngle::from_degrees(angle))?;
            if back {
                work.flip_footprint(&fp, to, FlipDirection::LeftRight)?;
            }
            Ok(())
        })?;
        Ok(StagedPlacement { changes, added: fp })
    }

    /// The footprint of a `.kicad_mod` file's text, `lib_id`, with no nets and a new UUID for
    /// every item, staged off the board as additions: the footprint's first. `check_text`
    /// refuses outline-font text that can't be laid out (see [`Placing::check_text`]).
    pub(crate) fn staged_library_footprint(
        &mut self,
        sexpr: &str,
        lib_id: &LibId,
        frame: &ResolvedFrame,
        check_text: bool,
    ) -> Result<Vec<Change>, ApiError> {
        let name = &lib_id.item_name;
        let (mut scratch, id) = read_library_footprint(sexpr, name)?;
        let keys: Vec<ItemId> = scratch.items().map(|(k, _)| *k).collect();
        for key in keys {
            scratch.edit_item(&key, clear_net);
        }
        let text = lf_pcb_io::item_to_sexpr_in(&scratch, &id)
            .map_err(|e| ApiError::internal(format!("footprint '{name}': {e}")))?;
        let node = lf_sexpr::parse(&text)
            .map_err(|e| ApiError::internal(format!("footprint '{name}': {e}")))?;
        let entry = Entry {
            given: lib_id.format(),
            source: Source::Text(node),
            board_zone_names_only: false,
        };
        let fonts = self.fonts().cloned();
        let how = Placing {
            create_nets: false,
            keep_paths: false,
            fonts: fonts.as_deref(),
            check_text,
        };
        let staged = stage_entries(&mut self.board, vec![entry], how, None, frame)?;
        Ok(staged.changes)
    }

    /// `search_footprints`: the chooser's search over the libraries this board sees, waiting
    /// for any of them still being read.
    pub(crate) fn footprint_search(
        &self,
        query: &str,
        library: Option<&str>,
        limit: Option<usize>,
    ) -> Result<FootprintSearch, ApiError> {
        let limit = limit.unwrap_or(DEFAULT_SEARCH_LIMIT);
        if limit > MAX_SEARCH_LIMIT {
            return Err(ApiError::invalid(format!(
                "limit {limit} is over {MAX_SEARCH_LIMIT}, the most a search returns"
            )));
        }
        let libraries = self.libraries();
        let rows = self.library_rows(&libraries);
        if let Some(name) = library {
            let row = rows
                .iter()
                .find(|r| r.name == name)
                .ok_or_else(|| ApiError::not_found(format!("No library named '{name}'")))?;
            if !row.loads {
                return Err(ApiError::not_found(row.not_loaded().to_string()));
            }
        }
        let found = search(&libraries.catalog(&rows), query, library, limit);
        Ok(FootprintSearch {
            items: found
                .items
                .into_iter()
                .map(|hit| FootprintHit {
                    lib_id: hit.lib_id,
                    description: hit.description,
                    keywords: hit.keywords,
                    pad_count: hit.pad_count,
                })
                .collect(),
            total: found.total,
            truncated: found.truncated,
        })
    }
}

/// The width and height of the courtyard's box, or of the footprint's pads and shapes when it
/// has no courtyard.
fn size(board: &Board, footprint: &Footprint) -> PointMm {
    let mut courtyard = Extent::default();
    for key in &footprint.drawings {
        if let Some(BoardItem::Shape(shape)) = board.item(key)
            && (shape.layer == PcbLayerId::F_CRTYD || shape.layer == PcbLayerId::B_CRTYD)
        {
            add_shape(&mut courtyard, shape, Some(&footprint.transform));
        }
    }
    let extent = match courtyard.to_mm() {
        Some(_) => courtyard,
        None => footprint_extent(board, footprint),
    };
    extent
        .to_mm()
        .map_or(PointMm { x: 0.0, y: 0.0 }, |b| PointMm {
            x: b.x_max - b.x_min,
            y: b.y_max - b.y_min,
        })
}

/// A pad where its file puts it.
fn library_pad(pad: &Pad) -> LibraryPad {
    let at = pad.position(None);
    LibraryPad {
        number: pad.number.clone(),
        shape: match pad.shape(PcbLayerId::F_CU) {
            PadShape::Circle => "circle",
            PadShape::Rectangle => "rect",
            PadShape::Oval => "oval",
            PadShape::Trapezoid => "trapezoid",
            PadShape::RoundRect => "roundrect",
            PadShape::ChamferedRect => "chamfered_rect",
            PadShape::Custom => "custom",
        }
        .to_string(),
        kind: match pad.attribute() {
            PadAttrib::Pth => "thru_hole",
            PadAttrib::Smd => "smd",
            PadAttrib::Conn => "connect",
            PadAttrib::Npth => "np_thru_hole",
            PadAttrib::NonComponent => "non_component",
        }
        .to_string(),
        x: iu_to_mm(at.x),
        y: iu_to_mm(at.y),
    }
}

/// What a `place_footprint` adds: the footprint and what it owns, from absent to placed.
pub(crate) struct StagedPlacement {
    pub changes: Vec<Change>,
    /// The footprint's key.
    pub added: ItemId,
}

/// The footprint of a `.kicad_mod` file's text, on a board of its own, with its key.
fn read_library_footprint(sexpr: &str, name: &str) -> Result<(Board, ItemId), ApiError> {
    let scratch = read_footprint(sexpr)
        .map_err(|e| ApiError::io(format!("Unable to read footprint '{name}': {e}")))?;
    let id = scratch
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Footprint(_)).then_some(*id))
        .ok_or_else(|| ApiError::io(format!("Footprint '{name}' has no footprint in it")))?;
    Ok((scratch, id))
}

/// Runs `place` on the new items, staged as `changes`, on a board of their own with `board`'s
/// layers, and stages them as it leaves them.
fn place_new(
    board: &Board,
    changes: &mut [Change],
    place: impl FnOnce(&mut Board) -> Result<(), BoardError>,
) -> Result<(), ApiError> {
    let mut work = work_board(board, changes)?;
    place(&mut work).map_err(|e| board_error(&e))?;
    for change in changes.iter_mut() {
        change.after = work.item(&change.id).cloned();
    }
    Ok(())
}

/// The new items, staged as `changes`, on a board of their own with `board`'s layers.
pub(crate) fn work_board(board: &Board, changes: &[Change]) -> Result<Board, ApiError> {
    let mut work = Board::new(board.header.clone());
    work.layers = board.layers.clone();
    let owned: HashSet<ItemId> = changes
        .iter()
        .filter_map(|c| c.after.as_ref())
        .flat_map(Board::referenced_ids)
        .collect();
    for top_level in [true, false] {
        for change in changes {
            let Some(item) = &change.after else { continue };
            if owned.contains(&change.id) == top_level {
                continue;
            }
            let put = if top_level {
                work.add_item(change.id, item.clone())
            } else {
                work.add_owned_item(change.id, item.clone())
            };
            put.map_err(|e| board_error(&e))?;
        }
    }
    Ok(work)
}

/// The footprint's Reference field takes `reference`.
fn set_reference(board: &mut Board, footprint: &ItemId, reference: &str) {
    let Some(BoardItem::Footprint(fp)) = board.item(footprint) else {
        return;
    };
    let fields = fp.fields.clone();
    for key in fields {
        if let Some(BoardItem::Field(field)) = board.item_mut(&key)
            && field.id == FieldId::Reference
        {
            // `SetReference` through `SetText`, which clears the render cache.
            field.text.text.text = reference.to_string();
            field.text.text.render_cache = None;
            return;
        }
    }
}

/// `change`: the fields given take their new values.
fn set_fields(row: &mut TableRow, fields: &LibraryTableRow) {
    let LibraryTableRow {
        name,
        kind,
        uri,
        options,
        description,
        enabled,
        hidden,
    } = fields;
    if let Some(name) = name {
        row.name.clone_from(name);
    }
    if let Some(kind) = kind {
        row.kind.clone_from(kind);
    }
    if let Some(uri) = uri {
        row.uri.clone_from(uri);
    }
    if let Some(options) = options {
        row.options.clone_from(options);
    }
    if let Some(description) = description {
        row.description.clone_from(description);
    }
    if let Some(enabled) = enabled {
        row.disabled = !enabled;
    }
    if let Some(hidden) = hidden {
        row.hidden = *hidden;
    }
}

fn past_the_end(position: usize, rows: usize) -> ApiError {
    ApiError::invalid(format!(
        "position {position} is past the table's end: it has {rows} rows, counted from 0"
    ))
}
