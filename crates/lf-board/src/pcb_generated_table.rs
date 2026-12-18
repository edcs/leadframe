// Ported from KiCad: pcbnew/pcb_generated_table.h, pcbnew/pcb_generated_table.cpp (GENERATED_TABLE_ROW, GENERATED_TABLE_CONTENT, IsDataRow, dataRows, IsStale, RebuildCells, migrateRows, setAutosizedRowHeights, metricRowHeight, minRowHeight, nearestDataCell, styleFromColumn, copyCellStyle, textAt, toHorizJustify), pcbnew/board_tables/generated_table_refresh.h, pcbnew/board_tables/generated_table_refresh.cpp (GENERATED_TABLE_REFRESH, RefreshGeneratedTables), pcbnew/pcb_drill_chart.cpp (DRILL_PROFILE_PENDING) @ 2608f6001b
// Deliberate differences: the drill chart is the only generated table, so the pending board state a refresh holds is its symbol profile rather than any kind asked for, and the refresh tells no listeners. A cell made by a rebuild gets a name-based UUID from its table's and a count, where KiCad makes a random one, and a cell read without a UUID is given one the same way before the rebuild, as KiCad's reader would have. Two new rows that report the same thing don't share their old row's cells: the second gets new ones. The table is laid out on the board, not in a footprint.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What every generated table shares: laying out the rows it reports so each row's
//! formatting follows what it reports, and refreshing the tables on a board.

use std::collections::{BTreeMap, BTreeSet};

use lf_geom::Vector2I;

use crate::design_settings::DrillSymbolProfile;
use crate::eda_text::HorizAlign;
use crate::pcb_drill_chart::{GeneratedAlign, GeneratedColumn};
use crate::pcb_table::{Table, TableCell};
use crate::text_vars::TextEnv;
use crate::{Board, BoardChild, BoardItem, ItemId, Kiid};

/// `GENERATED_TABLE_ROW`: one data row, and the identity its formatting follows across
/// rebuilds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GeneratedRow {
    pub key: String,
    pub cells: Vec<String>,
}

/// `GENERATED_TABLE_CONTENT`: what a generated table reports, one entry per cell below the
/// heading row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GeneratedContent {
    /// Keyed, below the heading row.
    pub rows: Vec<GeneratedRow>,
    /// Unkeyed rows below the data, such as totals.
    pub trailer: Vec<Vec<String>>,
}

/// `textAt`: a row short of cells for a column shows it blank.
fn text_at(cells: &[String], col: usize) -> &str {
    cells.get(col).map_or("", String::as_str)
}

/// `toHorizJustify`.
fn to_horiz_justify(align: GeneratedAlign) -> HorizAlign {
    match align {
        GeneratedAlign::Left => HorizAlign::Left,
        GeneratedAlign::Center => HorizAlign::Center,
        GeneratedAlign::Right => HorizAlign::Right,
    }
}

/// `GENERATED_TABLE_REFRESH`: one pass of rebuilding tables. The board state they would
/// change reaches the board only on [`GeneratedTableRefresh::commit`].
#[derive(Debug, Default)]
pub struct GeneratedTableRefresh {
    /// `DRILL_PROFILE_PENDING::m_Profile`, seeded from the board on first use.
    drill_profile: Option<DrillSymbolProfile>,
}

impl GeneratedTableRefresh {
    /// `Pending<DRILL_PROFILE_PENDING>()`: the pass's drill symbol profile, the board's until
    /// a table assigns into it.
    pub fn drill_profile(&mut self, board: &Board) -> &mut DrillSymbolProfile {
        self.drill_profile
            .get_or_insert_with(|| board.design_settings.drill_symbol_profile.clone())
    }

    /// `Commit`: every pending state written back to the board.
    pub fn commit(self, board: &mut Board) {
        if let Some(profile) = self.drill_profile {
            board.design_settings.drill_symbol_profile = profile;
        }
    }
}

