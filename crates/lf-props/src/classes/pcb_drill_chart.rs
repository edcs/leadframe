// Ported from KiCad: pcbnew/pcb_drill_chart.cpp (PCB_DRILL_CHART_DESC, SetShowTotals), pcbnew/pcb_drill_chart.h (SetIncludePlated, SetIncludeNonPlated, SetIncludeVias, SetIncludeSlots, SetIncludeBackdrills, SetIncludeCastellated), pcbnew/pcb_generated_table.cpp (PCB_GENERATED_TABLE_DESC, GetRowHeightProp, GetFontNameProp, GetFontSizeProp, dataRows, firstCell), pcbnew/pcb_generated_table.h (SetUnits, GetUnits, SetPrecision, GetPrecision) @ 97647cd
// Deliberate differences: KiCad leaves a changed chart to the commit, which rebuilds a generated table whose settings changed; here the setters of `Show Totals`, the `Include Holes` flags, `Units` and `Decimal Places` rebuild the cells at once when the setting changed, as the commit's `RefreshGeneratedTables` would (`RebuildCells` with a `GENERATED_TABLE_REFRESH`). A change that would give a hole class a new drill symbol is refused until board-wide tools come: the symbol goes into the board's drill symbol profile, which is board state, not an item a property can change. `Row Height`, `Font Name` and `Font Size` are read as KiCad reads them (the first data row's height, the first cell's font) and a change is refused until board-wide tools come: setting them lays every cell out again. A chart that differs between cells shows the first one's value, where KiCad's panel shows it as mixed. `Layer` offers the documentation layers only and refuses any other: KiCad's panel takes every layer, but its reader refuses a drill chart that isn't on a documentation layer, so the board would no longer load.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_DRILL_CHART`'s and `PCB_GENERATED_TABLE`'s properties, and the drill chart table.

use lf_board::{
    Board, BoardItem, DrillChart, GeneratedTableRefresh, GeneratedUnits, ItemId, PcbLayerId,
    is_documentation_layer,
};

use crate::classes::{board_item, pcb_table};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, as_number, as_text, choice, choice_name, length};

const CHART: &str = "PCB_DRILL_CHART";
const GENERATED: &str = "PCB_GENERATED_TABLE";
const CHART_GROUP: &str = "Drill Chart Properties";
const INCLUDE_GROUP: &str = "Include Holes";
const GENERATOR_GROUP: &str = "Table Generator";
const TABLE_GROUP: &str = "Table Properties";
const FONT_GROUP: &str = "Font";
/// Who brings a change to a generated table's row height and font, and a change that needs a
/// new drill symbol.
pub const LAYOUT_OWNER: &str = "board-wide tools";

/// `ENUM_MAP<GENERATED_TABLE_UNITS>`.
pub const UNITS: &[&str] = &["Millimeters", "Mils", "Inches"];
const UNIT_VALUES: &[GeneratedUnits] = &[
    GeneratedUnits::Mm,
    GeneratedUnits::Mils,
    GeneratedUnits::Inch,
];
/// `GENERATED_TABLE_MAX_PRECISION`.
const MAX_PRECISION: i32 = 6;

fn read(item: &BoardItem, f: impl FnOnce(&DrillChart) -> PropValue) -> PropValue {
    match item {
        BoardItem::DrillChart(c) => f(c),
        _ => PropValue::Unset,
    }
}

/// Changes the chart's settings, then, when they changed, rebuilds its cells as the commit's
/// refresh does (`RebuildCells( aBoard, &aRefresh )`). A rebuild that gives a hole class a
/// new symbol changes the board's symbol profile, which isn't an item, so it is refused.
fn rebuilt(
    board: &Board,
    item: &mut BoardItem,
    f: impl FnOnce(&mut DrillChart),
) -> Result<(), PropError> {
    match item {
        BoardItem::DrillChart(c) => {
            let before = c.clone();
            f(c);
            if **c != *before {
                let mut refresh = GeneratedTableRefresh::default();
                c.rebuild_cells_with(board, &mut refresh);
                let now = &board.design_settings.drill_symbol_profile;
                let after = refresh.drill_profile(board);
                if after != now {
                    // Every class the board charts keeping its mark means the rebuild only
                    // added classes; otherwise it moved the marks of ones already charted.
                    let kept = now
                        .assignments
                        .iter()
                        .all(|(key, mark)| after.assignments.get(key) == Some(mark));
                    return Err(PropError::Unsupported(if kept {
                        format!(
                            "this gives a hole class a new drill symbol, which changes the \
                             board's drill symbol profile; that waits for {LAYOUT_OWNER}"
                        )
                    } else {
                        format!(
                            "this changes the drill symbols of hole classes already charted, \
                             which changes the board's drill symbol profile; that waits for \
                             {LAYOUT_OWNER}"
                        )
                    }));
                }
            }
            Ok(())
        }
        _ => Err(board_item::unported(item)),
    }
}

