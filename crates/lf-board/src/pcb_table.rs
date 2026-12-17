// Ported from KiCad: qa/tests/pcbnew/test_pcb_table.cpp (CellAddrCarriesPastZ), pcbnew/pcb_table.h, pcbnew/pcb_table.cpp (PCB_TABLE, GetRowCount, SetLayer, Move, Flip in a footprint, mirrorCellColumns, Compare), pcbnew/pcb_tablecell.cpp (PCB_TABLECELL) @ 2608f6001b
// Deliberate differences: a table keeps what its file holds: the grid, its strokes and its cells, each of them a text box with a span. A table on the board isn't flipped or turned here, only moved. The layout work KiCad does on a table (`Normalize`, `Autosize`, the borders it draws, the bounding box) isn't done.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::{FlipDirection, TransformTrs, Vector2I};

use crate::pcb_textbox::TextBox;
use crate::stroke_params::{LineStyle, Stroke};
use crate::{Kiid, LayerType, PcbLayerId};

/// `PCB_TABLECELL`: a text box that spans some columns and rows of its table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableCell {
    pub text_box: TextBox,
    pub col_span: i32,
    pub row_span: i32,
}

impl TableCell {
    /// `PCB_TABLECELL( table )`: one cell wide and high, mirrored when the table is on a back
    /// layer or in a flipped footprint, with a box as large as a cell can be.
    pub fn new(mirrored: bool) -> TableCell {
        let mut text_box = TextBox::default();
        text_box.text.attributes.mirrored = mirrored;
        let half = i32::MAX / 2;
        text_box.shape.end =
            Vector2I::new(text_box.shape.start.x + half, text_box.shape.start.y + half);
        TableCell {
            text_box,
            col_span: 1,
            row_span: 1,
        }
    }
}