/// The parts of a generated table its layout works on: the table, its row keys, the columns
/// it shows, and how many rows below the data a table without keys tells by position.
pub(crate) struct GeneratedLayout<'a> {
    pub table: &'a mut Table,
    pub row_keys: &'a mut BTreeMap<i32, String>,
    pub columns: &'a [GeneratedColumn],
    pub positional_trailers: i32,
}

/// `IsDataRow`: a row that reports on the board. A table without row keys has only position
/// to go on: every row below the heading but the last `positional_trailers`.
pub(crate) fn is_data_row(
    table: &Table,
    row_keys: &BTreeMap<i32, String>,
    positional_trailers: i32,
    row: i32,
) -> bool {
    if row_keys.is_empty() {
        return row >= 1 && row <= table.row_count() - 1 - positional_trailers;
    }
    row_keys.contains_key(&row)
}

/// `PCB_GENERATED_TABLE::IsStale`: whether the cells no longer say what `content` says.
pub(crate) fn is_stale(
    table: &Table,
    row_keys: &BTreeMap<i32, String>,
    columns: &[GeneratedColumn],
    content: &GeneratedContent,
) -> bool {
    let cols = columns.len() as i32;
    let data_rows = content.rows.len() as i32;
    let rows = 1 + data_rows + content.trailer.len() as i32;
    if table.col_count != cols || table.row_count() != rows {
        return true;
    }
    let differs = |row: i32, col: i32, text: &str| {
        table
            .cell(row, col)
            .is_none_or(|c| c.text_box.text.text != text)
    };
    for (col, column) in columns.iter().enumerate() {
        if differs(0, col as i32, &column.heading) {
            return true;
        }
    }
    for (ii, row) in content.rows.iter().enumerate() {
        let r = 1 + ii as i32;
        if row_keys.get(&r) != Some(&row.key) {
            return true;
        }
        for col in 0..columns.len() {
            if differs(r, col as i32, text_at(&row.cells, col)) {
                return true;
            }
        }
    }
    for (ii, trailer) in content.trailer.iter().enumerate() {
        for col in 0..columns.len() {
            if differs(1 + data_rows + ii as i32, col as i32, text_at(trailer, col)) {
                return true;
            }
        }
    }
    false
}

/// A UUID for a new cell of `table`, from the table's and a count, that no cell in `used` has.
fn mint_cell_uuid(table: Option<Kiid>, used: &mut BTreeSet<Kiid>) -> Kiid {
    let base = table.unwrap_or_default();
    let mut n: u64 = 0;
    loop {
        let id = Kiid::from_name(&format!("{base}/cell/{n}"));
        if used.insert(id) {
            return id;
        }
        n += 1;
    }
}

/// Gives every cell without a UUID one: see [`mint_cell_uuid`].
fn mint_missing_uuids(table: &mut Table, used: &mut BTreeSet<Kiid>) {
    for c in &table.cells {
        if let Some(id) = c.text_box.uuid {
            used.insert(id);
        }
    }
    let base = table.uuid;
    for c in &mut table.cells {
        if c.text_box.uuid.is_none() {
            c.text_box.uuid = Some(mint_cell_uuid(base, used));
        }
    }
}

/// `copyCellStyle`: the text attributes, knockout and margins of `donor`.
fn copy_cell_style(cell: &mut TableCell, donor: &TableCell) {
    cell.text_box.text.attributes = donor.text_box.text.attributes.clone();
    cell.text_box.knockout = donor.text_box.knockout;
    cell.text_box.margins = donor.text_box.margins;
}

