// Ported from KiCad: none (the crate root)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's footprint libraries: the library tables that name them, and which libraries a board
//! sees.

mod catalog;
mod env;
mod manager;
mod matcher;
mod search;
mod settings;
mod table;

pub use catalog::{Catalog, CatalogEntry, CatalogError, LibraryError, pad_counts};
pub use env::{KICAD_MAJOR, expand, is_versioned_env_var, versioned_env_var_name};
pub use manager::{
    Libraries, LibraryConfig, ResolvedRow, Scope, TABLE_FILE_NAME, read_table_file,
    write_table_file,
};
pub use matcher::{CombinedMatcher, SearchTerm};
pub use search::{SearchHit, SearchResult, search};
pub use settings::{
    FOOTPRINTS_PIN, FootprintsPin, Platform, SETTINGS_VERSION, data_dir, data_dir_in,
    environment_vars, fetched_footprints_dir, standard_stock_dirs, user_settings_path,
};
pub use table::{
    LibraryTable, RowError, TableError, TableKind, TableRow, format_table, parse_table,
    verify_rows, wx_trim,
};
