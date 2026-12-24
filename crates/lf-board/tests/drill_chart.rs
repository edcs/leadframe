// Ported from KiCad: qa/tests/pcbnew/test_drill_chart.cpp (every case but GroupDuplicateSkipsDrillMaps) @ 717864d
// Deliberate differences: the holes are read from board text rather than built item by item, and the chart is built on its own and placed on the board only where the case does. A map's hit test, view bounds and outline are the inspector's (`lf-inspect`), which these cases go through, with the map on the board as the inspector needs it. `double_click_selects_original_row_after_disambiguation` checks the row `selectGeneratedTableRow` picks for a click in a data row's first cell, as there is no selection tool or menu to disambiguate with. `holes_report_the_drill_symbol_layer_of_a_map` checks the board's drill symbol layers, as the view layers a hole reports are the renderer's. `map_owns_its_symbol_size_and_only_exposes_offsets` checks the size a new map starts from and its floor, as there is no property manager. `chart_cell_text_is_not_user_editable_but_its_formatting_is` checks a rebuild puts back text that was edited and keeps formatting, as there is no property manager to refuse the edit. `chart_is_visited_once_when_both_types_are_scanned` checks the board lists the chart once. `map_symbol_size_survives_clone_swap_and_protobuf` has no protobuf to go through. `router_sync_skips_drill_maps` checks the kitchen-sink board reads with its drill maps, as there is no router. `kitchen_sink_chart_cells_rebuilt`, `generated_lengths_carry_their_unit`, `a_change_of_shape_alone_makes_a_chart_stale` and `modern_metadata_chart_is_laid_out_as_kicad_lays_it_out` and `the_tolerance_column_quotes_the_profile` are Leadframe's own. `drill_map_shape_matches_hit_test` checks the hit test alone, as there is no effective shape to collide.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeSet;

use lf_board::drill_chart_model::build_drill_chart;
use lf_board::drill_enumerator::enumerate_drill_spans;
use lf_board::drill_symbol_assigner::{
    drill_maps_on_layer, drill_symbol_layers, resolve_drill_symbols,
};
use lf_board::{
    Board, BoardChild, BoardItem, DrillChart, DrillChartFilter, DrillMap, DrillTolerance,
    GeneratedUnits, ItemId, Kiid, PcbLayerId, TableCell, Via, ViaType,
    format_generated_table_length,
};
use lf_geom::{EdaAngle, Vector2I, mm_to_iu};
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

/// `buildOutline`: four Edge.Cuts segments around the box from (`x`, `y`) of `w` by `h` mm.
fn outline(x: f64, y: f64, w: f64, h: f64) -> String {
    let corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    (0..4)
        .map(|i| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            format!(
                "(gr_line (start {} {}) (end {} {}) (stroke (width 0.1) (type solid)) (layer \"Edge.Cuts\") (uuid \"{}\"))",
                a.0,
                a.1,
                b.0,
                b.1,
                uuid(0xe0 + i as u32)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn set_map(board: &mut Board, id: &ItemId, f: impl FnOnce(&mut DrillMap)) {
    let Some(BoardItem::DrillMap(m)) = board.item_mut(id) else {
        panic!("the map");
    };
    f(m);
}

fn inspector(board: &Board) -> lf_inspect::Inspector {
    lf_inspect::Inspector::new(board, lf_board::net_settings::NetSettings::default())
}

/// `PCB_DRILL_MAP::HitTest( aPosition, 0 )`, through the inspector's hit test with every layer
/// shown.
fn map_hit(inspector: &lf_inspect::Inspector, board: &Board, id: &ItemId, at: Vector2I) -> bool {
    let opts = lf_inspect::HitOptions {
        visible: (0..PcbLayerId::COUNT).map(PcbLayerId).collect(),
        active_layer: PcbLayerId::USER_1,
        tolerance_iu: 0,
    };
    inspector.hit_test(board, at, &opts).contains(id)
}

/// `board.Tracks().front()`: the first via.
fn first_via(board: &Board) -> ItemId {
    board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Via(_))) => Some(*id),
            _ => None,
        })
        .expect("a via")
}

fn via_position(board: &Board, id: &ItemId) -> Vector2I {
    match board.item(id) {
        Some(BoardItem::Via(v)) => v.position,
        _ => panic!("not a via"),
    }
}