macro_rules! filter {
    ($get:ident, $set:ident, $desc:ident, $field:ident) => {
        fn $get(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            read(item, |c| PropValue::Bool(c.filter.$field))
        }
        fn $set(
            board: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let on = as_bool(&$desc, &v)?;
            rebuilt(board, item, |c| c.filter.$field = on)
        }
    };
}

filter!(get_plated, set_plated, PLATED, plated);
filter!(get_non_plated, set_non_plated, NON_PLATED, non_plated);
filter!(get_vias, set_vias, VIAS, vias);
filter!(get_slots, set_slots, SLOTS, slots);
filter!(get_backdrills, set_backdrills, BACKDRILLS, backdrills);
filter!(get_castellated, set_castellated, CASTELLATED, castellated);

fn get_show_totals(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |c| PropValue::Bool(c.show_totals))
}

fn set_show_totals(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&SHOW_TOTALS, &v)?;
    rebuilt(board, item, |c| c.show_totals = on)
}

fn get_units(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |c| choice_name(UNITS, UNIT_VALUES, &c.units))
}

fn set_units(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let units = choice(&UNITS_PROP, UNIT_VALUES, &v)?;
    rebuilt(board, item, |c| c.units = units)
}

fn get_precision(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |c| PropValue::Number(f64::from(c.precision)))
}

/// `SetPrecision`: clamped to 0 to `GENERATED_TABLE_MAX_PRECISION`.
fn set_precision(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let n = as_number(&DECIMAL_PLACES, &v)?;
    if n.fract() != 0.0 || !n.is_finite() {
        return Err(PropError::BadValue(
            "Decimal Places takes an integer".into(),
        ));
    }
    let precision = n.clamp(0.0, f64::from(MAX_PRECISION)) as i32;
    rebuilt(board, item, |c| c.precision = precision)
}

/// `dataRows().front()`.
fn first_data_row(c: &DrillChart) -> Option<i32> {
    (1..c.table.row_count()).find(|row| c.is_data_row(*row))
}

/// `GetRowHeightProp`.
fn get_row_height(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |c| {
        length(
            first_data_row(c).map_or(0, |row| c.table.row_heights.get(&row).copied().unwrap_or(0)),
        )
    })
}

/// `GetFontNameProp`: the first cell's, `KiCad Font` for the stroke font.
fn get_font_name(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |c| {
        PropValue::Text(c.table.cells.first().map_or_else(String::new, |cell| {
            let name = &cell.text_box.text.attributes.font_name;
            if name.is_empty() {
                "KiCad Font".to_string()
            } else {
                name.clone()
            }
        }))
    })
}

/// `GetFontSizeProp`: the first cell's text height.
fn get_font_size(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |c| {
        length(
            c.table
                .cells
                .first()
                .map_or(0, |cell| cell.text_box.text.attributes.size.y),
        )
    })
}

fn refuse_layout(
    _: &Board,
    _: &ItemId,
    _: &mut BoardItem,
    _: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    Err(PropError::Unsupported(format!(
        "laying a generated table's cells out again waits for {LAYOUT_OWNER}"
    )))
}

pub static SHOW_TOTALS: PropertyDesc = PropertyDesc::new(
    "Show Totals",
    CHART_GROUP,
    CHART,
    PropType::Bool,
    get_show_totals,
)
.with_set(set_show_totals);
pub static PLATED: PropertyDesc = PropertyDesc::new(
    "Plated Holes",
    INCLUDE_GROUP,
    CHART,
    PropType::Bool,
    get_plated,
)
.with_set(set_plated);
/// `BOARD_ITEM`'s `SetLayer`, refusing a layer a drill chart can't be read back on.
fn set_layer_prop(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let name = as_text(&LAYER, &v)?;
    if PcbLayerId::from_name(name).is_some_and(|l| !is_documentation_layer(l)) {
        return Err(PropError::BadValue(format!(
            "a drill chart goes on a documentation layer, not {name}"
        )));
    }
    board_item::set_layer_prop(board, id, item, v, frame)
}

