// Ported from KiCad: pcbnew/pcb_drill_chart.h, pcbnew/pcb_generated_table.h (PCB_GENERATED_TABLE), pcbnew/board_tables/generated_table_schema.cpp (GENERATED_TABLE_SCHEMA, Validate, tokens), pcbnew/drill/drill_chart_template.cpp (DrillChartSchema, DRILL_CHART_FILTER) @ 2608f6001b
// Deliberate differences: a drill chart keeps what its file holds: the columns, the filter, the row keys and shapes, and the cells as written. KiCad builds the cells again from the board's holes whenever it saves (`RefreshGeneratedTables`), and the drill enumeration, the symbol assignment and the layout that needs are not ported, so a chart whose cells have gone stale is written back as it was read. Hidden columns stay in the one column list with their flag, where KiCad keeps them apart with the position they came from.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use crate::pcb_table::Table;
use crate::stroke_params::{LineStyle, Stroke};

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
pub const DRILL_CHART_COLUMNS: [ColumnDef; 12] = [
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

/// `PCB_DRILL_CHART`: a table generated from the board's holes, written as `(drill_chart ...)`.
#[derive(Debug, Clone, PartialEq)]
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
        }
    }
}

impl DrillChart {
    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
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
