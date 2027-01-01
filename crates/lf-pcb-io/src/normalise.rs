// Ported from KiCad: pcbnew/pcb_shape.cpp (PCB_SHAPE::GetWidth, GetStroke, SetWidth), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (unbakeLinear, formatBoardLayers, formatLayers, the teardrop case of format( const ZONE* ), the layers and island area of format( const ZONE* ), formatRuleArea, the zone layer connections and primitives of format( const PAD* ), the zone layer connections and drill of format( const PCB_VIA* ), format( const PCB_REFERENCE_IMAGE* ), the 3D models of format( const FOOTPRINT* ), formatSetup, WriteEmbeddedFiles, formatNetChains), pcbnew/board_item.cpp (BOARD_ITEM::IsLocked), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseLayer, the `*.Cu` layer mask, the teardrop UUID loop in parseZONE) @ 97647cd
// Deliberate differences: KiCad has no such function; its save and load do these things one item at a time. Here they are gathered so a caller can tell what a save changes on purpose from what it would lose. Teardrop zones get their UUIDs in board-children order, then by footprint; a reader meets them in the written order, which differs only when two teardrops share a layer and every vertex.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board as saving it and reading it back would give it, item order aside.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::{
    Board, BoardChild, BoardItem, ItemId, Kiid, LayerDef, LayerSet, LayerTable, LayerType,
    PcbLayerId, Stroke,
};

use lf_board::{EmbeddedFileType, IslandRemovalMode, LineStyle, PadAttrib, ZoneLayerOverride};
use lf_geom::{TransformTrs, format_double, format_g};

use crate::format::pcb_shape::{written_shape_width, written_textbox_width};
use crate::parse::zone::teardrop_uuid_name;

/// What a save and a load do to a board's model, besides putting its items in KiCad's order:
///
/// - **Stroke widths.** `PCB_SHAPE::GetWidth` clamps a negative width to 0, and `GetStroke`
///   uses it (pcb_shape.cpp:751-758, 1098-1102), so the writer writes 0 for the -1 a file can
///   hold. That covers shapes and text boxes, which are `PCB_SHAPE`s. Inside a scaled
///   footprint, `GetWidth` also multiplies by the mean scale; the writer divides a shape's
///   width by it again (`unbakeLinear`, pcb_io_kicad_sexpr.cpp:542-549, 1297-1300), and a text
///   box's width was divided by it when read (`PCB_SHAPE::SetWidth`), each step rounding. A
///   table cell writes no stroke, and a table writes its border and separator strokes as
///   stored (`GetBorderStroke().Format`, pcb_io_kicad_sexpr.cpp:2810, 2819), so -1 survives
///   there.
/// - **Front and back copper.** `formatLayers` writes a pad on every board copper layer, or on
///   front and back copper alone, as `*.Cu` (pcb_io_kicad_sexpr.cpp:1925-1942), and the parser
///   reads `*.Cu` as all 32 copper layers (`m_layerMasks[ "*.Cu" ]`, parser.cpp:128). Shapes
///   and tracks go through `formatLayers` too (:1338, :3500), but they sit on one copper layer
///   and a board has at least two, so they never match. A via names its two layers, and a
///   zone on copper enumerates its layers, so neither writes a wildcard.
/// - **Teardrop zones.** The writer leaves out a teardrop zone's UUID and name
///   (pcb_io_kicad_sexpr.cpp:3547-3551). The parser names no teardrop, and gives one without a
///   UUID `KIID::FromName` of its layer and outline, incremented past those taken
///   (parser.cpp:10486-10500). The zone's arena key moves to that UUID.
/// - **The layer table.** `formatBoardLayers` writes each enabled layer's type as
///   `LAYER::ShowType`, or `user` for a technical or user layer that isn't a copper, front or
///   back user layer, and writes its name from `GetLayerName`, which falls back to the
///   standard name; it writes no `hide` (pcb_io_kicad_sexpr.cpp:788-835). `parseLayer` reads
///   that back, so a nameless layer gets its standard name, `user` reads as undefined and every
///   layer is visible. Layers enabled but not written are gone.
/// - **A via's drill.** A via with no drill of its own is written with its net class's.
/// - **The setup.** See `normalise_setup`: legacy via tenting, the mark of legacy design
///   settings, and the default stackup.
/// - **Zones, pads and vias.** See `normalise_zone`, `normalise_pad` and `normalise_via`:
///   layers the board hasn't enabled, the island area outside its mode, a rule area's copper
///   zone settings, zone layer connections and proxy primitive widths.
/// - **Rounded values.** A reference image's scale and opacity (`%g`) and a 3D model's
///   offset, scale, rotation and opacity come back as the text the writer gave them.
/// - **Embedded files.** A file with no data isn't written; a footprint's files are written
///   with the board's.
/// - **Locks.** A top-level item in a locked group is written locked (`BOARD_ITEM::IsLocked`).
/// - **Nets.** The current format has no net list, so a net nothing names is gone, and a net
///   chain's terminal pads read from the file aren't written (`GetTerminalPad`).
pub fn normalise_as_saved(board: &Board) -> Board {
    let mut board = normalise_as_saved_keeping_keys(board);
    rekey_teardrops(&mut board);
    board
}