fn box_contains(b: [f64; 4], p: Vector2I) -> bool {
    let (x, y) = (f64::from(p.x), f64::from(p.y));
    b[0] <= x && x <= b[2] && b[1] <= y && y <= b[3]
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
    // The click lands in the middle of the row's first cell; the chart was picked from the
    // overlapping items, and the double click then takes its whole row.
    let [x0, y0, x1, y1] = cell(&chart, row, 0).text_box.bounding_box(None).unwrap();
    let click = Vector2I::new(x0 + (x1 - x0) / 2, y0 + (y1 - y0) / 2);
    let selected = chart.row_cells_at(click).expect("a data row");
    assert_eq!(selected.len(), chart.table.col_count as usize);
    for col in 0..chart.table.col_count {
        assert!(selected.contains(&(row, col)));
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

    let hole = Vector2I::new(0, 0);
    let empty = Vector2I::new(mm_to_iu(12.0), mm_to_iu(12.0));
    let inspector = inspector(&board);
    assert!(map_hit(&inspector, &board, &id, hole));
    assert!(!map_hit(&inspector, &board, &id, empty));

    // The marks travel with the offset. The holes they mark stay where they are.
    let offset = Vector2I::new(mm_to_iu(50.0), mm_to_iu(40.0));
    set_map(&mut board, &id, |m| m.offset = offset);
    let mut inspector = inspector;
    inspector.update(&board, &lf_board::Flashing::default(), &[id]);
    assert!(!map_hit(&inspector, &board, &id, hole));
    assert!(map_hit(&inspector, &board, &id, hole + offset));
}

#[test]
fn map_ignores_rotate_and_flips_only_its_layer() {
    let board = build_holes();
    let offset = Vector2I::new(mm_to_iu(50.0), mm_to_iu(40.0));
    let centre = Vector2I::new(mm_to_iu(10.0), mm_to_iu(20.0));
    let mut map = DrillMap {
        layer: PcbLayerId::F_FAB,
        offset,
        ..DrillMap::default()
    };
    map.rotate(centre, EdaAngle::from_degrees(90.0));
    assert_eq!(map.offset, offset);
    assert_eq!(map.layer, PcbLayerId::F_FAB);

    // The offset displaces a mark from its own hole, so there is nothing to mirror. The side
    // the map documents does move with the board, whichever way the board flips.
    map.flip(Some(&board));
    assert_eq!(map.offset, offset);
    assert_eq!(map.layer, PcbLayerId::B_FAB);
    map.flip(Some(&board));
    assert_eq!(map.offset, offset);
    assert_eq!(map.layer, PcbLayerId::F_FAB);

    // A user layer has no other side, so it stays put.
    map.layer = PcbLayerId::USER_1;
    map.flip(Some(&board));
    assert_eq!(map.layer, PcbLayerId::USER_1);
}

#[test]
fn map_without_a_board_is_usable_and_flippable() {
    // A 1 nm symbol would be invisible and unhittable, and flipping a detached map must not
    // need the board it has not got.
    let mut map = DrillMap::default();
    assert!(map.symbol_size > mm_to_iu(0.1));
    assert!(map.symbol_extent(None) > 0);
    map.layer = PcbLayerId::F_FAB;
    map.flip(None);
    assert_eq!(map.layer, PcbLayerId::B_FAB);
}

#[test]
fn map_is_hit_on_its_outline_when_the_board_has_no_holes() {
    let mut board = read_board(&format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n{LAYERS}\n{})",
        outline(10.0, 20.0, 30.0, 40.0)
    ))
    .unwrap();
    let offset = Vector2I::new(mm_to_iu(100.0), mm_to_iu(80.0));
    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    set_map(&mut board, &id, |m| m.offset = offset);
    let inspector = inspector(&board);

    // The outline is drawn and plotted, so it has to be selectable. Without holes there are
    // no marks to hit instead.
    let origin = Vector2I::new(mm_to_iu(10.0), mm_to_iu(20.0));
    let centre = Vector2I::new(mm_to_iu(25.0), mm_to_iu(40.0));
    assert!(map_hit(&inspector, &board, &id, origin + offset));
    assert!(map_hit(
        &inspector,
        &board,
        &id,
        Vector2I::new(origin.x, centre.y) + offset
    ));

    // Inside the outline is not on it, and neither is the undisplaced board.
    assert!(!map_hit(&inspector, &board, &id, centre + offset));
    assert!(!map_hit(&inspector, &board, &id, origin));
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
    set_map(&mut board, &id, |m| {
        m.offset = Vector2I::new(mm_to_iu(100.0), mm_to_iu(80.0));
        m.set_symbol_size(mm_to_iu(12.0));
    });
    let map = drill_maps_on_layer(&board, PcbLayerId::USER_1)[0].clone();
    let via = first_via(&board);
    let displaced = via_position(&board, &via) + map.offset;

    let view = inspector(&board).view_bbox(&board, &via).unwrap();
    assert!(box_contains(view, displaced));
    assert!(box_contains(
        view,
        displaced + Vector2I::new(2 * map.symbol_size, 0)
    ));
}

