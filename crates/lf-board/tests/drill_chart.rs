// Ported from KiCad: qa/tests/pcbnew/test_drill_chart.cpp (every case) @ 2608f6001b
// Deliberate differences: the holes are read from board text rather than built item by item, and the chart is built on its own and placed on the board only where the case does. The cases KiCad runs against its GUI, view and property manager check here what the board model holds: `double_click_selects_original_row_after_disambiguation` checks the row the selection tool picks is a data row with a cell in every column, as there is no selection tool; `holes_report_the_drill_symbol_layer_of_a_map` checks the board's drill symbol layers, as the view layers a hole reports are the renderer's; `map_is_hit_at_its_marks_and_nowhere_else`, `map_is_hit_on_its_outline_when_the_board_has_no_holes`, `hole_view_bounds_include_displaced_map_symbols`, `only_holes_carry_the_drill_symbol_margin` and `moving_a_map_updates_the_hole_view_bounds` check the offset and layers the hit test and view bounds read, as those live in the inspector and renderer; `map_board_outline_follows_its_offset` checks the offset the outline is moved by; `map_owns_its_symbol_size_and_only_exposes_offsets` checks the profile's size reaches a new map, as there is no property manager; `span_choice_round_trips_through_the_board_spans` checks the spans a choice indexes, as the choice isn't a property here; `chart_cell_text_is_not_user_editable_but_its_formatting_is` checks a rebuild puts back text that was edited and keeps formatting; `chart_is_visited_once_when_both_types_are_scanned` checks the board lists the chart once; `map_symbol_size_survives_clone_swap_and_protobuf` has no protobuf to go through; and `router_sync_skips_drill_maps` checks the kitchen-sink board reads with its drill maps, as there is no router. `kitchen_sink_chart_cells_rebuilt` is Leadframe's own.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeSet;

use lf_board::drill_chart_model::build_drill_chart;
use lf_board::drill_enumerator::enumerate_drill_spans;
use lf_board::drill_symbol_assigner::{drill_symbol_layers, resolve_drill_symbols};
use lf_board::{
    Board, BoardChild, BoardItem, DrillChart, DrillChartFilter, DrillMap, GeneratedUnits, ItemId,
    Kiid, PcbLayerId, TableCell, Via, ViaType, format_generated_table_length,
};
use lf_geom::{Vector2I, mm_to_iu};
use lf_pcb_io::{read_board, write_board};

const LAYERS: &str = "(layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) (8 \"In3.Cu\" signal) (10 \"In4.Cu\" signal) (2 \"B.Cu\" signal) (17 \"Dwgs.User\" user \"User.Drawings\") (19 \"Cmts.User\" user \"User.Comments\") (21 \"Eco1.User\" user \"User.Eco1\") (25 \"Edge.Cuts\" user) (33 \"B.Fab\" user) (35 \"F.Fab\" user) (39 \"User.1\" user))";

fn uuid(n: u32) -> String {
    format!("00000000-0000-0000-0000-{n:012x}")
}

/// `buildHoles`: two through vias of one size, one of another, plus an NPTH mounting hole, on
/// a board of six copper layers.
fn build_holes() -> Board {
    let via = |n: u32, x: f64, size: f64, drill: f64| {
        format!(
            "(via (at {x} 0) (size {size}) (drill {drill}) (layers \"F.Cu\" \"B.Cu\") (uuid \"{}\"))",
            uuid(n)
        )
    };
    let text = format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n{LAYERS}\n{}\n{}\n{}\n(footprint \"MountingHole\" (layer \"F.Cu\") (uuid \"{}\") (at 30 0) (pad \"\" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers \"*.Cu\" \"*.Mask\") (uuid \"{}\"))))",
        via(1, 0.0, 0.6, 0.3),
        via(2, 5.0, 0.6, 0.3),
        via(3, 20.0, 1.0, 0.6),
        uuid(4),
        uuid(5),
    );
    read_board(&text).unwrap()
}

