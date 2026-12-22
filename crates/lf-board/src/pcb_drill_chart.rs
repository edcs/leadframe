// Ported from KiCad: pcbnew/pcb_drill_chart.h, pcbnew/pcb_drill_chart.cpp (PCB_DRILL_CHART, buildGroups, IsStale, IsDataRow, operator==, generate, spanText, operationText, protectionText, toleranceText, symbolText, onRebuilt, onColumnsReversed), pcbnew/pcb_generated_table.h (PCB_GENERATED_TABLE), pcbnew/pcb_generated_table.cpp (PCB_GENERATED_TABLE::Flip), pcbnew/board_tables/generated_table_schema.cpp (GENERATED_TABLE_SCHEMA, Validate, tokens, FormatGeneratedTableLength), pcbnew/drill/drill_chart_template.cpp (DrillChartSchema, DRILL_CHART_FILTER), pcbnew/tools/pcb_selection_tool.cpp (selectGeneratedTableRow, the row it picks) @ 717864d
// Deliberate differences: the board keeps no drill generation, so a chart is stale when it hasn't been built since it was read, or when what it would show differs from its cells and row shapes (`PCB_GENERATED_TABLE::IsStale`, with the shapes, which have no text, compared too), where KiCad compares the generation it was built at with the board's; `built` stands for `m_builtGeneration` and isn't compared. Nothing changes the totals setting between rebuilds, so the setting a keyless chart was laid out with (`m_laidOutShowTotals`) is the one it has. Hidden columns stay in the one column list with their flag, where KiCad keeps them apart with the position they came from.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet};

use crate::{Board, LayerType, PcbLayerId};
use lf_geom::{FlipDirection, Vector2I};

use crate::design_settings::{DrillMarkMode, DrillSymbolProfile};
use crate::drill_chart_model::{DrillChartGroup, build_drill_chart};
use crate::drill_enumerator::enumerate_drill_spans;
use crate::drill_operation::DrillOpKind;
use crate::drill_symbol_assigner::{assign_drill_symbols, resolve_drill_symbols};
use crate::padstack::is_back_layer;
use crate::pcb_generated_table::{
    GeneratedContent, GeneratedLayout, GeneratedRow, GeneratedTableRefresh, is_data_row, is_stale,
};
use crate::pcb_table::Table;
use crate::stroke_params::{LineStyle, Stroke};
use crate::text_vars::TextEnv;

/// `GENERATED_TABLE_ALIGN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratedAlign {
    Left,
    Center,
    Right,
}

impl GeneratedAlign {
    /// `GeneratedTableAlignToken`.
    pub fn token(self) -> &'static str {
        match self {
            GeneratedAlign::Left => "left",
            GeneratedAlign::Center => "center",
            GeneratedAlign::Right => "right",
        }
    }

    /// `GeneratedTableAlignFromToken`.
    pub fn from_token(token: &str) -> Option<GeneratedAlign> {
        match token {
            "left" => Some(GeneratedAlign::Left),
            "center" => Some(GeneratedAlign::Center),
            "right" => Some(GeneratedAlign::Right),
            _ => None,
        }
    }
}

/// `GENERATED_TABLE_UNITS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratedUnits {
    Mm,
    Inch,
    Mils,
}

impl GeneratedUnits {
    /// `GeneratedTableUnitsToken`.
    pub fn token(self) -> &'static str {
        match self {
            GeneratedUnits::Mm => "mm",
            GeneratedUnits::Inch => "inch",
            GeneratedUnits::Mils => "mils",
        }
    }

    /// `GeneratedTableUnitsFromToken`.
    pub fn from_token(token: &str) -> Option<GeneratedUnits> {
        match token {
            "mm" => Some(GeneratedUnits::Mm),
            "inch" => Some(GeneratedUnits::Inch),
            "mils" => Some(GeneratedUnits::Mils),
            _ => None,
        }
    }
}

