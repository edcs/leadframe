// Ported from KiCad: none (the crate root)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's footprint libraries: the library tables that name them.

mod table;

pub use table::{
    LibraryTable, RowError, TableError, TableKind, TableRow, format_table, parse_table, verify_rows,
};
