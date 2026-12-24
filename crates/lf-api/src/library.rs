// Ported from KiCad: none (Leadframe's view of the footprint libraries a board sees; the tables and their rules are in lf-library)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The footprint libraries of an open board.

use std::sync::{Arc, OnceLock};

use lf_board::{Board, BoardItem, Footprint, Pad, PadAttrib, PadShape, PcbLayerId};
use lf_geom::iu_to_mm;
use lf_library::{Libraries, LibraryConfig, LibraryError, ResolvedRow, Scope, pad_counts, search};
use lf_pcb_io::read_footprint;

use crate::document::Document;
use crate::error::ApiError;
use crate::result::{
    FootprintHit, FootprintSearch, LibraryFootprint, LibraryList, LibraryPad, LibraryRow,
    LibraryScope, PointMm,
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
        LibraryList {
            libraries: self
                .library_rows(&self.libraries())
                .into_iter()
                .map(row)
                .collect(),
        }
    }

    /// The rows of `libraries` for this board.
    fn library_rows(&self, libraries: &Libraries) -> Vec<ResolvedRow> {
        let no_variables = Default::default();
        let variables = self
            .project
            .as_ref()
            .map_or(&no_variables, |p| &p.text_variables);
        libraries.rows(self.path.parent(), variables)
    }

    /// `get_library_footprint`: one footprint of a library, read from its file.
    pub(crate) fn library_footprint(
        &self,
        library: &str,
        name: &str,
    ) -> Result<LibraryFootprint, ApiError> {
        let libraries = self.libraries();
        let rows = self.library_rows(&libraries);
        let row = rows
            .iter()
            .find(|r| r.name == library)
            .ok_or_else(|| ApiError::not_found(format!("No library named '{library}'")))?;
        let sexpr = libraries.footprint_text(row, name).map_err(|e| match e {
            LibraryError::Io(message) => ApiError::io(message),
            other => ApiError::not_found(other.to_string()),
        })?;
        let scratch = read_footprint(&sexpr)
            .map_err(|e| ApiError::io(format!("Unable to read footprint '{name}': {e}")))?;
        let footprint = scratch
            .items()
            .find_map(|(_, item)| match item {
                BoardItem::Footprint(fp) => Some(&**fp),
                _ => None,
            })
            .ok_or_else(|| ApiError::io(format!("Footprint '{name}' has no footprint in it")))?;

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
            lib_id: format!("{}:{name}", row.name),
            description: footprint.lib_description.clone(),
            keywords: footprint.keywords.clone(),
            pad_count,
            unique_pad_count,
            size: size(&scratch, footprint),
            pads,
            sexpr,
        })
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