/// `GENERATED_TABLE_COLUMN`: a column as the chart carries it.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedColumn {
    /// A `DRILL_CHART_COLUMN_ID`: an index into [`DRILL_CHART_COLUMNS`]; `-1` for none.
    pub id: i32,
    pub heading: String,
    pub align: GeneratedAlign,
    /// Minimum width, 0 for autosize.
    pub width: i32,
    pub visible: bool,
}

impl Default for GeneratedColumn {
    fn default() -> Self {
        GeneratedColumn {
            id: 0,
            heading: String::new(),
            align: GeneratedAlign::Left,
            width: 0,
            visible: true,
        }
    }
}

/// `GENERATED_TABLE_COLUMN_DEF`: a column the schema can produce.
#[derive(Debug, Clone, Copy)]
pub struct ColumnDef {
    pub token: &'static str,
    pub heading: &'static str,
    pub align: GeneratedAlign,
    pub default_shown: bool,
}

const fn def(
    token: &'static str,
    heading: &'static str,
    align: GeneratedAlign,
    default_shown: bool,
) -> ColumnDef {
    ColumnDef {
        token,
        heading,
        align,
        default_shown,
    }
}

/// `DrillChartSchema`: the columns a drill chart can show, in the order of `DRILL_CHART_COLUMN_ID`.
pub const DRILL_CHART_COLUMNS: [ColumnDef; 13] = [
    def("symbol", "SYM", GeneratedAlign::Center, true),
    def("drill_diameter", "DRILL DIA", GeneratedAlign::Right, true),
    def("slot_size", "SLOT W x L", GeneratedAlign::Right, true),
    def("plating", "PLATED", GeneratedAlign::Center, true),
    def("operation_count", "OPS", GeneratedAlign::Right, true),
    def("site_count", "SITE COUNT", GeneratedAlign::Right, false),
    def("layer_span", "FROM / TO", GeneratedAlign::Center, true),
    def("operation", "OPERATION", GeneratedAlign::Left, false),
    def("protection", "PROTECTION", GeneratedAlign::Left, false),
    def(
        "backdrill_stub",
        "BACKDRILL STUB",
        GeneratedAlign::Right,
        false,
    ),
    def("aspect_ratio", "ASPECT RATIO", GeneratedAlign::Right, false),
    def("description", "DESCRIPTION", GeneratedAlign::Left, false),
    def("tolerance", "TOLERANCE", GeneratedAlign::Right, false),
];

/// `DrillChartSchema().DefaultUnits()`.
pub const DRILL_CHART_DEFAULT_UNITS: GeneratedUnits = GeneratedUnits::Mm;
/// `DrillChartSchema().DefaultPrecision()`.
pub const DRILL_CHART_DEFAULT_PRECISION: i32 = 3;

/// `GENERATED_TABLE_MAX_COLUMN_WIDTH`.
const MAX_COLUMN_WIDTH: i32 = 1000 * 1_000_000;
/// `GENERATED_TABLE_MAX_TOTAL_WIDTH`.
const MAX_TOTAL_WIDTH: i64 = 10 * 1000 * 1_000_000;

/// `GENERATED_TABLE_SCHEMA::FindToken`: the id of the column a file token names.
pub fn find_column_token(token: &str) -> Option<i32> {
    DRILL_CHART_COLUMNS
        .iter()
        .position(|d| d.token == token)
        .map(|i| i as i32)
}

/// `GENERATED_TABLE_SCHEMA::Find`.
pub fn find_column(id: i32) -> Option<&'static ColumnDef> {
    usize::try_from(id)
        .ok()
        .and_then(|i| DRILL_CHART_COLUMNS.get(i))
}

/// `GENERATED_TABLE_SCHEMA::Token`: the token of a known id, or the first column's.
pub fn column_token(id: i32) -> &'static str {
    find_column(id).map_or(DRILL_CHART_COLUMNS[0].token, |d| d.token)
}