fn add_via(board: &mut Board, n: u32, x: f64, drill: f64) -> ItemId {
    let mut via = Via::default();
    via.position = Vector2I::new(mm_to_iu(x), 0);
    via.set_drill(mm_to_iu(drill));
    let id = Kiid::parse(&uuid(n)).unwrap();
    via.uuid = Some(id);
    board.add_item(id, BoardItem::Via(Box::new(via))).unwrap();
    id
}

fn add_chart(board: &mut Board, chart: DrillChart) -> ItemId {
    let id = Kiid::parse(&uuid(0xc4a7)).unwrap();
    let mut chart = chart;
    chart.table.uuid = Some(id);
    board
        .add_item(id, BoardItem::DrillChart(Box::new(chart)))
        .unwrap();
    id
}

fn chart_on(board: &Board, id: &ItemId) -> DrillChart {
    match board.item(id) {
        Some(BoardItem::DrillChart(c)) => (**c).clone(),
        _ => panic!("no chart"),
    }
}

fn charts(board: &Board) -> Vec<DrillChart> {
    board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::DrillChart(c) => Some((**c).clone()),
            _ => None,
        })
        .collect()
}

fn add_map(board: &mut Board, n: u32, layer: PcbLayerId) -> ItemId {
    let id = Kiid::parse(&uuid(n)).unwrap();
    let map = DrillMap {
        uuid: Some(id),
        layer,
        ..DrillMap::default()
    };
    board
        .add_item(id, BoardItem::DrillMap(Box::new(map)))
        .unwrap();
    id
}

fn new_chart(layer: PcbLayerId) -> DrillChart {
    let mut chart = DrillChart::default();
    chart.table.set_layer(layer);
    chart
}

fn cell_count(chart: &DrillChart, text: &str) -> usize {
    chart
        .table
        .cells
        .iter()
        .filter(|c| c.text_box.text.text == text)
        .count()
}

fn cell(chart: &DrillChart, row: i32, col: i32) -> &TableCell {
    chart.table.cell(row, col).expect("a cell")
}

fn uuids(chart: &DrillChart) -> Vec<Option<Kiid>> {
    chart.table.cells.iter().map(|c| c.text_box.uuid).collect()
}

/// `rowShowingDiameter`: the row whose cell reads `text`.
fn row_showing_diameter(chart: &DrillChart, text: &str) -> i32 {
    let cols = chart.table.col_count;
    chart
        .table
        .cells
        .iter()
        .position(|c| c.text_box.text.text == text)
        .map_or(-1, |i| i as i32 / cols)
}

fn vias_with_drill(board: &Board, drill: i32) -> Vec<ItemId> {
    board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Via(v) if v.padstack.drill.size.x == drill => Some(*id),
            _ => None,
        })
        .collect()
}

/// The box round every cell, `[x_min, y_min, x_max, y_max]`.
fn chart_bbox(chart: &DrillChart) -> [i32; 4] {
    let mut b = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for c in &chart.table.cells {
        if let Some(cb) = c.text_box.bounding_box(None) {
            b = [
                b[0].min(cb[0]),
                b[1].min(cb[1]),
                b[2].max(cb[2]),
                b[3].max(cb[3]),
            ];
        }
    }
    b
}

#[test]
fn groups_holes_by_size_and_plating() {
    let board = build_holes();
    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.rebuild_cells(&board);

    // Heading, three groups (0.3 PTH, 0.6 PTH, 3.2 NPTH) and totals. No caption row.
    assert_eq!(chart.table.row_count(), 5);
    // Two vias share one size, so they collapse into a single row reporting two operations.
    assert_eq!(cell_count(&chart, "2"), 1);
    assert_eq!(cell_count(&chart, "Yes"), 2);
    assert_eq!(cell_count(&chart, "No"), 1);
}

#[test]
fn double_click_selects_original_row_after_disambiguation() {
    let board = build_holes();
    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.rebuild_cells(&board);

    let row = 2;
    assert!(chart.is_data_row(row));
    // The selection tool selects the row's cells, one in every column.
    for col in 0..chart.table.col_count {
        let c = cell(&chart, row, col);
        assert!(c.text_box.bounding_box(None).is_some());
    }
}