/// Replaces `BOARD_ITEM`'s `Layer`, with the documentation layers for its choices.
pub static LAYER: PropertyDesc = PropertyDesc::new(
    "Layer",
    board_item::BASIC,
    board_item::CLASS,
    PropType::Layer,
    board_item::get_layer,
)
.with_set(set_layer_prop)
.with_documentation_layers();
pub static NON_PLATED: PropertyDesc = PropertyDesc::new(
    "Non-plated Holes",
    INCLUDE_GROUP,
    CHART,
    PropType::Bool,
    get_non_plated,
)
.with_set(set_non_plated);
pub static VIAS: PropertyDesc =
    PropertyDesc::new("Vias", INCLUDE_GROUP, CHART, PropType::Bool, get_vias).with_set(set_vias);
pub static SLOTS: PropertyDesc =
    PropertyDesc::new("Slots", INCLUDE_GROUP, CHART, PropType::Bool, get_slots).with_set(set_slots);
pub static BACKDRILLS: PropertyDesc = PropertyDesc::new(
    "Backdrills",
    INCLUDE_GROUP,
    CHART,
    PropType::Bool,
    get_backdrills,
)
.with_set(set_backdrills);
pub static CASTELLATED: PropertyDesc = PropertyDesc::new(
    "Castellated",
    INCLUDE_GROUP,
    CHART,
    PropType::Bool,
    get_castellated,
)
.with_set(set_castellated);

pub static UNITS_PROP: PropertyDesc = PropertyDesc::new(
    "Units",
    GENERATOR_GROUP,
    GENERATED,
    PropType::Choice,
    get_units,
)
.with_set(set_units)
.with_choices(UNITS);
pub static DECIMAL_PLACES: PropertyDesc = PropertyDesc::new(
    "Decimal Places",
    GENERATOR_GROUP,
    GENERATED,
    PropType::Int,
    get_precision,
)
.with_set(set_precision);
/// Registered again so it sits beside `Column Separators`; `PCB_TABLE`'s is masked.
pub static ROW_SEPARATORS: PropertyDesc = PropertyDesc {
    group: TABLE_GROUP,
    class: GENERATED,
    ..pcb_table::ROW_SEPARATORS
};
/// `PCB_TABLE::StrokeColumns`, which a plain table calls `Cell Separators`.
pub static COLUMN_SEPARATORS: PropertyDesc = PropertyDesc {
    name: "Column Separators",
    group: TABLE_GROUP,
    class: GENERATED,
    ..pcb_table::CELL_SEPARATORS
};
pub static ROW_HEIGHT: PropertyDesc = PropertyDesc::new(
    "Row Height",
    TABLE_GROUP,
    GENERATED,
    PropType::Length,
    get_row_height,
)
.with_set(refuse_layout);
pub static FONT_NAME: PropertyDesc = PropertyDesc::new(
    "Font Name",
    FONT_GROUP,
    GENERATED,
    PropType::Text,
    get_font_name,
)
.with_set(refuse_layout);
pub static FONT_SIZE: PropertyDesc = PropertyDesc::new(
    "Font Size",
    FONT_GROUP,
    GENERATED,
    PropType::Length,
    get_font_size,
)
.with_set(refuse_layout);

/// The properties `PCB_GENERATED_TABLE_DESC` and `PCB_DRILL_CHART_DESC` register, in their
/// order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &UNITS_PROP,
    &DECIMAL_PLACES,
    &ROW_SEPARATORS,
    &COLUMN_SEPARATORS,
    &ROW_HEIGHT,
    &FONT_NAME,
    &FONT_SIZE,
    &SHOW_TOTALS,
    &PLATED,
    &NON_PLATED,
    &VIAS,
    &SLOTS,
    &BACKDRILLS,
    &CASTELLATED,
];

/// A drill chart's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &LAYER,
    &board_item::LOCKED,
    &pcb_table::START_X,
    &pcb_table::START_Y,
    &SHOW_TOTALS,
    &PLATED,
    &NON_PLATED,
    &VIAS,
    &SLOTS,
    &BACKDRILLS,
    &CASTELLATED,
    &UNITS_PROP,
    &DECIMAL_PLACES,
    &pcb_table::EXTERNAL_BORDER,
    &pcb_table::HEADER_BORDER,
    &pcb_table::BORDER_WIDTH,
    &pcb_table::BORDER_STYLE,
    &pcb_table::SEPARATORS_WIDTH,
    &pcb_table::SEPARATORS_STYLE,
    &ROW_SEPARATORS,
    &COLUMN_SEPARATORS,
    &ROW_HEIGHT,
    &FONT_NAME,
    &FONT_SIZE,
];