/// [`normalise_as_saved`] without moving teardrop zones to the keys a load of the saved file
/// would give them: what a round trip through [`crate::write_board_keyed`], which keeps every
/// key, changes on purpose.
pub fn normalise_as_saved_keeping_keys(board: &Board) -> Board {
    let mut board = board.clone();
    normalise_layers(&mut board);
    normalise_setup(&mut board);
    let cu_board = all_cu(board.layers.copper_layer_count());
    let fr_bk = LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]);
    let ids: Vec<ItemId> = board.items().map(|(id, _)| *id).collect();
    let copper_count = board.layers.copper_layer_count();
    let cu_stack = board.layers.cu_stack();
    let enabled: Vec<PcbLayerId> = board.layers.iter().map(|(id, _)| id).collect();
    let mut moved_files = Vec::new();
    // `format( const PCB_VIA* )` writes a via with no drill of its own with its net class's.
    let class_drills: BTreeMap<ItemId, i32> = board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Via(via) if via.drill() == lf_board::pcb_track::UNDEFINED_DRILL_DIAMETER => {
                let drills =
                    lf_board::effective_shape::net_class_drills(&board, via.net.as_deref());
                Some((*id, via.drill_value(drills)))
            }
            _ => None,
        })
        .collect();
    // The transform of the footprint each footprint drawing belongs to.
    let footprint_of: BTreeMap<ItemId, TransformTrs> = board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::Footprint(fp) => Some(fp),
            _ => None,
        })
        .flat_map(|fp| fp.drawings.iter().map(|d| (*d, fp.transform)))
        .collect();
    for id in &ids {
        let fp = footprint_of.get(id);
        match board.item_mut(id) {
            Some(BoardItem::Shape(shape)) => {
                shape.stroke.width = written_shape_width(shape, fp);
                // A closed shape has no ends, so the writer leaves its line endings out.
                if shape.is_closed() {
                    shape.start_ending = Default::default();
                    shape.end_ending = Default::default();
                }
            }
            Some(BoardItem::TextBox(text_box)) => {
                text_box.shape.stroke.width = written_textbox_width(&text_box.shape, fp);
            }
            Some(BoardItem::Pad(pad)) => {
                let mask = pad.layer_set();
                let copper = mask.0 & cu_board.0;
                if copper == cu_board.0 || copper == fr_bk.0 {
                    pad.set_layer_set(LayerSet(mask.0 | LayerSet::all_cu_mask().0));
                }
                normalise_pad(pad, &cu_stack);
            }
            Some(BoardItem::Via(via)) => {
                if let Some(drill) = class_drills.get(id) {
                    via.set_drill(*drill);
                }
                normalise_via(via, copper_count, &cu_stack)
            }
            Some(BoardItem::Zone(zone)) => normalise_zone(zone, &enabled),
            Some(BoardItem::ReferenceImage(image)) => {
                // Written with `%g` (six significant digits) when they aren't the default.
                if image.scale != 1.0 {
                    image.scale = through(&format_g(image.scale, 6));
                }
                if image.opacity < 1.0 {
                    image.opacity = through(&format_g(image.opacity, 6));
                }
            }
            Some(BoardItem::Footprint(fp)) => {
                for model in &mut fp.models {
                    for v in [&mut model.offset, &mut model.scale, &mut model.rotation] {
                        round_xyz(v);
                    }
                    if model.opacity != 1.0 {
                        model.opacity = through(&format!("{:.4}", model.opacity));
                    }
                }
                if let Some(body) = &mut fp.body {
                    for v in [&mut body.offset, &mut body.scale, &mut body.rotation] {
                        round_xyz(v);
                    }
                }
                // A footprint on a board writes only the files that have data, without it;
                // the data goes in the board's own list, and the reader finds it there.
                fp.embedded_files.retain(|_, f| !f.data.is_empty());
                moved_files.extend(fp.embedded_files.values().cloned());
            }
            _ => {}
        }
    }
    // `format_board_embedded`: the board's files, less fonts unless fonts are embedded, then
    // the footprints' files the board doesn't have yet. Only files with data are written.
    let embedded_fonts = board.embedded_fonts;
    board.embedded_files.retain(|_, f| {
        !f.data.is_empty() && (embedded_fonts || f.file_type != EmbeddedFileType::Font)
    });
    for file in moved_files {
        board
            .embedded_files
            .entry(file.name.clone())
            .or_insert(file);
    }
    // The writer writes `IsLocked()`: a top-level item in a locked group comes back locked.
    let held: Vec<ItemId> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .filter(|id| {
            board.item(id).and_then(BoardItem::own_lock).is_some()
                && crate::writer::in_locked_group(&board, id)
        })
        .collect();
    for id in held {
        if let Some(item) = board.item_mut(&id) {
            crate::writer::lock_in_group(item);
        }
    }
    // The current format has no net list: a net comes back only if an item or a net chain
    // names it, as in KiCad, which writes no `net` section either.
    let mut used: BTreeSet<String> = BTreeSet::new();
    for (_, item) in board.items() {
        let net = match item {
            BoardItem::Track(t) => t.net.as_ref(),
            BoardItem::Arc(a) => a.track.net.as_ref(),
            BoardItem::Via(v) => v.net.as_ref(),
            BoardItem::Shape(s) => s.net.as_ref(),
            BoardItem::TextBox(t) => t.shape.net.as_ref(),
            BoardItem::Pad(p) => p.net.as_ref(),
            BoardItem::Zone(z) => z.net.as_ref(),
            _ => None,
        };
        if let Some(net) = net {
            used.insert(net.clone());
        }
    }
    board
        .nets
        .retain(|n| !n.net_chain.is_empty() || used.contains(&n.name));
    // `GetTerminalPad` is null unless the pads were set in this session, so a net chain's
    // terminal pads read from the file aren't written (the net-chain ruling follows KiCad).
    for net in &mut board.nets {
        if !net.terminal_pads_set {
            net.terminal_pads = [None, None];
        }
    }
    board
}