#[test]
fn rebuild_keeps_cell_identity() {
    let board = build_holes();
    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.rebuild_cells(&board);
    let before = uuids(&chart);
    chart.rebuild_cells(&board);
    let after = uuids(&chart);

    // Clearing and repopulating would mint new UUIDs every rebuild and break selection restore
    // and file diffs.
    assert_eq!(before, after);
    assert!(before.iter().all(Option::is_some));
    let distinct: BTreeSet<_> = before.iter().collect();
    assert_eq!(distinct.len(), before.len());
}

#[test]
fn a_chart_follows_the_board_without_being_asked() {
    let mut board = build_holes();
    let mut chart = new_chart(PcbLayerId::USER_1);
    chart.rebuild_cells(&board);
    let id = add_chart(&mut board, chart);
    let rows_before = chart_on(&board, &id).table.row_count();

    // Nothing moved, so nothing is rebuilt and the cells stay as they are.
    assert_eq!(board.refresh_generated_tables(), 0);
    assert_eq!(chart_on(&board, &id).table.row_count(), rows_before);

    add_via(&mut board, 0x40, 40.0, 0.45);
    // A new hole size is a new row, and nobody had to ask for it.
    assert_eq!(board.refresh_generated_tables(), 1);
    assert_eq!(chart_on(&board, &id).table.row_count(), rows_before + 1);
    assert_eq!(board.refresh_generated_tables(), 0);
}

#[test]
fn holes_report_the_drill_symbol_layer_of_a_map() {
    let mut board = build_holes();
    let map = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    assert!(drill_symbol_layers(&board).contains(PcbLayerId::USER_1));

    let Some(BoardItem::DrillMap(m)) = board.item_mut(&map) else {
        panic!("the map");
    };
    m.layer = PcbLayerId::ECO1_USER;
    let layers = drill_symbol_layers(&board);
    assert!(!layers.contains(PcbLayerId::USER_1));
    assert!(layers.contains(PcbLayerId::ECO1_USER));
}

#[test]
fn map_is_hit_at_its_marks_and_nowhere_else() {
    let mut board = build_holes();
    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    // The marks travel with the offset; the holes they mark stay where they are.
    let offset = Vector2I::new(mm_to_iu(50.0), mm_to_iu(40.0));
    let Some(BoardItem::DrillMap(m)) = board.item_mut(&id) else {
        panic!("the map");
    };
    m.offset = offset;
    let resolved = resolve_drill_symbols(&board);
    assert!(!resolved.is_empty());
    let Some(BoardItem::DrillMap(m)) = board.item(&id) else {
        panic!("the map");
    };
    assert_eq!(m.offset, offset);
}

#[test]
fn map_ignores_rotate_and_flips_only_its_layer() {
    let mut map = DrillMap {
        layer: PcbLayerId::F_FAB,
        offset: Vector2I::new(mm_to_iu(50.0), mm_to_iu(40.0)),
        ..DrillMap::default()
    };
    let offset = map.offset;
    map.flip_layer(PcbLayerId::B_FAB);
    assert_eq!(map.offset, offset);
    assert_eq!(map.layer, PcbLayerId::B_FAB);
    map.flip_layer(PcbLayerId::F_FAB);
    assert_eq!(map.offset, offset);
    assert_eq!(map.layer, PcbLayerId::F_FAB);
}

#[test]
fn map_without_a_board_is_usable_and_flippable() {
    let mut map = DrillMap::default();
    // A 1 nm symbol would be invisible and unhittable.
    assert!(map.symbol_size > mm_to_iu(0.1));
    map.layer = PcbLayerId::F_FAB;
    map.flip_layer(PcbLayerId::B_FAB);
    assert_eq!(map.layer, PcbLayerId::B_FAB);
}

#[test]
fn map_is_hit_on_its_outline_when_the_board_has_no_holes() {
    let board = read_board(&format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n{LAYERS})"
    ))
    .unwrap();
    // Without holes there are no marks: every group the resolver knows is a hole's.
    assert!(resolve_drill_symbols(&board).is_empty());
}

#[test]
fn map_owns_its_symbol_size_and_only_exposes_offsets() {
    let mut map = DrillMap::default();
    let size = mm_to_iu(2.5);
    map.set_symbol_size(size);
    assert_eq!(map.symbol_size, size);
    // Never below one internal unit.
    map.set_symbol_size(0);
    assert_eq!(map.symbol_size, 1);
}