#[test]
fn map_board_outline_follows_its_offset() {
    let holes = build_holes();
    let mut board = read_board(&format!(
        "{})",
        write_board(&holes)
            .unwrap()
            .trim_end()
            .trim_end_matches(')')
            .to_string()
            + &outline(10.0, 20.0, 30.0, 40.0)
    ))
    .unwrap();
    let offset = Vector2I::new(mm_to_iu(100.0), mm_to_iu(80.0));
    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    set_map(&mut board, &id, |m| m.offset = offset);

    let frame = lf_inspect::Frame::default().resolve(&board);
    let opts = lf_inspect::GeometryOptions {
        include_fill: false,
    };
    let Some(lf_inspect::Geometry::Polygon { polygons, .. }) =
        lf_inspect::item_geometry(&board, &id, &frame, &opts)
    else {
        panic!("the map's outline");
    };
    assert_eq!(polygons.len(), 1);
    let xs: Vec<f64> = polygons[0].outline.iter().map(|p| p.x).collect();
    let ys: Vec<f64> = polygons[0].outline.iter().map(|p| p.y).collect();
    let min = |v: &[f64]| v.iter().copied().fold(f64::INFINITY, f64::min);
    let max = |v: &[f64]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert_eq!(
        [min(&xs), min(&ys), max(&xs), max(&ys)],
        [110.0, 100.0, 140.0, 140.0]
    );
}

#[test]
fn span_choice_round_trips_through_the_board_spans() {
    let mut board = build_holes();
    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    let mut map = drill_maps_on_layer(&board, PcbLayerId::USER_1)[0].clone();
    assert_eq!(map.span_choice(Some(&board)), -1);

    let spans = enumerate_drill_spans(&board);
    assert!(!spans.is_empty());
    map.set_span_choice(Some(&board), 0);
    assert!(!map.all_spans);
    assert_eq!(map.span, spans[0]);
    assert_eq!(map.span_choice(Some(&board)), 0);

    // A choice the board cannot honour means every span, not a map with nothing on it.
    map.set_span_choice(Some(&board), spans.len() as i32);
    assert!(map.all_spans);
    assert_eq!(map.span_choice(Some(&board)), -1);
    set_map(&mut board, &id, |m| *m = map.clone());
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
    let mut board = read_board(&format!(
        "{}(footprint \"SMD\" (layer \"F.Cu\") (uuid \"{}\") (at 50 0) (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (uuid \"{}\"))) (segment (start 0 0) (end 10 0) (width 0.2) (layer \"F.Cu\") (uuid \"{}\")))",
        write_board(&build_holes())
            .unwrap()
            .trim_end()
            .trim_end_matches(')'),
        uuid(0x50),
        uuid(0x51),
        uuid(0x52),
    ))
    .unwrap();
    let smd = Kiid::parse(&uuid(0x51)).unwrap();
    let segment = Kiid::parse(&uuid(0x52)).unwrap();
    let unmapped = inspector(&board).view_bbox(&board, &smd).unwrap();

    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    let offset = Vector2I::new(mm_to_iu(100.0), mm_to_iu(80.0));
    set_map(&mut board, &id, |m| m.offset = offset);
    let inspector = inspector(&board);

    // An SMD pad draws no symbol, so widening its bounds to the far side of the board would
    // only defeat culling.
    assert_eq!(inspector.view_bbox(&board, &smd).unwrap(), unmapped);
    // Nor does a track.
    let track = inspector.view_bbox(&board, &segment).unwrap();
    assert!(!box_contains(track, Vector2I::new(0, 0) + offset));
}