/// A value as the reader gets it back from the text the writer gave it.
fn through(text: &str) -> f64 {
    text.parse().unwrap_or_default()
}

/// A 3D model's `(xyz ...)`, written with `FormatDouble2Str`.
fn round_xyz(v: &mut [f64; 3]) {
    for c in v {
        *c = through(&format_double(*c));
    }
}

/// What a pad's save and load change: `zone_layer_connections` and proxy primitives.
fn normalise_pad(pad: &mut lf_board::Pad, cu_stack: &[PcbLayerId]) {
    // A plated pad that removes unconnected layers writes the layers forced flashed, and the
    // parser forces every other copper layer of the pad to no zone connection.
    if pad.attribute() == PadAttrib::Pth && pad.remove_unconnected() {
        let flashed: Vec<PcbLayerId> = cu_stack
            .iter()
            .copied()
            .filter(|l| pad.zone_layer_override(*l) == ZoneLayerOverride::ForceFlashed)
            .collect();
        for id in 0..PcbLayerId::COUNT {
            pad.set_zone_layer_override(PcbLayerId(id), ZoneLayerOverride::None);
        }
        let cu = LayerSet(pad.layer_set().0 & LayerSet::all_cu_mask().0);
        for layer in cu.seq() {
            pad.set_zone_layer_override(layer, ZoneLayerOverride::ForceNoZoneConnection);
        }
        for layer in flashed {
            pad.set_zone_layer_override(layer, ZoneLayerOverride::ForceFlashed);
        }
    }
    // A proxy primitive (`gr_bbox`, `gr_vector`) is written without a width, so it reads back
    // with the parser's default: none when filled, `DEFAULT_LINE_WIDTH` otherwise.
    for primitive in pad.padstack.all_primitives_mut() {
        if primitive.is_proxy_item {
            let width = if primitive.shape.is_any_fill() {
                0
            } else {
                crate::parse::pcb_shape::default_line_width()
            };
            primitive.shape.stroke = Stroke::new(width, LineStyle::Solid);
        }
    }
}