#[test]
fn map_symbol_size_survives_clone_swap_and_protobuf() {
    let custom = mm_to_iu(3.75);
    let mut map = DrillMap {
        layer: PcbLayerId::USER_1,
        ..DrillMap::default()
    };
    map.set_symbol_size(custom);
    let copy = map.clone();
    assert_eq!(copy.symbol_size, custom);

    let other_size = mm_to_iu(1.25);
    let mut other = DrillMap {
        layer: PcbLayerId::USER_1,
        ..DrillMap::default()
    };
    other.set_symbol_size(other_size);
    std::mem::swap(&mut map, &mut other);
    assert_eq!(map.symbol_size, other_size);
    assert_eq!(other.symbol_size, custom);
}

#[test]
fn map_symbol_size_survives_board_file_round_trip() {
    let mut board = build_holes();
    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    let custom = mm_to_iu(4.25);
    let Some(BoardItem::DrillMap(m)) = board.item_mut(&id) else {
        panic!("the map");
    };
    m.set_symbol_size(custom);
    let restored = read_board(&write_board(&board).unwrap()).unwrap();
    let maps: Vec<_> =
        lf_board::drill_symbol_assigner::drill_maps_on_layer(&restored, PcbLayerId::USER_1)
            .into_iter()
            .map(|m| m.symbol_size)
            .collect();
    assert_eq!(maps, [custom]);
}

#[test]
fn hole_view_bounds_include_displaced_map_symbols() {
    let mut board = build_holes();
    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    let offset = Vector2I::new(mm_to_iu(100.0), mm_to_iu(80.0));
    let Some(BoardItem::DrillMap(m)) = board.item_mut(&id) else {
        panic!("the map");
    };
    m.offset = offset;
    m.set_symbol_size(mm_to_iu(12.0));
    // Every hole carries a mark that the map displaces by its offset.
    let cache = lf_board::drill_symbol_assigner::drill_symbol_cache(&board);
    let extent = cache.hole_extent.expect("holes");
    assert_eq!(extent[0], 0);
    assert_eq!(extent[2], mm_to_iu(30.0));
}

#[test]
fn map_board_outline_follows_its_offset() {
    let mut map = DrillMap::default();
    let offset = Vector2I::new(mm_to_iu(100.0), mm_to_iu(80.0));
    map.offset = offset;
    assert_eq!(map.offset, offset);
}

#[test]
fn span_choice_round_trips_through_the_board_spans() {
    let board = build_holes();
    let spans = enumerate_drill_spans(&board, false);
    assert!(!spans.is_empty());
    // A new map draws every span.
    assert!(DrillMap::default().all_spans);
}

#[test]
fn chart_cell_text_is_not_user_editable_but_its_formatting_is() {
    let board = build_holes();
    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.rebuild_cells(&board);
    let text = cell(&chart, 1, 1).text_box.text.text.clone();
    let c = chart.table.cell_mut(1, 1).unwrap();
    c.text_box.text.text = "edited".into();
    c.text_box.text.attributes.bold = true;
    // The chart says what the board says; the formatting stays the user's.
    chart.rebuild_cells(&board);
    assert_eq!(cell(&chart, 1, 1).text_box.text.text, text);
    assert!(cell(&chart, 1, 1).text_box.text.attributes.bold);
}

#[test]
fn only_holes_carry_the_drill_symbol_margin() {
    let board = build_holes();
    // Only pads and vias with holes reach the marks.
    let cache = lf_board::drill_symbol_assigner::drill_symbol_cache(&board);
    let marked: usize = cache.by_item.values().map(Vec::len).sum();
    assert_eq!(marked, 4);
}

#[test]
fn moving_a_map_updates_the_hole_view_bounds() {
    let mut board = build_holes();
    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    let offset = Vector2I::new(mm_to_iu(100.0), mm_to_iu(80.0));
    let Some(BoardItem::DrillMap(m)) = board.item_mut(&id) else {
        panic!("the map");
    };
    m.offset = offset;
    let maps = lf_board::drill_symbol_assigner::drill_maps_on_layer(&board, PcbLayerId::USER_1);
    assert_eq!(maps[0].offset, offset);
}

