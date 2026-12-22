// Ported from KiCad: qa/tests/pcbnew/test_pcb_table.cpp (CellAddrCarriesPastZ), pcbnew/pcb_table.h, pcbnew/pcb_table.cpp (PCB_TABLE, GetRowCount, ResizeCells, SetLayer, GetPosition, GetBoundingBox, Normalize, Autosize, Move, Rotate, Flip, Mirror, mirrorCellColumns, Compare), pcbnew/pcb_tablecell.cpp (PCB_TABLECELL, GetUnwrappedShownText, GetShownText), pcbnew/pcb_textbox.cpp (TransformTextToPolySet for text in the stroke font) @ 717864d
// Deliberate differences: a table keeps what its file holds: the grid, its strokes and its cells, each of them a text box with a span. `Normalize` and `Autosize` lay out a table on the board, not one in a footprint, and measure text in the stroke font whatever its font, as Leadframe has no outline fonts; a cell's text is resolved without the project's text variables. The borders KiCad draws aren't worked out here. `Normalize` keeps the cells' glyphs when it turns them square and back, where `PCB_TEXTBOX::Rotate` drops them; `Rotate` drops them all. The table's box is the cells' boxes and the border, without the drawn outline's caches.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::shape_polygon::transform_oval_to_polygon;
use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I};

use crate::pcb_textbox::TextBox;
use crate::stroke_params::{LineStyle, Stroke};
use crate::text_vars::{TextEnv, shown_cell_text};
use crate::{Kiid, LayerType, PcbLayerId};

