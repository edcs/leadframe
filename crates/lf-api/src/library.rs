// Ported from KiCad: none (Leadframe's view of the footprint libraries a board sees; the tables and their rules are in lf-library)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The footprint libraries of an open board.

use std::sync::{Arc, OnceLock};

use lf_library::{Libraries, LibraryConfig, ResolvedRow, Scope};

use crate::document::Document;
use crate::result::{LibraryList, LibraryRow, LibraryScope};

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
        let no_variables = Default::default();
        let variables = self
            .project
            .as_ref()
            .map_or(&no_variables, |p| &p.text_variables);
        let rows = self.libraries().rows(self.path.parent(), variables);
        LibraryList {
            libraries: rows.into_iter().map(row).collect(),
        }
    }
}