#[test]
fn moving_a_map_updates_the_hole_view_bounds() {
    let mut board = build_holes();
    let id = add_map(&mut board, 0x10, PcbLayerId::USER_1);
    set_map(&mut board, &id, |m| m.set_symbol_size(mm_to_iu(2.0)));
    let mut inspector = inspector(&board);
    let via = first_via(&board);

    let offset = Vector2I::new(mm_to_iu(100.0), mm_to_iu(80.0));
    set_map(&mut board, &id, |m| m.offset = offset);
    inspector.update(&board, &lf_board::Flashing::default(), &[id]);

    // The layer set has not changed, only the offset, and the placements have to notice that
    // or the marks are culled where they now are; the map is hit there too.
    let at = via_position(&board, &via) + offset;
    assert!(box_contains(inspector.view_bbox(&board, &via).unwrap(), at));
    assert!(map_hit(&inspector, &board, &id, at));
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
        &enumerate_drill_spans(&board),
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

/// A refresh after a load leaves the kitchen sink's chart as KiCad's resave writes it: each
/// diameter with its unit, at the chart's two decimals.
#[test]
fn kitchen_sink_chart_cells_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let mut board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    // A loaded chart was built by whatever wrote the file, so the first refresh rebuilds it.
    assert_eq!(board.refresh_generated_tables(), 1);
    assert_eq!(board.refresh_generated_tables(), 0);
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

/// A row whose mark is a shape has no text, so a change of shape alone has to make the chart
/// stale too.
#[test]
fn a_change_of_shape_alone_makes_a_chart_stale() {
    let mut board = build_holes();
    let id = add_chart(&mut board, new_chart(PcbLayerId::USER_1));
    // The refresh commits the symbols the chart assigned, so the board's profile holds them.
    assert_eq!(board.refresh_generated_tables(), 1);
    assert_eq!(board.refresh_generated_tables(), 0);
    let shapes = chart_on(&board, &id).row_shapes.clone();
    let (&row, &shape) = shapes.iter().next().expect("a shape row");

    let profile = &mut board.design_settings.drill_symbol_profile;
    let assignment = profile
        .assignments
        .values_mut()
        .find(|a| a.shape_index == shape)
        .expect("the row's assignment");
    assignment.shape_index = shape + 7;
    assert!(chart_on(&board, &id).is_stale(&board));
    assert_eq!(board.refresh_generated_tables(), 1);
    assert_eq!(
        chart_on(&board, &id).row_shapes.get(&row),
        Some(&(shape + 7))
    );
}

/// A refresh lays out the downgrade golden board's chart, whose columns take their text's
/// widths, as KiCad 11's resave does (`kicad-cli pcb upgrade` at the pinned nightly): the file
/// holds a narrower drill column than the rebuild gives it.
#[test]
fn modern_metadata_chart_is_laid_out_as_kicad_lays_it_out() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/downgrade/golden/current/modern_metadata.kicad_pcb");
    let mut board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(charts(&board)[0].table.col_width(1), 11_874_622);
    assert_eq!(board.refresh_generated_tables(), 1);
    let chart = charts(&board).remove(0);
    let widths: Vec<i32> = (0..chart.table.col_count)
        .map(|c| chart.table.col_width(c))
        .collect();
    assert_eq!(
        widths,
        [
            19_252_718, 12_419_108, 13_743_541, 9_395_298, 6_492_441, 14_233_393
        ]
    );
    let heights: Vec<i32> = (0..chart.table.row_count())
        .map(|r| chart.table.row_height(r))
        .collect();
    assert_eq!(heights, [3_793_589; 3]);
    assert_eq!(
        cell(&chart, 0, 0).text_box.shape.end,
        Vector2I::new(37_877_718, 56_893_589)
    );
}