/// A via that removes unconnected layers: as for a pad, the layers forced flashed are
/// written and every other copper layer of the via reads back as no zone connection.
fn normalise_via(via: &mut lf_board::Via, copper_count: usize, cu_stack: &[PcbLayerId]) {
    if !via.remove_unconnected() {
        return;
    }
    let flashed: Vec<PcbLayerId> = cu_stack
        .iter()
        .copied()
        .filter(|l| via.zone_layer_override(*l) == ZoneLayerOverride::ForceFlashed)
        .collect();
    for id in 0..PcbLayerId::COUNT {
        via.set_zone_layer_override(PcbLayerId(id), ZoneLayerOverride::None);
    }
    for layer in via.copper_layers(copper_count) {
        via.set_zone_layer_override(layer, ZoneLayerOverride::ForceNoZoneConnection);
    }
    for layer in flashed {
        via.set_zone_layer_override(layer, ZoneLayerOverride::ForceFlashed);
    }
}

/// What a zone's save and load change:
///
/// - **Teardrops.** The writer leaves out a teardrop zone's name.
/// - **Layers.** `format( const ZONE* )` writes only the zone's layers the board has enabled.
/// - **Island area.** `island_area_min` is written only in the area removal mode, so in the
///   others it reads back as the default.
/// - **Rule areas.** `formatRuleArea` writes none of a copper zone's settings (priority, pad
///   connection, clearance, minimum thickness, fill and its polygons, layer properties), so
///   they read back as the parser's new zone has them.
fn normalise_zone(zone: &mut lf_board::Zone, enabled: &[PcbLayerId]) {
    if zone.is_teardrop_area() {
        zone.name.clear();
    }
    let layers = zone.layer_set();
    let kept = LayerSet::from_layers(
        &layers
            .seq()
            .into_iter()
            .filter(|l| enabled.contains(l))
            .collect::<Vec<_>>(),
    );
    if kept.count() > 0 && kept != layers {
        // The reader sets the layers first and then reads each layer's fill and properties.
        let (filled, islands, is_filled) =
            (zone.filled.clone(), zone.islands.clone(), zone.is_filled);
        zone.set_layer_set(kept);
        for (layer, fill) in filled {
            if kept.contains(layer) {
                zone.filled.insert(layer, fill);
            }
        }
        zone.islands = islands
            .into_iter()
            .filter(|(l, _)| kept.contains(*l))
            .collect();
        zone.is_filled = is_filled;
    }
    if zone.island_removal_mode != IslandRemovalMode::Area {
        zone.min_island_area = lf_board::Zone::default().min_island_area;
    }
    if zone.is_rule_area {
        let fresh = crate::parse::zone::new_zone();
        zone.priority = fresh.priority;
        zone.teardrop_type = fresh.teardrop_type;
        zone.pad_connection = fresh.pad_connection;
        zone.zone_clearance = fresh.zone_clearance;
        zone.min_thickness = fresh.min_thickness;
        zone.is_filled = fresh.is_filled;
        zone.set_fill_mode(fresh.fill_mode());
        zone.thermal_relief_gap = fresh.thermal_relief_gap;
        zone.thermal_relief_spoke_width = fresh.thermal_relief_spoke_width;
        zone.corner_smoothing = fresh.corner_smoothing;
        zone.corner_radius = fresh.corner_radius;
        zone.island_removal_mode = fresh.island_removal_mode;
        zone.min_island_area = fresh.min_island_area;
        zone.hatch_thickness = fresh.hatch_thickness;
        zone.hatch_gap = fresh.hatch_gap;
        zone.hatch_orientation = fresh.hatch_orientation;
        zone.hatch_smoothing_level = fresh.hatch_smoothing_level;
        zone.hatch_smoothing_value = fresh.hatch_smoothing_value;
        zone.hatch_border_algorithm = fresh.hatch_border_algorithm;
        zone.hatch_hole_min_area = fresh.hatch_hole_min_area;
        zone.thieving = fresh.thieving;
        zone.layer_properties.clear();
        // The reader gives each layer an empty fill (`SetLayerSet`).
        zone.un_fill();
    }
}

/// The layer table as `formatBoardLayers` writes it and `parseLayer` reads it back.
fn normalise_layers(board: &mut Board) {
    let layers = &board.layers;
    let mut written = Vec::new();
    for id in layers.cu_stack() {
        written.push((id, layers.layer_type(id).show()));
    }
    for id in layers.tech_and_user_order() {
        let print_type = id >= PcbLayerId::USER_1
            && (id.is_copper()
                || matches!(layers.layer_type(id), LayerType::Front | LayerType::Back));
        let shown = if print_type {
            layers.layer_type(id).show()
        } else {
            "user"
        };
        written.push((id, shown));
    }
    let defs: Vec<(PcbLayerId, LayerDef)> = written
        .into_iter()
        .map(|(id, shown)| {
            let name = layers.layer_name(id);
            let def = LayerDef {
                name: id.name(),
                user_name: if name == id.name() {
                    String::new()
                } else {
                    name
                },
                layer_type: LayerType::parse(shown),
                visible: true,
            };
            (id, def)
        })
        .collect();
    // Only the written layers come back: a layer enabled but never written (Rescue, in the
    // table of a board whose file had no `layers`) is gone after a load.
    let mut table = LayerTable::empty();
    for (id, def) in defs {
        table.set_layer(id, def);
    }
    board.layers = table;
}