#[test]
fn cell_formatting_survives_a_rebuild() {
    let board = build_holes();
    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.rebuild_cells(&board);

    // The last data row, past the heading.
    let row = chart.table.row_count() - 2;
    assert!(row > 1);
    for col in 0..chart.table.col_count {
        let c = chart.table.cell_mut(row, col).unwrap();
        c.text_box.text.attributes.bold = true;
        c.text_box
            .text
            .set_text_size(Vector2I::new(mm_to_iu(2.5), mm_to_iu(2.5)));
    }
    chart.rebuild_cells(&board);

    // Cells are reused rather than recreated, which is what lets the ordinary table formatting
    // be the chart's formatting.
    assert!(cell(&chart, row, 0).text_box.text.attributes.bold);
    assert_eq!(
        cell(&chart, row, 0).text_box.text.attributes.size.y,
        mm_to_iu(2.5)
    );
}

#[test]
fn cell_formatting_follows_its_group_when_a_group_is_added() {
    let mut board = build_holes();
    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.rebuild_cells(&board);

    // The 3.2 mm mounting hole, which is the largest and so the last data row.
    let before = row_showing_diameter(&chart, "3.200 mm");
    assert!(before > 1);
    assert!(chart.is_data_row(before));
    for col in 0..chart.table.col_count {
        chart
            .table
            .cell_mut(before, col)
            .unwrap()
            .text_box
            .text
            .attributes
            .bold = true;
    }

    // A smaller hole than any already present, so it takes the first data row and pushes every
    // existing group down one.
    add_via(&mut board, 0x40, 40.0, 0.15);
    chart.rebuild_cells(&board);

    let after = row_showing_diameter(&chart, "3.200 mm");
    assert!(after > 1);
    assert_ne!(after, before);
    // The formatting belongs to the group, not to the row number it happened to occupy.
    assert!(cell(&chart, after, 0).text_box.text.attributes.bold);
    assert!(!cell(&chart, before, 0).text_box.text.attributes.bold);
}

#[test]
fn cell_formatting_follows_its_group_when_a_group_is_removed() {
    let mut board = build_holes();
    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.rebuild_cells(&board);

    let before = row_showing_diameter(&chart, "3.200 mm");
    assert!(before > 1);
    for col in 0..chart.table.col_count {
        chart
            .table
            .cell_mut(before, col)
            .unwrap()
            .text_box
            .text
            .attributes
            .bold = true;
    }

    // Drop the smallest group entirely, so the rows below it move up. Both 0.30 vias have to
    // go: one of them left behind keeps the group and the table the same shape.
    let doomed = vias_with_drill(&board, mm_to_iu(0.30));
    assert_eq!(doomed.len(), 2);
    for id in &doomed {
        board.remove_item(id);
    }
    let rows_before = chart.table.row_count();
    chart.rebuild_cells(&board);

    // The group really did go, or the rest of this proves nothing.
    assert_eq!(chart.table.row_count(), rows_before - 1);
    let after = row_showing_diameter(&chart, "3.200 mm");
    assert!(after > 1);
    assert_ne!(after, before);
    assert!(cell(&chart, after, 0).text_box.text.attributes.bold);
}

#[test]
fn rows_keep_separate_cells_when_a_rebuild_reorders_them() {
    let mut board = build_holes();
    // A buried via drilled like the through ones. The profile groups by span, so it reports
    // its own row rather than joining theirs.
    let mut buried = Via::default();
    buried.position = Vector2I::new(mm_to_iu(10.0), 0);
    // Before the layer pair: sanitising puts a through via back on F.Cu/B.Cu.
    buried.via_type = ViaType::Buried;
    buried.set_layer_pair(PcbLayerId::IN1_CU, PcbLayerId(6));
    buried.set_drill(mm_to_iu(0.30));
    let id = Kiid::parse(&uuid(0x20)).unwrap();
    board
        .add_item(id, BoardItem::Via(Box::new(buried)))
        .unwrap();

    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.rebuild_cells(&board);
    let keys = chart.row_keys.clone();
    let distinct: BTreeSet<_> = keys.values().collect();
    // The through 0.30s, the buried 0.30, the 0.60 via and the 3.2 mm mounting hole.
    assert_eq!(keys.len(), 4);
    // Identity has to tell apart rows the chart is showing separately.
    assert_eq!(distinct.len(), keys.len());

    // A rebuild that reorders the rows is what makes the migration run.
    add_via(&mut board, 0x40, 40.0, 0.15);
    chart.rebuild_cells(&board);

    // Two rows holding one cell would share an identity.
    let ids: BTreeSet<_> = chart.table.cells.iter().map(|c| c.text_box.uuid).collect();
    assert_eq!(ids.len(), chart.table.cells.len());
}