impl GeneratedLayout<'_> {
    fn is_data_row(&self, row: i32) -> bool {
        is_data_row(self.table, self.row_keys, self.positional_trailers, row)
    }

    /// `dataRows`.
    fn data_rows(&self) -> Vec<i32> {
        (1..self.table.row_count())
            .filter(|r| self.is_data_row(*r))
            .collect()
    }

    /// `migrateRows`: each row's cells moved to the row that reports the same thing; rows whose
    /// key has gone are dropped and rows for a new key are made, leaving `rows` by `cols`.
    fn migrate_rows(&mut self, rows: i32, cols: i32, new_keys: &[String], mirrored: bool) {
        let old_cols = self.table.col_count;
        if old_cols <= 0 || cols <= 0 || self.table.cells.is_empty() {
            return;
        }
        let old_rows = self.table.cells.len() as i32 / old_cols;
        let first_data_row = 1;
        let mut old_row_by_key: BTreeMap<&str, i32> = BTreeMap::new();
        let mut old_first_data = old_rows;
        let mut old_last_data = -1;
        // A legacy table's data rows have no identity beyond their position. Its trailers
        // still go by role, or a data row appearing would take over the totals.
        let positional = self.row_keys.is_empty();
        if positional {
            old_first_data = first_data_row;
            old_last_data = first_data_row - 1;
            for row in first_data_row..old_rows {
                if self.is_data_row(row) {
                    old_last_data = row;
                }
            }
        } else {
            for (&old_row, key) in self.row_keys.iter() {
                if old_row < 0 || old_row >= old_rows {
                    continue;
                }
                old_row_by_key.insert(key.as_str(), old_row);
                old_first_data = old_first_data.min(old_row);
                old_last_data = old_last_data.max(old_row);
            }
            if old_row_by_key.is_empty() {
                return;
            }
        }
        let new_data_count = new_keys.iter().filter(|k| !k.is_empty()).count() as i32;
        let mut source_row = vec![-1; rows as usize];
        // The heading is matched from the end of its run, so it stays the heading when a
        // title is added or removed.
        for ii in 0..first_data_row {
            let old_idx = old_first_data - (first_data_row - ii);
            if old_idx >= 0 {
                source_row[ii as usize] = old_idx;
            }
        }
        if positional {
            let count = new_data_count.min(old_last_data - old_first_data + 1);
            for ii in 0..count {
                source_row[(first_data_row + ii) as usize] = old_first_data + ii;
            }
        } else {
            for ii in first_data_row..rows {
                let key = &new_keys[ii as usize];
                if key.is_empty() {
                    continue;
                }
                if let Some(&old) = old_row_by_key.get(key.as_str()) {
                    source_row[ii as usize] = old;
                }
            }
        }
        let trailing_new_start = first_data_row + new_data_count;
        for ii in trailing_new_start..rows {
            let old_idx = old_last_data + 1 + (ii - trailing_new_start);
            if old_idx < old_rows {
                source_row[ii as usize] = old_idx;
            }
        }

        let mut old: Vec<Option<TableCell>> = std::mem::take(&mut self.table.cells)
            .into_iter()
            .map(Some)
            .collect();
        let mut new_cells: Vec<Option<TableCell>> = vec![None; (rows * cols) as usize];
        let mut new_heights = BTreeMap::new();
        for ii in 0..rows {
            let src = source_row[ii as usize];
            if src < 0 {
                continue;
            }
            // A column added since the last rebuild has no cell to carry, and one taken away
            // leaves its cells behind with the rest of the uncarried ones.
            for col in 0..old_cols.min(cols) {
                let from = (src * old_cols + col) as usize;
                new_cells[(ii * cols + col) as usize] = old[from].take();
            }
            if let Some(&h) = self.table.row_heights.get(&src) {
                new_heights.insert(ii, h);
            }
        }
        let layer = self.table.layer;
        self.table.cells = new_cells
            .into_iter()
            .map(|c| {
                c.unwrap_or_else(|| {
                    let mut cell = TableCell::new(mirrored);
                    cell.text_box.shape.layer = layer;
                    cell
                })
            })
            .collect();
        self.table.row_heights = new_heights;
    }

    /// `metricRowHeight`: the height `row` needs by its cells' line count, line spacing, pen
    /// width and margins.
    fn metric_row_height(&self, env: &TextEnv, row: i32) -> i32 {
        let mut height = 0;
        for col in 0..self.table.col_count {
            let Some(cell) = self.table.cell(row, col) else {
                continue;
            };
            let lines = cell.shown_text(env, row, col).matches('\n').count() as i32 + 1;
            let a = &cell.text_box.text.attributes;
            let interline =
                lf_geom::ki_round(crate::font::interline(f64::from(a.size.y)) * a.line_spacing);
            let m = &cell.text_box.margins;
            height = height.max(
                lines
                    .wrapping_mul(interline)
                    .wrapping_add(cell.pen_width())
                    .wrapping_add(m[1])
                    .wrapping_add(m[3]),
            );
        }
        height
    }

    /// `minRowHeight`: the smallest height `row` may take with its text still inside it.
    fn min_row_height(&self, env: &TextEnv, row: i32) -> i32 {
        use crate::eda_text::VertAlign;
        let mut height = 0;
        for col in 0..self.table.col_count {
            let Some(cell) = self.table.cell(row, col) else {
                continue;
            };
            let Some((b, anchor)) = cell.glyph_box(env, row, col) else {
                continue;
            };
            let above = anchor.y.wrapping_sub(b[1]);
            let below = b[3].wrapping_sub(anchor.y);
            let m = &cell.text_box.margins;
            // Centred text ignores the vertical margins, while top and bottom text sits one
            // margin in.
            height = height.max(match cell.text_box.text.attributes.v_align {
                VertAlign::Top => m[1].wrapping_add(below),
                VertAlign::Bottom => m[3].wrapping_add(above),
                VertAlign::Center => 2_i32.wrapping_mul(above.max(below)),
            });
        }
        height
    }

    /// `setAutosizedRowHeights`: every row keeps the height it held while its text still fits,
    /// and otherwise takes what its text needs with margins. A data row that held none takes
    /// the height most data rows held, or with none held, what the tallest one needs.
    fn set_autosized_row_heights(&mut self, env: &TextEnv, needed: &[i32]) {
        let rows = self.table.row_count();
        // Cells take the widths first, or the line metrics below follow the old wrap.
        self.table.normalize();
        let mut held = vec![0; rows as usize];
        let mut fit = vec![0; rows as usize];
        for row in 0..rows {
            let r = row as usize;
            held[r] = self.table.row_height(row).max(0);
            let need = needed.get(r).copied().unwrap_or(0);
            fit[r] = if self.is_data_row(row) {
                need.max(self.metric_row_height(env, row))
            } else {
                need
            };
        }
        let mut max_need = 0;
        let mut counts: BTreeMap<i32, i32> = BTreeMap::new();
        for row in self.data_rows() {
            let r = row as usize;
            max_need = max_need.max(fit[r]);
            if held[r] > 0 {
                *counts.entry(held[r]).or_insert(0) += 1;
            }
        }
        let mut common = max_need;
        let mut common_count = 0;
        for (&height, &count) in &counts {
            if count >= common_count {
                common = height;
                common_count = count;
            }
        }
        for row in 0..rows {
            let r = row as usize;
            let height = if self.is_data_row(row) && held[r] == 0 {
                common
            } else {
                held[r]
            };
            let keep = height > 0 && height >= self.min_row_height(env, row);
            self.table
                .row_heights
                .insert(row, if keep { height } else { fit[r] });
        }
    }

    /// `nearestDataCell`: the nearest data cell in `col` among `styled`.
    fn nearest_data_cell(&self, row: i32, col: i32, styled: &BTreeSet<Kiid>) -> Option<usize> {
        let rows = self.table.row_count();
        for dist in 1..rows {
            for r in [row - dist, row + dist] {
                if r < 1 || r >= rows || !self.is_data_row(r) {
                    continue;
                }
                if let Some(cell) = self.table.cell(r, col)
                    && cell.text_box.uuid.is_some_and(|id| styled.contains(&id))
                {
                    return Some((r * self.table.col_count + col) as usize);
                }
            }
        }
        None
    }

    /// `setCell` in `RebuildCells`: a cell that wasn't there before the rebuild takes the
    /// formatting of the nearest data cell in its column (`styleFromColumn`), then the text and
    /// the column's alignment.
    fn set_cell(&mut self, existing: &BTreeSet<Kiid>, row: i32, col: i32, text: &str) {
        let idx = (row * self.table.col_count + col) as usize;
        let Some(cell) = self.table.cells.get(idx) else {
            return;
        };
        if !cell.text_box.uuid.is_some_and(|id| existing.contains(&id)) {
            // A heading, or a cell with no styled data cell in its column, keeps a new cell's
            // defaults: `styleNewCell` does nothing for a drill chart.
            let donor = if row > 0 {
                self.nearest_data_cell(row, col, existing)
            } else {
                None
            };
            if let Some(donor) = donor {
                let donor = self.table.cells[donor].clone();
                copy_cell_style(&mut self.table.cells[idx], &donor);
            }
        }
        let align = to_horiz_justify(self.columns[col as usize].align);
        let cell = &mut self.table.cells[idx];
        cell.text_box.text.text = text.to_string();
        // The column's alignment.
        cell.text_box.text.attributes.h_align = align;
    }

    /// `RebuildCells` once the content is generated: the cells laid out for `content`, each
    /// row's formatting following its key, and the table kept where it was. `mirrored` is
    /// whether a new cell of this table is.
    pub(crate) fn rebuild(&mut self, env: &TextEnv, content: &GeneratedContent, mirrored: bool) {
        let cols = self.columns.len() as i32;
        let data_rows = content.rows.len() as i32;
        // The headings are the header row. A table carries no caption of its own.
        let rows = 1 + data_rows + content.trailer.len() as i32;
        // A new cell carries a half-INT_MAX rectangle and the layout anchors on cell 0's
        // centre, so without holding the old position a rebuild lands the table half a metre
        // off the board.
        let anchor = self.table.position();

        let mut new_keys = vec![String::new(); rows as usize];
        for (ii, row) in content.rows.iter().enumerate() {
            new_keys[1 + ii] = row.key.clone();
        }

        // By UUID: a cell's identity survives the rebuild.
        let mut used = BTreeSet::new();
        mint_missing_uuids(self.table, &mut used);
        let existing = used.clone();

        self.migrate_rows(rows, cols, &new_keys, mirrored);
        self.table.col_count = cols;
        self.table.resize_cells(rows, cols, mirrored);
        mint_missing_uuids(self.table, &mut used);

        self.row_keys.clear();
        for (ii, key) in new_keys.iter().enumerate() {
            if !key.is_empty() {
                self.row_keys.insert(ii as i32, key.clone());
            }
        }

        let headings: Vec<String> = self.columns.iter().map(|c| c.heading.clone()).collect();
        for (col, heading) in headings.iter().enumerate() {
            self.set_cell(&existing, 0, col as i32, heading);
        }
        for (ii, row) in content.rows.iter().enumerate() {
            for col in 0..cols {
                self.set_cell(
                    &existing,
                    1 + ii as i32,
                    col,
                    text_at(&row.cells, col as usize),
                );
            }
        }
        for (ii, trailer) in content.trailer.iter().enumerate() {
            for col in 0..cols {
                self.set_cell(
                    &existing,
                    1 + data_rows + ii as i32,
                    col,
                    text_at(trailer, col as usize),
                );
            }
        }

        // The measuring wraps text to its cell, so a reused cell narrower than its new text
        // would keep the wrap. Widen those to their unwrapped text, which the autosize then
        // tightens.
        let mut prewidened = false;
        for col in 0..cols {
            let mut width = 0;
            for row in 0..rows {
                let Some(cell) = self.table.cell(row, col) else {
                    continue;
                };
                let pen = cell.pen_width();
                let a = &cell.text_box.text.attributes;
                let extents = crate::font::string_boundary_limits(
                    &cell.unwrapped_shown_text(env, row, col),
                    a.size,
                    pen,
                    a.italic,
                );
                let m = &cell.text_box.margins;
                // The text breaks at the width less margins, and the line break takes the pen
                // off too.
                width = width.max(
                    extents
                        .x
                        .wrapping_add(pen)
                        .wrapping_add(2_i32.wrapping_mul(m[0].wrapping_add(m[2]))),
                );
            }
            if width > self.table.col_width(col) {
                self.table.col_widths.insert(col, width);
                prewidened = true;
            }
        }
        if prewidened {
            self.table.normalize();
        }

        // `Autosize`, with this table's row heights.
        let (widths, needed) = self.table.autosize_needs(env);
        for (col, width) in widths.into_iter().enumerate() {
            self.table.col_widths.insert(col as i32, width);
        }
        self.set_autosized_row_heights(env, &needed);
        self.table.normalize();

        // After autosizing, or the authored width never shows, and as a minimum so a width
        // saved against a narrower board can't clip its text.
        let mut widened = false;
        for (col, column) in self.columns.iter().enumerate() {
            if column.width > self.table.col_width(col as i32) {
                self.table.col_widths.insert(col as i32, column.width);
                widened = true;
            }
        }
        if widened {
            self.table.normalize();
        }

        let at = self.table.position();
        self.table.move_cells(Vector2I::new(
            anchor.x.wrapping_sub(at.x),
            anchor.y.wrapping_sub(at.y),
        ));
    }
}