/// What the setup section changes on a save and a load:
///
/// - **Legacy via tenting.** `parseSetup` turns an old file's `viasonmask` plot parameter into
///   via tenting (`GetLegacyPlotViaOnMaskLayer`, parser.cpp), and `PCB_PLOT_PARAMS::Format`
///   never writes it, so it reads back unset.
/// - **The mark of legacy design settings** (`m_LegacyDesignSettingsLoaded`). Only the old
///   setup tokens set it, and a save writes none of them.
/// - **The default stackup.** `parseSetup` builds the default stackup for a board whose file
///   has no `stackup`. A file without a `setup` section never reaches that, but the saved file
///   has one, so the board reads back with the default stackup.
fn normalise_setup(board: &mut Board) {
    board.design_settings.plot_params.plot_via_on_mask_layer = None;
    board.design_settings.legacy.loaded = false;
    if !board.design_settings.has_stackup {
        let bds = &mut board.design_settings;
        let source = bds.stackup.clone();
        bds.stackup.items.clear();
        bds.stackup
            .build_default_stackup_list(&board.layers, bds.board_thickness, &source);
    }
}

/// `LSET::AllCuMask( count )`: front, the inner layers, back.
fn all_cu(count: usize) -> LayerSet {
    let mut set = LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]);
    for inner in 1..count.saturating_sub(1) {
        // In1.Cu is 4, and each inner layer two on from the last.
        set.set(PcbLayerId(2 + 2 * inner as i32));
    }
    set
}

/// Gives each teardrop zone the UUID a load of the saved file would, and keys it by that.
fn rekey_teardrops(board: &mut Board) {
    let mut order: Vec<ItemId> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .collect();
    let footprint_zones: Vec<ItemId> = order
        .iter()
        .filter_map(|id| match board.item(id) {
            Some(BoardItem::Footprint(fp)) => Some(fp.zones.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    order.extend(footprint_zones);

    let mut taken = BTreeSet::new();
    for old in order {
        let Some(BoardItem::Zone(zone)) = board.item(&old) else {
            continue;
        };
        if !zone.is_teardrop_area() {
            continue;
        }
        let mut uuid = Kiid::from_name(&teardrop_uuid_name(zone));
        while !taken.insert(uuid) {
            uuid.increment();
        }
        rekey(board, old, uuid);
    }
}

/// Moves the zone under `old` to the key `new`, with its UUID, wherever it is listed.
fn rekey(board: &mut Board, old: ItemId, new: Kiid) {
    if old == new {
        board.edit_item(&old, |item| {
            if let BoardItem::Zone(zone) = item {
                zone.uuid = Some(new);
            }
        });
        return;
    }
    if board.item(&new).is_some() {
        // Another item holds the key; KiCad would keep both under one UUID, which the arena
        // can't. Leave this zone where it is.
        return;
    }
    let position = board
        .children
        .iter()
        .position(|c| matches!(c, BoardChild::Item(i) if *i == old));
    let Some(mut item) = board.remove_item(&old) else {
        return;
    };
    if let BoardItem::Zone(zone) = &mut item {
        zone.uuid = Some(new);
    }
    if board.add_owned_item(new, item).is_err() {
        return;
    }
    if let Some(at) = position {
        board.children.insert(at, BoardChild::Item(new));
    }
    let holders: Vec<ItemId> = board
        .items()
        .filter(|(_, item)| {
            matches!(
                item,
                BoardItem::Footprint(_) | BoardItem::Group(_) | BoardItem::Generator(_)
            )
        })
        .map(|(id, _)| *id)
        .collect();
    for id in holders {
        board.edit_item(&id, |item| match item {
            BoardItem::Footprint(fp) => {
                for z in &mut fp.zones {
                    if *z == old {
                        *z = new;
                    }
                }
            }
            BoardItem::Group(group) => {
                for m in &mut group.members {
                    if *m == old {
                        *m = new;
                    }
                }
            }
            BoardItem::Generator(generator) => {
                for m in &mut generator.members {
                    if *m == old {
                        *m = new;
                    }
                }
            }
            _ => {}
        });
    }
}