/// `GENERATED_TABLE_SCHEMA::Defaults`: the columns a new chart shows.
pub fn default_columns() -> Vec<GeneratedColumn> {
    DRILL_CHART_COLUMNS
        .iter()
        .enumerate()
        .filter(|(_, d)| d.default_shown)
        .map(|(id, d)| GeneratedColumn {
            id: id as i32,
            heading: d.heading.to_string(),
            align: d.align,
            ..GeneratedColumn::default()
        })
        .collect()
}

/// `GENERATED_TABLE_SCHEMA::Validate`: drops a column the schema doesn't know and one that
/// repeats an id, clamps the widths, and says whether anything usable is left within the
/// total width allowed.
pub fn validate_columns(columns: &mut Vec<GeneratedColumn>) -> bool {
    let mut kept: Vec<GeneratedColumn> = Vec::new();
    let mut total: i64 = 0;
    for col in columns.iter() {
        if find_column(col.id).is_none() || kept.iter().any(|k| k.id == col.id) {
            continue;
        }
        let mut col = col.clone();
        col.width = col.width.clamp(0, MAX_COLUMN_WIDTH);
        total += i64::from(col.width);
        kept.push(col);
    }
    *columns = kept;
    !columns.is_empty() && total <= MAX_TOTAL_WIDTH
}

/// `DRILL_CHART_FILTER`: which holes a chart lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrillChartFilter {
    pub plated: bool,
    pub non_plated: bool,
    pub vias: bool,
    pub slots: bool,
    pub backdrills: bool,
    pub castellated: bool,
}

impl Default for DrillChartFilter {
    fn default() -> Self {
        DrillChartFilter {
            plated: true,
            non_plated: true,
            vias: true,
            slots: true,
            backdrills: true,
            castellated: true,
        }
    }
}

/// `FormatGeneratedTableLength`: a length in the table's units, at its precision, with the
/// unit after it.
pub fn format_generated_table_length(
    value_iu: i64,
    units: GeneratedUnits,
    precision: u8,
) -> String {
    let mm = value_iu as f64 / lf_geom::IU_PER_MM;
    let p = usize::from(precision);
    match units {
        GeneratedUnits::Inch => format!("{:.*}\u{2033}", p, mm / 25.4),
        GeneratedUnits::Mils => format!("{:.*} mil", p, mm / 25.4 * 1000.0),
        GeneratedUnits::Mm => format!("{:.*} mm", p, mm),
    }
}

/// `DRILL_CHART_COLUMN_ID`, by index into [`DRILL_CHART_COLUMNS`].
mod column_id {
    pub const SYMBOL: i32 = 0;
    pub const DRILL_DIAMETER: i32 = 1;
    pub const SLOT_SIZE: i32 = 2;
    pub const PLATING: i32 = 3;
    pub const OPERATION_COUNT: i32 = 4;
    pub const SITE_COUNT: i32 = 5;
    pub const LAYER_SPAN: i32 = 6;
    pub const OPERATION: i32 = 7;
    pub const PROTECTION: i32 = 8;
    pub const BACKDRILL_STUB: i32 = 9;
    pub const ASPECT_RATIO: i32 = 10;
    pub const DESCRIPTION: i32 = 11;
    pub const TOLERANCE: i32 = 12;
}

/// `NO_VALUE`.
const NO_VALUE: &str = "\u{2014}";

/// `DRILL_CHART_CONTENT`: a chart's rows, with the shape each row's mark is drawn with.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrillChartContent {
    pub content: GeneratedContent,
    /// Per row of `content`, `None` when the mark isn't a shape.
    pub row_shapes: Vec<Option<i32>>,
    pub symbol_column: i32,
}

/// `PCB_DRILL_CHART`: a table generated from the board's holes, written as `(drill_chart ...)`.
#[derive(Debug, Clone)]
pub struct DrillChart {
    /// The table it is: its identity, layer, geometry and cells.
    pub table: Table,
    pub units: GeneratedUnits,
    pub precision: i32,
    /// Every column, hidden ones too, in the order the file gives.
    pub columns: Vec<GeneratedColumn>,
    /// What each row reports, by row.
    pub row_keys: BTreeMap<i32, String>,
    pub filter: DrillChartFilter,
    pub show_totals: bool,
    /// The column that holds the symbols, `-1` for none.
    pub symbol_column: i32,
    /// The symbol each row shows, by row.
    pub row_shapes: BTreeMap<i32, i32>,
    /// `m_builtGeneration`, as whether the cells were built since the chart was read or made.
    /// Never written, and not compared.
    pub built: bool,
}