/// `PCB_TABLE`: written as `(table ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ.
    pub uuid: Option<Kiid>,
    pub locked: bool,
    pub layer: PcbLayerId,
    pub col_count: i32,
    /// `m_colWidths`: a column the file gave no width has none.
    pub col_widths: BTreeMap<i32, i32>,
    pub row_heights: BTreeMap<i32, i32>,
    pub cells: Vec<TableCell>,
    pub stroke_external: bool,
    pub stroke_header_separator: bool,
    pub border_stroke: Stroke,
    pub stroke_rows: bool,
    pub stroke_columns: bool,
    pub separators_stroke: Stroke,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Table {
    /// `PCB_TABLE( parent, -1 )`, as the parser makes it.
    fn default() -> Self {
        Table {
            uuid: None,
            locked: false,
            layer: PcbLayerId::F_CU,
            col_count: 0,
            col_widths: BTreeMap::new(),
            row_heights: BTreeMap::new(),
            cells: Vec::new(),
            stroke_external: true,
            stroke_header_separator: true,
            border_stroke: Stroke::new(-1, LineStyle::Default),
            stroke_rows: true,
            stroke_columns: true,
            separators_stroke: Stroke::new(-1, LineStyle::Default),
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Table {
    /// `GetRowCount`: guarded against a table with no columns.
    pub fn row_count(&self) -> i32 {
        if self.col_count > 0 {
            i32::try_from(self.cells.len()).unwrap_or(i32::MAX) / self.col_count
        } else {
            0
        }
    }

    /// `GetColWidth`.
    pub fn col_width(&self, col: i32) -> i32 {
        self.col_widths.get(&col).copied().unwrap_or(0)
    }

    /// `GetRowHeight`.
    pub fn row_height(&self, row: i32) -> i32 {
        self.row_heights.get(&row).copied().unwrap_or(0)
    }

    /// `PCB_TABLECELL::GetAddr`: the spreadsheet address of the cell at `row` and `col`, the
    /// column named A to Z, then AA, AB and on.
    pub fn cell_addr(row: i32, col: i32) -> String {
        let mut name = String::new();
        let mut index = col;
        while index >= 0 {
            name.insert(0, char::from(b'A' + (index % 26) as u8));
            index = index / 26 - 1;
        }
        format!("{name}{}", row + 1)
    }

    /// The points `PCB_TABLE::Move` shifts: every cell's.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        for cell in &mut self.cells {
            cell.text_box.moved_points(f);
        }
    }

    /// `PCB_TABLE::Move` for a table that isn't in a footprint: each cell moves as a text box
    /// does (`PCB_TABLECELL` is a `PCB_TEXTBOX`).
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        for cell in &mut self.cells {
            cell.text_box.move_by(offset);
        }
    }

    /// `AddCell`: the cell goes on the table's layer.
    pub fn add_cell(&mut self, mut cell: TableCell) {
        cell.text_box.shape.layer = self.layer;
        self.cells.push(cell);
    }

    /// `SetLayer`: the cells follow.
    pub fn set_layer(&mut self, layer: PcbLayerId) {
        self.layer = layer;
        for cell in &mut self.cells {
            cell.text_box.shape.layer = layer;
        }
    }

    /// `PCB_TABLE::Flip` in a footprint placed by `fp`: every cell flips in the library frame,
    /// the columns run the other way round, and the table moves to the other side's layer.
    pub fn fp_flip(
        &mut self,
        fp: &TransformTrs,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        for cell in &mut self.cells {
            cell.text_box
                .fp_flip(fp, centre, direction, flip_layer, layer_type);
        }
        // Flipping a cell also turns its text half a turn, so in the frame the table reads in
        // it always comes out mirrored left to right.
        self.mirror_cell_columns();
        let old = self.col_widths.clone();
        let count = self.col_count;
        self.col_widths = (0..count)
            .map(|col| (col, old.get(&(count - 1 - col)).copied().unwrap_or(0)))
            .collect();
        let flipped = flip_layer(self.layer);
        self.set_layer(flipped);
    }

    /// `PCB_TABLE::OnFootprintTransformed`: the cells' glyphs are drawn again.
    pub fn on_footprint_transformed(&mut self) {
        for cell in &mut self.cells {
            cell.text_box.text.render_cache = None;
        }
    }

    /// `mirrorCellColumns`: each row's cells in the opposite order, a spanning cell keeping
    /// its own cells together.
    fn mirror_cell_columns(&mut self) {
        let cols = self.col_count;
        if cols <= 0 {
            return;
        }
        let (cols, rows) = (cols as usize, self.row_count() as usize);
        let old = self.cells.clone();
        for row in 0..rows {
            let offset = row * cols;
            let mut col = 0;
            while col < cols {
                let span = (old[offset + col].col_span.clamp(1, (cols - col) as i32)) as usize;
                for ii in 0..span {
                    self.cells[offset + cols - col - span + ii] = old[offset + col + ii].clone();
                }
                col += span;
            }
        }
    }

    /// `PCB_TABLE::Compare`.
    pub fn compare(&self, other: &Table) -> Ordering {
        let sign = |a: i32, b: i32| a.cmp(&b);
        let mut ord = self
            .cells
            .len()
            .cmp(&other.cells.len())
            .then(sign(self.col_count, other.col_count));
        for col in 0..self.col_count {
            ord = ord.then(sign(self.col_width(col), other.col_width(col)));
            if ord != Ordering::Equal {
                return ord;
            }
        }
        ord = ord.then(sign(self.row_count(), other.row_count()));
        for row in 0..self.row_count() {
            ord = ord.then(sign(self.row_height(row), other.row_height(row)));
            if ord != Ordering::Equal {
                return ord;
            }
        }
        if ord != Ordering::Equal {
            return ord;
        }
        for (a, b) in self.cells.iter().zip(&other.cells) {
            let cell = a.text_box.compare(&b.text_box);
            if cell != Ordering::Equal {
                return cell;
            }
        }
        Ordering::Equal
    }

    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(cols: i32, spans: &[i32]) -> Table {
        let mut t = Table {
            col_count: cols,
            ..Table::default()
        };
        for (n, span) in spans.iter().enumerate() {
            let mut cell = TableCell::new(false);
            cell.col_span = *span;
            cell.text_box.text.text = n.to_string();
            t.add_cell(cell);
        }
        t
    }

    /// `PcbTable/CellAddrCarriesPastZ`: column 26 isn't named "A" again.
    #[test]
    fn cell_addresses_carry_past_z() {
        assert_eq!(Table::cell_addr(0, 0), "A1");
        assert_eq!(Table::cell_addr(0, 25), "Z1");
        assert_eq!(Table::cell_addr(0, 26), "AA1");
        assert_eq!(Table::cell_addr(0, 27), "AB1");
        assert_eq!(Table::cell_addr(0, 51), "AZ1");
        assert_eq!(Table::cell_addr(0, 52), "BA1");
        assert_eq!(Table::cell_addr(0, 701), "ZZ1");
        assert_eq!(Table::cell_addr(0, 702), "AAA1");
        assert_eq!(Table::cell_addr(1, 26), "AA2");
    }

    #[test]
    fn a_table_with_no_columns_has_no_rows() {
        assert_eq!(table(0, &[1, 1]).row_count(), 0);
        assert_eq!(table(2, &[1, 1, 1, 1]).row_count(), 2);
    }

    #[test]
    fn flipping_columns_keeps_a_spanning_cell_together() {
        // One row of three columns: a cell spanning two, then a single one. The span stays
        // whole and moves to the end.
        let mut t = table(3, &[2, 1, 1]);
        t.mirror_cell_columns();
        let texts: Vec<&str> = t
            .cells
            .iter()
            .map(|c| c.text_box.text.text.as_str())
            .collect();
        assert_eq!(texts, ["2", "0", "1"]);
    }

    #[test]
    fn cells_take_the_layer_of_their_table() {
        let mut t = table(1, &[1]);
        t.set_layer(PcbLayerId::DWGS_USER);
        assert_eq!(t.cells[0].text_box.shape.layer, PcbLayerId::DWGS_USER);
    }
}
