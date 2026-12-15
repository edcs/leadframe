// Ported from KiCad: pcbnew/pcb_shape.cpp (PCB_SHAPE::GetWidth, GetStroke), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (formatBoardLayers, formatLayers, the teardrop case of format( const ZONE* )), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseLayer, the `*.Cu` layer mask, the teardrop UUID loop in parseZONE) @ 2608f6001b
// Deliberate differences: KiCad has no such function; its save and load do these things one item at a time. Here they are gathered so a caller can tell what a save changes on purpose from what it would lose. Teardrop zones get their UUIDs in board-children order, then by footprint; a reader meets them in the written order, which differs only when two teardrops share a layer and every vertex.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board as saving it and reading it back would give it, item order aside.

use std::collections::BTreeSet;

use lf_board::{
    Board, BoardChild, BoardItem, ItemId, Kiid, LayerDef, LayerSet, LayerType, PcbLayerId, Stroke,
};

use crate::parse::zone::teardrop_uuid_name;

/// What a save and a load do to a board's model, besides putting its items in KiCad's order:
///
/// - **Stroke widths.** `PCB_SHAPE::GetWidth` clamps a negative width to 0, and `GetStroke`
///   uses it (pcb_shape.cpp:751-758, 1098-1102), so the writer writes 0 for the -1 a file can
///   hold. That covers shapes, text boxes and table cells, which are `PCB_SHAPE`s. Table
///   border and separator strokes are clamped too, because this writer writes them through the
///   same function.
/// - **Front and back copper.** `formatLayers` writes a pad on every board copper layer, or on
///   front and back copper alone, as `*.Cu` (pcb_io_kicad_sexpr.cpp:1925-1942), and the parser
///   reads `*.Cu` as all 32 copper layers (`m_layerMasks[ "*.Cu" ]`, parser.cpp:128).
/// - **Teardrop zones.** The writer leaves out a teardrop zone's UUID and name
///   (pcb_io_kicad_sexpr.cpp:3547-3551). The parser names no teardrop, and gives one without a
///   UUID `KIID::FromName` of its layer and outline, incremented past those taken
///   (parser.cpp:10486-10500). The zone's arena key moves to that UUID.
/// - **The layer table.** `formatBoardLayers` writes each enabled layer's type as
///   `LAYER::ShowType`, or `user` for a technical or user layer that isn't a copper, front or
///   back user layer, and writes its name from `GetLayerName`, which falls back to the
///   standard name; it writes no `hide` (pcb_io_kicad_sexpr.cpp:788-835). `parseLayer` reads
///   that back, so a nameless layer gets its standard name, `user` reads as undefined and every
///   layer is visible.
pub fn normalise_as_saved(board: &Board) -> Board {
    let mut board = board.clone();
    normalise_layers(&mut board);
    let cu_board = all_cu(board.layers.copper_layer_count());
    let fr_bk = LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]);
    let ids: Vec<ItemId> = board.items().map(|(id, _)| *id).collect();
    for id in &ids {
        match board.item_mut(id) {
            Some(BoardItem::Shape(shape)) => clamp(&mut shape.stroke),
            Some(BoardItem::TextBox(text_box)) => clamp(&mut text_box.shape.stroke),
            Some(BoardItem::Table(table)) => {
                clamp(&mut table.border_stroke);
                clamp(&mut table.separators_stroke);
                for cell in &mut table.cells {
                    clamp(&mut cell.text_box.shape.stroke);
                }
            }
            Some(BoardItem::Pad(pad)) => {
                let mask = pad.layer_set();
                let copper = mask.0 & cu_board.0;
                if copper == cu_board.0 || copper == fr_bk.0 {
                    pad.set_layer_set(LayerSet(mask.0 | LayerSet::all_cu_mask().0));
                }
            }
            Some(BoardItem::Zone(zone)) if zone.is_teardrop_area() => zone.name.clear(),
            _ => {}
        }
    }
    rekey_teardrops(&mut board);
    board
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
    for (id, def) in defs {
        board.layers.set_layer(id, def);
    }
}

fn clamp(stroke: &mut Stroke) {
    stroke.width = stroke.width.max(0);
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
        if let Some(BoardItem::Zone(zone)) = board.item_mut(&old) {
            zone.uuid = Some(new);
        }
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
    let ids: Vec<ItemId> = board.items().map(|(id, _)| *id).collect();
    for id in ids {
        match board.item_mut(&id) {
            Some(BoardItem::Footprint(fp)) => {
                for z in &mut fp.zones {
                    if *z == old {
                        *z = new;
                    }
                }
            }
            Some(BoardItem::Group(group)) => {
                for m in &mut group.members {
                    if *m == old {
                        *m = new;
                    }
                }
            }
            Some(BoardItem::Generator(generator)) => {
                for m in &mut generator.members {
                    if *m == old {
                        *m = new;
                    }
                }
            }
            _ => {}
        }
    }
}