impl PartialEq for DrillChart {
    /// `PCB_DRILL_CHART::operator==`: everything but when the cells were built.
    fn eq(&self, other: &DrillChart) -> bool {
        self.table == other.table
            && self.units == other.units
            && self.precision == other.precision
            && self.columns == other.columns
            && self.row_keys == other.row_keys
            && self.filter == other.filter
            && self.show_totals == other.show_totals
            && self.symbol_column == other.symbol_column
            && self.row_shapes == other.row_shapes
    }
}

impl Default for DrillChart {
    /// `PCB_DRILL_CHART( parent )` with the default template, as the parser starts from it,
    /// except for the units and precision the parser resets to the schema's.
    fn default() -> Self {
        let line = 100_000;
        let table = Table {
            border_stroke: Stroke::new(line, LineStyle::Default),
            separators_stroke: Stroke::new(line, LineStyle::Default),
            ..Table::default()
        };
        DrillChart {
            table,
            units: DRILL_CHART_DEFAULT_UNITS,
            precision: DRILL_CHART_DEFAULT_PRECISION,
            columns: default_columns(),
            row_keys: BTreeMap::new(),
            filter: DrillChartFilter::default(),
            show_totals: true,
            symbol_column: -1,
            row_shapes: BTreeMap::new(),
            built: false,
        }
    }
}

/// What `PCB_GENERATED_TABLE::Flip` adds to the table's flip: the columns run the other way
/// round, hidden ones keeping their places in the reversed order; the symbol column follows
/// (`PCB_DRILL_CHART::onColumnsReversed`); and in each row that isn't a data row the cells'
/// text swaps ends, as a rebuild lays those rows out by position.
fn after_table_flip(
    table: &mut Table,
    columns: &mut [GeneratedColumn],
    symbol_column: &mut i32,
    row_keys: &BTreeMap<i32, String>,
    show_totals: bool,
) {
    columns.reverse();
    if *symbol_column >= 0 {
        let shown = columns.iter().filter(|c| c.visible).count() as i32;
        *symbol_column = shown - 1 - *symbol_column;
    }
    let cols = table.col_count;
    for row in 1..table.row_count() {
        if is_data_row(table, row_keys, i32::from(show_totals), row) {
            continue;
        }
        for col in 0..cols / 2 {
            let left = table.cell(row, col).map(|c| c.text_box.text.text.clone());
            let right = table
                .cell(row, cols - 1 - col)
                .map(|c| c.text_box.text.text.clone());
            if let (Some(left), Some(right)) = (left, right) {
                if let Some(c) = table.cell_mut(row, col) {
                    c.text_box.text.text = right;
                    c.text_box.text.render_cache = None;
                }
                if let Some(c) = table.cell_mut(row, cols - 1 - col) {
                    c.text_box.text.text = left;
                    c.text_box.text.render_cache = None;
                }
            }
        }
    }
}