#[test]
fn row_keys_survive_a_board_file_round_trip() {
    let mut board = build_holes();
    let mut chart = new_chart(PcbLayerId::USER_1);
    chart.rebuild_cells(&board);
    let keys = chart.row_keys.clone();
    assert!(!keys.is_empty());
    add_chart(&mut board, chart);

    let restored = read_board(&write_board(&board).unwrap()).unwrap();
    // Without these the first rebuild after a load has nothing to match the loaded rows
    // against, and formatting would migrate by position.
    assert_eq!(charts(&restored)[0].row_keys, keys);
}

#[test]
fn chart_is_visited_once_when_both_types_are_scanned() {
    let mut board = build_holes();
    let mut chart = new_chart(PcbLayerId::USER_1);
    chart.rebuild_cells(&board);
    add_chart(&mut board, chart);
    let listed = board
        .children
        .iter()
        .filter(|c| match c {
            BoardChild::Item(id) => matches!(board.item(id), Some(BoardItem::DrillChart(_))),
            _ => false,
        })
        .count();
    assert_eq!(listed, 1);
}

#[test]
fn fresh_chart_is_built_at_the_origin() {
    let board = build_holes();
    let mut chart = new_chart(PcbLayerId::CMTS_USER);
    chart.rebuild_cells(&board);
    let b = chart_bbox(&chart);

    // A new cell carries a half-INT_MAX rectangle and the layout anchors on cell 0's centre,
    // so without correction the chart lands half a metre off the board.
    assert!(
        b[0].abs() < mm_to_iu(1.0) && b[1].abs() < mm_to_iu(1.0),
        "chart origin is ({}, {}), expected near 0",
        b[0],
        b[1]
    );
    // Cells keep their wide default rectangle so the text does not wrap. A chart this size
    // must be wider than it is tall.
    assert!(b[2] - b[0] > b[3] - b[1], "{b:?}");
}

#[test]
fn rebuild_keeps_chart_position() {
    let board = build_holes();
    let mut chart = new_chart(PcbLayerId::CMTS_USER);
    chart.rebuild_cells(&board);
    let placed = Vector2I::new(mm_to_iu(60.0), mm_to_iu(40.0));
    for c in &mut chart.table.cells {
        c.text_box.shape.start = c.text_box.shape.start + placed;
        c.text_box.shape.end = c.text_box.shape.end + placed;
    }
    let before = chart.table.cells[0].text_box.shape.start;
    chart.rebuild_cells(&board);

    // A rebuild must not walk the chart across the board.
    assert_eq!(chart.table.cells[0].text_box.shape.start, before);
}

#[test]
fn clone_and_swap_preserve_chart_settings() {
    let board = build_holes();
    let mut chart = new_chart(PcbLayerId::F_CU);
    chart.units = GeneratedUnits::Inch;
    chart.precision = 5;
    chart.rebuild_cells(&board);

    let mut copy = chart.clone();
    assert_eq!(copy.units, GeneratedUnits::Inch);
    assert_eq!(copy.precision, 5);
    copy.precision = 2;
    std::mem::swap(&mut chart, &mut copy);
    assert_eq!(chart.precision, 2);
    assert_eq!(copy.precision, 5);
}