/// `ARC_LOW_DEF`: the error text polygons are cut to when a table measures its cells.
const ARC_LOW_DEF: i32 = 20_000;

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

    /// `GetEffectiveTextPenWidth`.
    pub fn pen_width(&self) -> i32 {
        let text = &self.text_box.text;
        text.effective_pen_width(text.attributes.size, text.attributes.stroke_width)
    }

    /// `GetUnwrappedShownText( FOR_CANVAS )` for the cell at `row` and `col` of a table on the
    /// board: `ROW`, `COL` and `ADDR` are the cell's place.
    pub fn unwrapped_shown_text(&self, env: &TextEnv, row: i32, col: i32) -> String {
        let extra = move |token: &mut String| -> bool {
            match token.as_str() {
                "ROW" => *token = (row + 1).to_string(),
                "COL" => *token = (col + 1).to_string(),
                "ADDR" => *token = Table::cell_addr(row, col),
                _ => return false,
            }
            true
        };
        let tb = &self.text_box;
        shown_cell_text(env, &tb.text.text, tb.shape.layer, None, &extra)
    }

    /// `PCB_TABLECELL::GetShownText( FOR_CANVAS )`: the text broken to the width of the cell
    /// less its margins.
    pub fn shown_text(&self, env: &TextEnv, row: i32, col: i32) -> String {
        let text = self.unwrapped_shown_text(env, row, col);
        let tb = &self.text_box;
        let angle = tb.text_angle(None);
        let corners = tb.corners_in_sequence(None, angle);
        let mut col_width = match corners.as_slice() {
            [c0, c1, ..] => (*c1 - *c0).euclidean_norm(),
            _ => 0,
        };
        let m = &tb.margins;
        let horizontal = angle.0 == 0.0 || angle.0 == 180.0;
        col_width = col_width.wrapping_sub(if horizontal {
            m[0].wrapping_add(m[2])
        } else {
            m[1].wrapping_add(m[3])
        });
        let a = &tb.text.attributes;
        crate::font::linebreak_text(&text, col_width, a.size, self.pen_width(), a.italic)
    }

    /// The box of `TransformTextToPolySet( ..., 0, ARC_LOW_DEF, ERROR_INSIDE )` turned back by
    /// the draw rotation about the draw position, as `[x_min, y_min, x_max, y_max]`, and the
    /// draw position; `None` when the text draws nothing.
    pub fn glyph_box(&self, env: &TextEnv, row: i32, col: i32) -> Option<([i32; 4], Vector2I)> {
        let shown = self.shown_text(env, row, col);
        let tb = &self.text_box;
        let angle = tb.text_angle(None);
        let anchor = tb.draw_pos();
        let pen = self.pen_width();
        let mut attrs = tb.text.attributes.clone();
        attrs.stroke_width = pen;
        // The stroke callback takes `VECTOR2I`, which a `VECTOR2D` converts to by truncation,
        // clamped to the int range: what `as` does.
        let round = |p: (f64, f64)| Vector2I::new(p.0 as i32, p.1 as i32);
        let mut b: Option<[i32; 4]> = None;
        for line in crate::font::draw_polylines(&shown, &attrs, anchor, angle) {
            for w in line.windows(2) {
                for p in transform_oval_to_polygon(round(w[0]), round(w[1]), pen, ARC_LOW_DEF, 0) {
                    let p = if angle == EdaAngle::ANGLE_0 {
                        p
                    } else {
                        p.rotate_about(anchor, -angle)
                    };
                    b = Some(match b {
                        None => [p.x, p.y, p.x, p.y],
                        Some([x0, y0, x1, y1]) => {
                            [x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)]
                        }
                    });
                }
            }
        }
        b.map(|b| (b, anchor))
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

    /// `GetCell`: `None` past the cells the table has.
    pub fn cell(&self, row: i32, col: i32) -> Option<&TableCell> {
        let i = usize::try_from(row.checked_mul(self.col_count)?.checked_add(col)?).ok()?;
        if col < 0 || col >= self.col_count {
            return None;
        }
        self.cells.get(i)
    }

    /// [`Table::cell`], to change.
    pub fn cell_mut(&mut self, row: i32, col: i32) -> Option<&mut TableCell> {
        let i = usize::try_from(row.checked_mul(self.col_count)?.checked_add(col)?).ok()?;
        if col < 0 || col >= self.col_count {
            return None;
        }
        self.cells.get_mut(i)
    }

    /// `PCB_TABLE::GetPosition`: the first cell's, or the origin for a table with none.
    pub fn position(&self) -> Vector2I {
        self.cells
            .first()
            .map_or(Vector2I::default(), |c| c.text_box.shape.start)
    }

    /// `ResizeCells`: `rows` by `cols` cells, dropping from the end or adding new cells there,
    /// mirrored as a cell of this table is.
    pub fn resize_cells(&mut self, rows: i32, cols: i32, mirrored: bool) {
        let wanted =
            usize::try_from(rows.max(0)).unwrap_or(0) * usize::try_from(cols.max(0)).unwrap_or(0);
        self.col_count = cols;
        self.cells.truncate(wanted);
        while self.cells.len() < wanted {
            self.add_cell(TableCell::new(mirrored));
        }
    }

    /// `PCB_TABLE::Move` for a table on the board.
    pub fn move_cells(&mut self, offset: Vector2I) {
        self.move_by(offset);
    }

    /// `m_colWidths[col]`: the width, a missing one stored as 0 first.
    fn col_width_entry(&mut self, col: i32) -> i32 {
        *self.col_widths.entry(col).or_insert(0)
    }

    /// `m_rowHeights[row]`: the height, a missing one stored as 0 first.
    fn row_height_entry(&mut self, row: i32) -> i32 {
        *self.row_heights.entry(row).or_insert(0)
    }

    /// `PCB_TABLE::Normalize` for a table on the board: every cell takes the box its row and
    /// column give it, laid out from the first cell's centre, which stays where it was.
    pub fn normalize(&mut self) {
        let Some(first) = self.cells.first() else {
            return;
        };
        let angle = first.text_box.text_angle(None);
        let centre = |tb: &TextBox| {
            let b = tb.bounding_box(None).unwrap_or([0; 4]);
            let half =
                |lo: i32, hi: i32| (i64::from(lo) + (i64::from(hi) - i64::from(lo)) / 2) as i32;
            Vector2I::new(half(b[0], b[2]), half(b[1], b[3]))
        };
        let stable = centre(&first.text_box);
        let (span_c, span_r) = (first.col_span, first.row_span);
        let mut w0 = self.col_width_entry(0);
        let mut h0 = self.row_height_entry(0);
        for ii in 1..span_c {
            w0 = w0.wrapping_add(self.col_width_entry(ii));
        }
        for ii in 1..span_r {
            h0 = h0.wrapping_add(self.row_height_entry(ii));
        }
        if angle != EdaAngle::ANGLE_0 {
            for cell in &mut self.cells {
                cell.text_box.rotate(stable, -angle);
            }
        }
        let origin = Vector2I::new(stable.x.wrapping_sub(w0 / 2), stable.y.wrapping_sub(h0 / 2));
        let (rows, cols) = (self.row_count(), self.col_count);
        let mut y = origin.y;
        for row in 0..rows {
            let mut x = origin.x;
            let row_height = self.row_height_entry(row);
            for col in 0..cols {
                let col_width = self.col_width_entry(col);
                let idx = (row * cols + col) as usize;
                let (cs, rs) = (self.cells[idx].col_span, self.cells[idx].row_span);
                let mut w = col_width;
                let mut h = row_height;
                if cs > 1 || rs > 1 {
                    for ii in col + 1..col + cs {
                        w = w.wrapping_add(self.col_width_entry(ii));
                    }
                    for ii in row + 1..row + rs {
                        h = h.wrapping_add(self.row_height_entry(ii));
                    }
                }
                let shape = &mut self.cells[idx].text_box.shape;
                shape.start = Vector2I::new(x, y);
                shape.end = Vector2I::new(x.wrapping_add(w), y.wrapping_add(h));
                x = x.wrapping_add(col_width);
            }
            y = y.wrapping_add(row_height);
        }
        if angle != EdaAngle::ANGLE_0 {
            for cell in &mut self.cells {
                cell.text_box.rotate(stable, angle);
            }
        }
        let moved = centre(&self.cells[0].text_box);
        if moved != stable {
            self.move_by(stable - moved);
        }
    }

    /// The measuring half of `PCB_TABLE::Autosize`: each column's width and each row's
    /// height as the cells' text needs them, with margins.
    pub fn autosize_needs(&self, env: &TextEnv) -> (Vec<i32>, Vec<i32>) {
        let (rows, cols) = (self.row_count(), self.col_count);
        let mut extents = vec![(0, 0); (rows.max(0) * cols.max(0)) as usize];
        for row in 0..rows {
            for col in 0..cols {
                let idx = (row * cols + col) as usize;
                if let Some((b, _)) = self.cells[idx].glyph_box(env, row, col) {
                    extents[idx] = (b[2].wrapping_sub(b[0]), b[3].wrapping_sub(b[1]));
                }
            }
        }
        let mut widths = Vec::new();
        for col in 0..cols {
            let mut width = 0;
            for row in 0..rows {
                let idx = (row * cols + col) as usize;
                let m = &self.cells[idx].text_box.margins;
                let margins = m[0].wrapping_add(m[2]);
                // `std::max<int>`: the sum is a double, cut to an int.
                width = width.max((f64::from(extents[idx].0) + f64::from(margins) * 1.5) as i32);
            }
            widths.push(width);
        }
        let mut needed = Vec::new();
        for row in 0..rows {
            let mut height = 0;
            for col in 0..cols {
                let idx = (row * cols + col) as usize;
                let m = &self.cells[idx].text_box.margins;
                height = height.max(extents[idx].1.wrapping_add(m[1]).wrapping_add(m[3]));
            }
            needed.push(height);
        }
        (widths, needed)
    }

    /// `PCB_TABLE::Autosize` for a plain table: every column and row as its text needs.
    pub fn autosize(&mut self, env: &TextEnv) {
        let (widths, needed) = self.autosize_needs(env);
        for (col, width) in widths.into_iter().enumerate() {
            self.col_widths.insert(col as i32, width);
        }
        for (row, height) in needed.into_iter().enumerate() {
            self.row_heights.insert(row as i32, height);
        }
        self.normalize();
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
        self.reverse_col_widths();
        let flipped = flip_layer(self.layer);
        self.set_layer(flipped);
    }

    /// `PCB_TABLE::GetBoundingBox` for a table on the board: the box round every cell's,
    /// grown by half the border's width when the border is drawn, as `[left, top, right,
    /// bottom]`; `None` with no cells.
    pub fn bounding_box(&self) -> Option<[i32; 4]> {
        let mut b: Option<[i32; 4]> = None;
        for cell in &self.cells {
            let Some(c) = cell.text_box.bounding_box(None) else {
                continue;
            };
            b = Some(match b {
                None => c,
                Some(b) => [
                    b[0].min(c[0]),
                    b[1].min(c[1]),
                    b[2].max(c[2]),
                    b[3].max(c[3]),
                ],
            });
        }
        let mut b = b?;
        if self.stroke_external {
            let grow = self.border_stroke.width / 2;
            b = [
                b[0].wrapping_sub(grow),
                b[1].wrapping_sub(grow),
                b[2].wrapping_add(grow),
                b[3].wrapping_add(grow),
            ];
        }
        Some(b)
    }

    /// `PCB_TABLE::Rotate` for a table on the board: every cell turns about `centre` as a
    /// text box does (its box slides, the turn goes into its text angle, its glyphs are
    /// dropped), then the grid is laid out again.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        if self.cells.is_empty() {
            return;
        }
        for cell in &mut self.cells {
            cell.text_box.rotate(centre, angle);
            cell.text_box.text.render_cache = None;
        }
        self.normalize();
    }

    /// `PCB_TABLE::Flip` for a table on the board. The table is turned square to the board,
    /// each cell flips about the table's position, the columns run the other way round, the
    /// table moves to the other side's layer and is laid out again, then turned back; last it
    /// moves so its box sits where the flip puts the box it started with.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        let Some(original) = self.bounding_box() else {
            // KiCad reads the first cell; a table with none only changes sides.
            let flipped = flip_layer(self.layer);
            self.set_layer(flipped);
            return;
        };
        let target = match direction {
            FlipDirection::LeftRight => Vector2I::new(
                (2 * i64::from(centre.x) - i64::from(original[2])) as i32,
                original[1],
            ),
            FlipDirection::TopBottom => Vector2I::new(
                original[0],
                (2 * i64::from(centre.y) - i64::from(original[3])) as i32,
            ),
        };
        let original_angle = self.cells[0].text_box.text_angle(None);
        if original_angle != EdaAngle::ANGLE_0 {
            self.rotate(self.position(), -original_angle);
        }
        let origin = self.position();
        for cell in &mut self.cells {
            cell.text_box
                .flip(origin, direction, flip_layer, layer_type);
        }
        // Flipping a cell turns its text 180 degrees and the grid is laid out in the frame the
        // cells read in, so that turn reverses the rows already. Only the columns are left.
        self.mirror_cell_columns();
        self.reverse_col_widths();
        let flipped = flip_layer(self.layer);
        self.set_layer(flipped);
        self.normalize();
        if original_angle != EdaAngle::ANGLE_0 {
            self.rotate(self.position(), -original_angle);
        }
        if let Some(now) = self.bounding_box() {
            self.move_by(target - Vector2I::new(now[0], now[1]));
        }
    }

    /// `PCB_TABLE::Mirror` for a table on the board: a flip with the layers and the
    /// mirroring put back. A top to bottom mirror turns the table half a turn first, since
    /// a half turn and a left to right flip make a top to bottom one. `flip` is the table's
    /// own `Flip`, which a generated table adds to.
    pub(crate) fn mirror_with(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip: &mut dyn FnMut(&mut Table, Vector2I, FlipDirection),
    ) {
        let layer = self.layer;
        let cells: Vec<(PcbLayerId, bool)> = self
            .cells
            .iter()
            .map(|c| (c.text_box.shape.layer, c.text_box.text.attributes.mirrored))
            .collect();
        // KiCad puts each cell's state back by identity; the flip reorders the cells in each
        // row as `mirrorCellColumns` does, so the state follows that order here.
        let order = self.mirrored_column_order();
        if direction == FlipDirection::TopBottom {
            self.rotate(centre, EdaAngle::ANGLE_180);
        }
        flip(self, centre, FlipDirection::LeftRight);
        self.set_layer(layer);
        for (cell, old) in self.cells.iter_mut().zip(order) {
            if let Some(&(layer, mirrored)) = cells.get(old) {
                cell.text_box.shape.layer = layer;
                cell.text_box.text.attributes.mirrored = mirrored;
            }
        }
    }

    /// `PCB_TABLE::Mirror` for a plain table on the board.
    pub fn mirror(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        self.mirror_with(centre, direction, &mut |t, c, d| {
            t.flip(c, d, flip_layer, layer_type)
        });
    }

    /// The column widths in the opposite order, as a flip leaves them.
    fn reverse_col_widths(&mut self) {
        let old = self.col_widths.clone();
        let count = self.col_count;
        self.col_widths = (0..count)
            .map(|col| (col, old.get(&(count - 1 - col)).copied().unwrap_or(0)))
            .collect();
    }

    /// `PCB_TABLE::OnFootprintTransformed`: the cells' glyphs are drawn again.
    pub fn on_footprint_transformed(&mut self) {
        for cell in &mut self.cells {
            cell.text_box.text.render_cache = None;
        }
    }

    /// The order `mirrorCellColumns` leaves the cells in: for each place, the index of the
    /// cell that moves there. Each row's cells run the opposite way, a spanning cell keeping
    /// its own cells together.
    fn mirrored_column_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.cells.len()).collect();
        let cols = self.col_count;
        if cols <= 0 {
            return order;
        }
        let (cols, rows) = (cols as usize, self.row_count() as usize);
        for row in 0..rows {
            let offset = row * cols;
            let mut col = 0;
            while col < cols {
                let span = (self.cells[offset + col]
                    .col_span
                    .clamp(1, (cols - col) as i32)) as usize;
                for ii in 0..span {
                    order[offset + cols - col - span + ii] = offset + col + ii;
                }
                col += span;
            }
        }
        order
    }

    /// `mirrorCellColumns`: each row's cells in the opposite order, a spanning cell keeping
    /// its own cells together.
    fn mirror_cell_columns(&mut self) {
        let order = self.mirrored_column_order();
        let old = std::mem::take(&mut self.cells);
        self.cells = order.iter().map(|&ii| old[ii].clone()).collect();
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