impl DrillChart {
    /// `PCB_GENERATED_TABLE::Flip` for a chart on the board: the table flips
    /// ([`Table::flip`]), then the columns and the symbol column follow, and the rows that
    /// aren't data rows swap their text end for end.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        self.table.flip(centre, direction, flip_layer, layer_type);
        after_table_flip(
            &mut self.table,
            &mut self.columns,
            &mut self.symbol_column,
            &self.row_keys,
            self.show_totals,
        );
    }

    /// `PCB_TABLE::Mirror` for a chart on the board: as a plain table's, with the chart's own
    /// flip.
    pub fn mirror(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        let (columns, symbol_column) = (&mut self.columns, &mut self.symbol_column);
        let (row_keys, show_totals) = (&self.row_keys, self.show_totals);
        self.table.mirror_with(centre, direction, &mut |t, c, d| {
            t.flip(c, d, flip_layer, layer_type);
            after_table_flip(t, columns, symbol_column, row_keys, show_totals);
        });
    }

    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }

    /// `m_columns`: the columns the table shows, in order.
    pub fn shown_columns(&self) -> Vec<GeneratedColumn> {
        self.columns.iter().filter(|c| c.visible).cloned().collect()
    }

    /// The row `selectGeneratedTableRow` selects on a double click at `p`: the cell under it
    /// (`PCB_TABLECELL::HitTest` with no accuracy, its box) and every cell of its row, as
    /// `(row, col)`, when that row is a data row. The heading and trailer rows are configured
    /// from the table's own dialog, so a click there selects nothing here.
    pub fn row_cells_at(&self, p: Vector2I) -> Option<Vec<(i32, i32)>> {
        let cols = self.table.col_count.max(1);
        let clicked = self.table.cells.iter().position(|cell| {
            cell.text_box
                .bounding_box(None)
                .is_some_and(|[x0, y0, x1, y1]| x0 <= p.x && p.x <= x1 && y0 <= p.y && p.y <= y1)
        })? as i32;
        let row = clicked / cols;
        if !self.is_data_row(row) {
            return None;
        }
        Some((0..self.table.col_count).map(|col| (row, col)).collect())
    }

    /// `PCB_DRILL_CHART::IsDataRow`: a row that reports a drill group. A chart without row keys
    /// is laid out as a rebuild lays it out, the totals last when it shows them.
    pub fn is_data_row(&self, row: i32) -> bool {
        is_data_row(
            &self.table,
            &self.row_keys,
            i32::from(self.show_totals),
            row,
        )
    }

    /// `buildGroups`: the board's holes as chart rows, grouped the way `profile` says.
    fn build_groups(&self, board: &Board, profile: &DrillSymbolProfile) -> Vec<DrillChartGroup> {
        // Every span on the board. What shares a row is the profile's grouping to decide.
        build_drill_chart(profile, board, &enumerate_drill_spans(board), &self.filter).0
    }

    /// `PCB_DRILL_CHART::generate`: the rows the chart reports. With a `pending` profile, the
    /// groups are grouped by it and new groups' symbols are assigned into it; without, the
    /// symbols are the board's, resolved without changing it.
    pub fn generate(
        &self,
        board: &Board,
        pending: Option<&mut DrillSymbolProfile>,
    ) -> DrillChartContent {
        let groups = match pending {
            Some(profile) => {
                let mut groups = self.build_groups(board, profile);
                // The refresh's copy, so a batch rebuild accumulates instead of keeping only
                // the last chart's.
                assign_drill_symbols(&mut groups, profile);
                groups
            }
            None => {
                let mut groups =
                    self.build_groups(board, &board.design_settings.drill_symbol_profile);
                // Whole board, not this chart's filtered subset, or a filtered chart prints a
                // different symbol from the map for the same hole.
                let resolved = resolve_drill_symbols(board);
                for group in &mut groups {
                    if let Some(symbol) = resolved.get(&group.symbol_key) {
                        group.symbol = symbol.clone();
                    }
                }
                groups
            }
        };

        let columns = self.shown_columns();
        let units = self.units;
        let precision = u8::try_from(self.precision.clamp(0, 6)).unwrap_or(0);
        let length = |v: i32| format_generated_table_length(i64::from(v), units, precision);
        let mut out = DrillChartContent {
            symbol_column: -1,
            ..DrillChartContent::default()
        };
        for (col, column) in columns.iter().enumerate() {
            if column.id == column_id::SYMBOL {
                out.symbol_column = col as i32;
            }
        }
        let stackup = board.stackup_or_default();
        for group in &groups {
            out.row_shapes.push(
                (group.symbol.mark_mode == DrillMarkMode::Shape)
                    .then_some(group.symbol.shape_index),
            );
            let mut row = GeneratedRow {
                key: group.key.clone(),
                cells: Vec::with_capacity(columns.len()),
            };
            for column in &columns {
                let text = match column.id {
                    column_id::SYMBOL => match group.symbol.mark_mode {
                        DrillMarkMode::Letter => group.symbol.letter.clone(),
                        DrillMarkMode::SizeText => length(group.diameter),
                        // The shape itself is drawn by the painter. The cell carries no text.
                        DrillMarkMode::Shape => String::new(),
                    },
                    column_id::DRILL_DIAMETER => length(group.diameter),
                    column_id::SLOT_SIZE => {
                        if group.is_slot {
                            format!("{} x {}", length(group.size_xy.x), length(group.size_xy.y))
                        } else {
                            NO_VALUE.to_string()
                        }
                    }
                    column_id::PLATING => if group.not_plated { "No" } else { "Yes" }.to_string(),
                    column_id::OPERATION_COUNT => group.operation_count.to_string(),
                    column_id::SITE_COUNT => group.site_count.to_string(),
                    // The board's own layer names, so a chart matches the stackup the
                    // fabricator was given.
                    column_id::LAYER_SPAN => format!(
                        "{} / {}",
                        board.layers.layer_name(group.top_layer),
                        board.layers.layer_name(group.bottom_layer)
                    ),
                    column_id::OPERATION => if group.kind != DrillOpKind::PrimaryDrill {
                        "Backdrill"
                    } else if group.is_slot {
                        "Slot"
                    } else {
                        "Drill"
                    }
                    .to_string(),
                    column_id::PROTECTION => protection_text(group),
                    column_id::BACKDRILL_STUB => {
                        group.stub_length.map_or(NO_VALUE.to_string(), length)
                    }
                    column_id::ASPECT_RATIO => {
                        // Depth over diameter, the number a fabricator judges plating by.
                        let depth = stackup.layer_distance(group.top_layer, group.bottom_layer);
                        if depth > 0 && group.diameter > 0 {
                            format!("{:.1}:1", f64::from(depth) / f64::from(group.diameter))
                        } else {
                            NO_VALUE.to_string()
                        }
                    }
                    column_id::DESCRIPTION => group.symbol.description.clone(),
                    column_id::TOLERANCE => tolerance_text(group, units, precision),
                    _ => String::new(),
                };
                row.cells.push(text);
            }
            out.content.rows.push(row);
        }

        if self.show_totals {
            let operations: i32 = groups.iter().map(|g| g.operation_count).sum();
            // Sites are counted over distinct coordinates, not summed per group. A backdrilled
            // via contributes several operations at one location and is still one site.
            let sites: BTreeSet<(i32, i32)> = groups
                .iter()
                .flat_map(|g| g.sites.iter().map(|s| (s.x, s.y)))
                .collect();
            out.content
                .trailer
                .push(vec![format!("{operations} OPS / {} SITES", sites.len())]);
        }
        out
    }

    /// `IsStale`: whether a refresh has to rebuild the cells.
    pub fn is_stale(&self, board: &Board) -> bool {
        if !self.built {
            return true;
        }
        let content = self.generate(board, None);
        // A shape mark has no text, so a row whose mark changes shape only shows it here.
        is_stale(
            &self.table,
            &self.row_keys,
            &self.shown_columns(),
            &content.content,
        ) || self.symbol_column != content.symbol_column
            || self.row_shapes != Self::shapes_by_row(&content)
    }

    /// `onRebuilt`'s row shapes: each data row's shape, by table row.
    fn shapes_by_row(content: &DrillChartContent) -> BTreeMap<i32, i32> {
        content
            .row_shapes
            .iter()
            .enumerate()
            .filter_map(|(ii, shape)| shape.map(|s| (1 + ii as i32, s)))
            .collect()
    }

    /// `RebuildCells( aBoard )`: the cells regenerated from the board, the symbols resolved
    /// without changing the board's profile. Cells are reused rather than made again, so their
    /// UUIDs and formatting stay with the rows that report the same thing.
    pub fn rebuild_cells(&mut self, board: &Board) {
        let content = self.generate(board, None);
        self.lay_out(board, content);
    }

    /// `RebuildCells( aBoard, &aRefresh )`: as [`DrillChart::rebuild_cells`], with new symbols
    /// assigned into the refresh's profile for the caller to commit.
    pub fn rebuild_cells_with(&mut self, board: &Board, refresh: &mut GeneratedTableRefresh) {
        let content = self.generate(board, Some(refresh.drill_profile(board)));
        self.lay_out(board, content);
    }

    /// The rest of `RebuildCells` and `onRebuilt`.
    fn lay_out(&mut self, board: &Board, content: DrillChartContent) {
        let variables = BTreeMap::new();
        let env = TextEnv {
            board,
            variables: &variables,
        };
        let columns = self.shown_columns();
        let mirrored = is_back_layer(self.table.layer);
        GeneratedLayout {
            table: &mut self.table,
            row_keys: &mut self.row_keys,
            columns: &columns,
            positional_trailers: i32::from(self.show_totals),
        }
        .rebuild(&env, &content.content, mirrored);

        // `onRebuilt`.
        self.row_shapes = Self::shapes_by_row(&content);
        self.symbol_column = content.symbol_column;
        self.built = true;
    }
}