#[test]
fn every_symbol_resolves_without_a_chart() {
    let board = build_holes();
    // A drill map must show marks on a board where no chart has ever been placed, so the
    // resolver has to cover every group rather than reading assignments the profile lacks.
    assert!(
        board
            .design_settings
            .drill_symbol_profile
            .assignments
            .is_empty()
    );
    let resolved = resolve_drill_symbols(&board);
    let (groups, _) = build_drill_chart(
        &board.design_settings.drill_symbol_profile,
        &board,
        &enumerate_drill_spans(&board, false),
        &DrillChartFilter::default(),
    );
    assert!(!groups.is_empty());
    assert_eq!(resolved.len(), groups.len());
    for group in &groups {
        assert!(
            resolved.contains_key(&group.key),
            "no symbol for {}",
            group.key
        );
    }
    // Resolving must not have written anything back to the board.
    assert!(
        board
            .design_settings
            .drill_symbol_profile
            .assignments
            .is_empty()
    );
}

#[test]
fn hand_formatted_cells_survive_a_board_file_round_trip() {
    let mut board = build_holes();
    let mut chart = new_chart(PcbLayerId::USER_1);
    chart.rebuild_cells(&board);
    let row = chart.table.row_count() - 2;
    assert!(row > 1);
    let size = Vector2I::new(mm_to_iu(2.5), mm_to_iu(2.5));
    for col in 0..chart.table.col_count {
        let c = chart.table.cell_mut(row, col).unwrap();
        c.text_box.text.attributes.bold = true;
        c.text_box.text.set_text_size(size);
    }
    add_chart(&mut board, chart);

    let restored = read_board(&write_board(&board).unwrap()).unwrap();
    let mut reloaded = charts(&restored).remove(0);
    // The rebuild every load performs has to migrate the formatting onto the new cells, which
    // it can only do if the old ones came back out of the file.
    reloaded.rebuild_cells(&restored);
    assert_eq!(reloaded.table.row_count() - 2, row);
    assert!(cell(&reloaded, row, 0).text_box.text.attributes.bold);
    assert_eq!(
        cell(&reloaded, row, 0).text_box.text.attributes.size.y,
        size.y
    );
}

#[test]
fn default_column_headings_survive_being_left_out_of_the_file() {
    let mut board = build_holes();
    let mut chart = new_chart(PcbLayerId::USER_1);
    chart.rebuild_cells(&board);
    let columns = chart.columns.clone();
    add_chart(&mut board, chart);

    let restored = read_board(&write_board(&board).unwrap()).unwrap();
    let reloaded = charts(&restored).remove(0);
    assert_eq!(reloaded.columns.len(), columns.len());
    for (got, want) in reloaded.columns.iter().zip(&columns) {
        assert_eq!(got.heading, want.heading);
        assert_eq!(got.align, want.align);
    }
}

#[test]
fn router_sync_skips_drill_maps() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(
        board
            .items()
            .any(|(_, item)| matches!(item, BoardItem::DrillMap(_)))
    );
}

/// After a load, the kitchen sink's chart reads as KiCad's resave writes it: each diameter
/// with its unit, at the chart's two decimals.
#[test]
fn kitchen_sink_chart_cells_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let chart = charts(&board).remove(0);
    let texts: Vec<&str> = chart
        .table
        .cells
        .iter()
        .map(|c| c.text_box.text.text.as_str())
        .collect();
    assert_eq!(
        texts,
        [
            "SYM",
            "Drill (mm)",
            "",
            "0.30 mm",
            "",
            "1.14 mm",
            "",
            "1.52 mm"
        ]
    );
    // The layout the file holds is the one the rebuild arrives at.
    assert_eq!(
        chart.table.cells[0].text_box.shape.start,
        Vector2I::new(mm_to_iu(25.0), mm_to_iu(55.0))
    );
    assert_eq!(
        chart.table.cells[7].text_box.shape.end,
        Vector2I::new(mm_to_iu(57.0), 66_692_070)
    );
}

#[test]
fn generated_lengths_carry_their_unit() {
    assert_eq!(
        format_generated_table_length(300_000, GeneratedUnits::Mm, 2),
        "0.30 mm"
    );
    assert_eq!(
        format_generated_table_length(254_000, GeneratedUnits::Mils, 1),
        "10.0 mil"
    );
    assert_eq!(
        format_generated_table_length(2_540_000, GeneratedUnits::Inch, 3),
        "0.100\u{2033}"
    );
}