impl Board {
    /// The generated tables on the board, in board order.
    fn generated_table_ids(&self) -> Vec<ItemId> {
        // The arena keeps the tables' IDs: looking up every child costs a tree search each,
        // which on a board with many tracks is most of a move's time.
        let tables: Vec<ItemId> = self.arena().drill_chart_ids().copied().collect();
        if tables.is_empty() {
            return tables;
        }
        self.children
            .iter()
            .filter_map(|c| match c {
                BoardChild::Item(id) => tables.contains(id).then_some(*id),
                _ => None,
            })
            .collect()
    }

    /// Whether a refresh would rebuild any table.
    pub fn has_stale_generated_tables(&self) -> bool {
        self.generated_table_ids().iter().any(|id| {
            matches!(self.item(id), Some(BoardItem::DrillChart(chart)) if chart.is_stale(self))
        })
    }

    /// `RefreshGeneratedTables`: brings every generated table on the board up to date and
    /// says how many were rebuilt. The symbols the tables assign reach the board's profile
    /// only once every table has rebuilt.
    pub fn refresh_generated_tables(&mut self) -> i32 {
        self.refresh_generated_tables_reporting().len() as i32
    }

    /// [`Board::refresh_generated_tables`], giving each rebuilt table's ID and the item as it
    /// was before, so a caller can record the rebuild as changes.
    pub fn refresh_generated_tables_reporting(&mut self) -> Vec<(ItemId, BoardItem)> {
        let mut refresh = GeneratedTableRefresh::default();
        let mut rebuilt = Vec::new();
        for id in self.generated_table_ids() {
            let Some(BoardItem::DrillChart(chart)) = self.item(&id) else {
                continue;
            };
            if !chart.is_stale(self) {
                continue;
            }
            let mut chart = (**chart).clone();
            chart.rebuild_cells_with(self, &mut refresh);
            rebuilt.push((id, chart));
        }
        if rebuilt.is_empty() {
            return Vec::new();
        }
        refresh.commit(self);
        let mut before = Vec::with_capacity(rebuilt.len());
        for (id, chart) in rebuilt {
            if let Some(item) = self.item(&id) {
                before.push((id, item.clone()));
            }
            if let Some(BoardItem::DrillChart(c)) = self.item_mut(&id) {
                **c = chart;
            }
        }
        before
    }
}