/// `toleranceText`.
fn tolerance_text(group: &DrillChartGroup, units: GeneratedUnits, precision: u8) -> String {
    // A row that merges classes can't quote one value unless the board states the same for
    // each.
    if group.tolerance_varies {
        return "VARIES".to_string();
    }
    let Some(tol) = group.tolerance else {
        return "UNSPECIFIED".to_string();
    };
    let length = |v: i32| format_generated_table_length(i64::from(v), units, precision);
    if tol.plus == tol.minus {
        return format!("\u{00B1}{}", length(tol.plus));
    }
    format!("+{} / -{}", length(tol.plus), length(tol.minus))
}

/// `protectionText`.
fn protection_text(group: &DrillChartGroup) -> String {
    let mut parts = Vec::new();
    if group.filled {
        parts.push("filled");
    }
    if group.capped {
        parts.push("capped");
    }
    if group.top_plugged || group.bottom_plugged {
        parts.push("plugged");
    }
    if group.top_covered || group.bottom_covered {
        parts.push("covered");
    }
    if group.top_tented || group.bottom_tented {
        parts.push("tented");
    }
    if parts.is_empty() {
        NO_VALUE.to_string()
    } else {
        parts.join(",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_columns_are_the_shown_ones_in_order() {
        let tokens: Vec<_> = default_columns()
            .iter()
            .map(|c| column_token(c.id))
            .collect();
        assert_eq!(
            tokens,
            [
                "symbol",
                "drill_diameter",
                "slot_size",
                "plating",
                "operation_count",
                "layer_span"
            ]
        );
    }

    #[test]
    fn validation_drops_unknown_and_repeated_columns_and_clamps_widths() {
        let col = |id, width| GeneratedColumn {
            id,
            width,
            ..GeneratedColumn::default()
        };
        let mut cols = vec![
            col(1, 5),
            col(-1, 5),
            col(1, 7),
            col(2, i32::MAX),
            col(99, 1),
        ];
        assert!(validate_columns(&mut cols));
        assert_eq!(cols.len(), 2);
        assert_eq!(cols[0].width, 5);
        assert_eq!(cols[1].width, MAX_COLUMN_WIDTH);
        assert!(!validate_columns(&mut vec![col(-1, 0)]));
    }

    #[test]
    fn tokens_round_trip() {
        for u in [
            GeneratedUnits::Mm,
            GeneratedUnits::Inch,
            GeneratedUnits::Mils,
        ] {
            assert_eq!(GeneratedUnits::from_token(u.token()), Some(u));
        }
        for a in [
            GeneratedAlign::Left,
            GeneratedAlign::Center,
            GeneratedAlign::Right,
        ] {
            assert_eq!(GeneratedAlign::from_token(a.token()), Some(a));
        }
        assert_eq!(find_column_token("layer_span"), Some(6));
    }
}