/// Finding the generated tables uses the arena's own record of the drill charts, so a chart
/// added, swapped for another item or removed has to leave that record right.
#[test]
fn a_refresh_finds_exactly_the_charts_on_the_board() {
    let mut board = build_holes();
    assert_eq!(board.refresh_generated_tables(), 0, "no chart yet");
    let id = add_chart(&mut board, new_chart(PcbLayerId::F_CU));
    assert_eq!(
        board.refresh_generated_tables(),
        1,
        "an added chart is found"
    );

    // A chart swapped for a via is no chart; swapped back, it is one again.
    let chart = board.remove_item(&id).unwrap();
    assert_eq!(
        board.refresh_generated_tables(),
        0,
        "a removed chart is gone"
    );
    board.add_item(id, chart).unwrap();
    let via = Via::default();
    board
        .replace_item(&id, BoardItem::Via(Box::new(via)))
        .unwrap();
    assert!(!board.has_stale_generated_tables());
    assert_eq!(
        board.refresh_generated_tables(),
        0,
        "a replaced chart is gone"
    );
    let fresh = BoardItem::DrillChart(Box::new(new_chart(PcbLayerId::F_CU)));
    board.replace_item(&id, fresh).unwrap();
    assert!(
        board.has_stale_generated_tables(),
        "a chart swapped in is found"
    );
}

/// `DrillMapShapeMatchesHitTest`: a click where both of the kitchen sink's maps cross hits each
/// of them.
#[test]
fn drill_map_shape_matches_hit_test() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let inspector = inspector(&board);
    let crossing = Vector2I::new(mm_to_iu(148.5586), mm_to_iu(37.1840));
    let maps: Vec<ItemId> = board
        .items()
        .filter(|(_, item)| matches!(item, BoardItem::DrillMap(_)))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(maps.len(), 2);
    let opts = lf_inspect::HitOptions {
        visible: (0..PcbLayerId::COUNT).map(PcbLayerId).collect(),
        active_layer: PcbLayerId::USER_1,
        tolerance_iu: mm_to_iu(0.01),
    };
    let hits = inspector.hit_test(&board, crossing, &opts);
    for id in &maps {
        assert!(hits.contains(id), "{id:?}");
    }
}

/// The tolerance column quotes the board's stated tolerance for each row, and says when a row
/// has none or merges holes whose tolerances differ.
#[test]
fn the_tolerance_column_quotes_the_profile() {
    let mut board = build_holes();
    let profile = &mut board.design_settings.drill_symbol_profile;
    profile.apply_ipc6012_class2();
    profile.set_tolerance_override(
        false,
        mm_to_iu(0.6),
        Some(DrillTolerance {
            plus: mm_to_iu(0.1),
            minus: mm_to_iu(0.05),
        }),
    );
    let mut chart = new_chart(PcbLayerId::USER_1);
    for column in &mut chart.columns {
        column.visible = true;
    }
    if !chart.columns.iter().any(|c| c.heading == "TOLERANCE") {
        chart.columns.push(lf_board::GeneratedColumn {
            id: 12,
            heading: "TOLERANCE".into(),
            ..lf_board::GeneratedColumn::default()
        });
    }
    chart.rebuild_cells(&board);
    let col = chart
        .columns
        .iter()
        .filter(|c| c.visible)
        .position(|c| c.heading == "TOLERANCE")
        .unwrap() as i32;
    let (units, precision) = (chart.units, chart.precision as u8);
    let length = |v: f64| format_generated_table_length(i64::from(mm_to_iu(v)), units, precision);
    let text_at = |chart: &DrillChart, diameter: &str| {
        let row = row_showing_diameter(chart, diameter);
        assert!(row > 0, "no row for {diameter}");
        cell(chart, row, col).text_box.text.text.clone()
    };
    assert_eq!(
        text_at(&chart, &length(0.3)),
        format!("\u{00B1}{}", length(0.076))
    );
    assert_eq!(
        text_at(&chart, &length(0.6)),
        format!("+{} / -{}", length(0.1), length(0.05))
    );
    assert_eq!(
        text_at(&chart, &length(3.2)),
        format!("\u{00B1}{}", length(0.05))
    );

    board.design_settings.drill_symbol_profile = Default::default();
    chart.rebuild_cells(&board);
    assert_eq!(text_at(&chart, &length(0.3)), "UNSPECIFIED");
}
