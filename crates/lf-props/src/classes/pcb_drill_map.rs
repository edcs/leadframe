// Ported from KiCad: pcbnew/pcb_drill_map.cpp (PCB_DRILL_MAP_DESC, PCB_DRILL_MAP::SetLayerProp), pcbnew/widgets/pcb_properties_panel.cpp (updateLists: the drill map's layer choices), pcbnew/pcb_drill_map.h (SetOffsetX, GetOffsetX, SetOffsetY, GetOffsetY, SetSymbolSize, GetSymbolSize, SetSpanChoice, GetSpanChoice, SetOutlineSlots, GetOutlineSlots, SetGuideCross, GetGuideCross) @ 97647cd
// Deliberate differences: `Hole Span`'s choices are the board's drill spans, which the panel fills in from the stackup; here it reads as the index of the map's span among the board's (-1 for every span), and a change is refused until board-wide tools come. `Offset X` and `Offset Y` are relative coordinates (`REL_X_COORD`, `REL_Y_COORD`): a frame that turns the Y axis up turns the Y offset's sign, and no origin is subtracted.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_DRILL_MAP`'s properties, and the drill map table.

use lf_board::{Board, BoardItem, DrillMap, ItemId, PcbLayerId, is_documentation_layer};
use lf_geom::Vector2I;

use crate::classes::board_item;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::{PointMm, ResolvedFrame};
use crate::value::{PropValue, as_bool, as_number, as_text, length, size_iu};

const CLASS: &str = "PCB_DRILL_MAP";
const GROUP: &str = "Drill Map Properties";
use board_item::BASIC;
/// Who brings a change of `Hole Span`.
pub const HOLE_SPAN_OWNER: &str = "board-wide tools";

fn read(item: &BoardItem, f: impl FnOnce(&DrillMap) -> PropValue) -> PropValue {
    match item {
        BoardItem::DrillMap(m) => f(m),
        _ => PropValue::Unset,
    }
}

fn map_mut(item: &mut BoardItem) -> Result<&mut DrillMap, PropError> {
    match item {
        BoardItem::DrillMap(m) => Ok(m),
        _ => Err(board_item::unported(item)),
    }
}

/// A relative board vector in the frame: the frame's axes, with no origin.
fn rel_to_frame(frame: &ResolvedFrame, d: Vector2I) -> PointMm {
    let p = frame.to_frame(d);
    let o = frame.to_frame(Vector2I::default());
    PointMm {
        x: p.x - o.x,
        y: p.y - o.y,
    }
}

/// The board vector for a relative frame vector: the inverse of [`rel_to_frame`].
fn rel_from_frame(
    desc: &PropertyDesc,
    frame: &ResolvedFrame,
    d: PointMm,
) -> Result<Vector2I, PropError> {
    let o = frame.to_frame(Vector2I::default());
    frame
        .from_frame(PointMm {
            x: o.x + d.x,
            y: o.y + d.y,
        })
        .map_err(|e| PropError::BadValue(format!("{}: {e}", desc.name)))
}

fn get_offset_x(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    read(item, |m| PropValue::Number(rel_to_frame(frame, m.offset).x))
}

fn set_offset_x(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let map = map_mut(item)?;
    let mut d = rel_to_frame(frame, map.offset);
    d.x = as_number(&OFFSET_X, &v)?;
    map.offset.x = rel_from_frame(&OFFSET_X, frame, d)?.x;
    Ok(())
}

fn get_offset_y(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    read(item, |m| PropValue::Number(rel_to_frame(frame, m.offset).y))
}

fn set_offset_y(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let map = map_mut(item)?;
    let mut d = rel_to_frame(frame, map.offset);
    d.y = as_number(&OFFSET_Y, &v)?;
    map.offset.y = rel_from_frame(&OFFSET_Y, frame, d)?.y;
    Ok(())
}

/// `PCB_DRILL_MAP::SetLayerProp`: a layer that isn't a documentation layer is ignored and the
/// map stays where it is, as when the panel sets a mixed selection's layer on each item in
/// turn, so a track and a map given `F.Cu` move the track alone. A documentation layer must be
/// one of the choices.
fn set_layer_prop(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let current = match item {
        BoardItem::DrillMap(m) => Some(m.layer),
        _ => None,
    };
    let name = as_text(&LAYER, &v)?;
    if PcbLayerId::from_name(name).is_some_and(|l| !is_documentation_layer(l)) {
        return Ok(());
    }
    let layer = board_item::parse_layer(&LAYER, board, &v, current)?;
    map_mut(item)?.layer = layer;
    Ok(())
}

/// The Layer property is writable only while the board enables a documentation layer.
fn has_doc_layer(board: &Board, _: &ItemId, _: &BoardItem) -> bool {
    board.layers.iter().any(|(l, _)| is_documentation_layer(l))
}

fn get_symbol_size(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |m| length(m.symbol_size))
}

fn set_symbol_size(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let size = size_iu(&SYMBOL_SIZE, &v)?;
    map_mut(item)?.set_symbol_size(size);
    Ok(())
}

/// `GetSpanChoice`.
fn get_hole_span(board: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |m| {
        PropValue::Number(f64::from(m.span_choice(Some(board))))
    })
}

fn set_hole_span(
    _: &Board,
    _: &ItemId,
    _: &mut BoardItem,
    _: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    Err(PropError::Unsupported(format!(
        "choosing a drill map's hole span waits for {HOLE_SPAN_OWNER}"
    )))
}

fn get_outline_slots(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |m| PropValue::Bool(m.outline_slots))
}

fn set_outline_slots(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&OUTLINE_SLOTS, &v)?;
    map_mut(item)?.outline_slots = on;
    Ok(())
}

fn get_guide_cross(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |m| PropValue::Bool(m.guide_cross))
}

fn set_guide_cross(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&GUIDE_CROSS, &v)?;
    map_mut(item)?.guide_cross = on;
    Ok(())
}

/// Replaces `BOARD_ITEM`'s `Layer`, with the documentation layers for its choices.
pub static LAYER: PropertyDesc = PropertyDesc::new(
    "Layer",
    BASIC,
    CLASS,
    PropType::Layer,
    board_item::get_layer,
)
.with_set(set_layer_prop)
.with_writable(has_doc_layer)
.with_documentation_layers();
pub static OFFSET_X: PropertyDesc =
    PropertyDesc::new("Offset X", GROUP, CLASS, PropType::Coord, get_offset_x)
        .with_set(set_offset_x);
pub static OFFSET_Y: PropertyDesc =
    PropertyDesc::new("Offset Y", GROUP, CLASS, PropType::Coord, get_offset_y)
        .with_set(set_offset_y);
pub static SYMBOL_SIZE: PropertyDesc = PropertyDesc::new(
    "Symbol Size",
    GROUP,
    CLASS,
    PropType::Length,
    get_symbol_size,
)
.with_set(set_symbol_size);
pub static HOLE_SPAN: PropertyDesc =
    PropertyDesc::new("Hole Span", GROUP, CLASS, PropType::Int, get_hole_span)
        .with_set(set_hole_span);
pub static OUTLINE_SLOTS: PropertyDesc = PropertyDesc::new(
    "Outline Slots",
    GROUP,
    CLASS,
    PropType::Bool,
    get_outline_slots,
)
.with_set(set_outline_slots);
pub static GUIDE_CROSS: PropertyDesc =
    PropertyDesc::new("Guide Cross", GROUP, CLASS, PropType::Bool, get_guide_cross)
        .with_set(set_guide_cross);

/// The properties `PCB_DRILL_MAP_DESC` registers, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &OFFSET_X,
    &OFFSET_Y,
    &SYMBOL_SIZE,
    &LAYER,
    &HOLE_SPAN,
    &OUTLINE_SLOTS,
    &GUIDE_CROSS,
];

/// A drill map's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::LOCKED,
    &LAYER,
    &OFFSET_X,
    &OFFSET_Y,
    &SYMBOL_SIZE,
    &HOLE_SPAN,
    &OUTLINE_SLOTS,
    &GUIDE_CROSS,
];

#[cfg(test)]
mod tests {
    use lf_board::{BoardItem, ItemId, LayerSet};

    use super::*;

    fn kitchen_sink() -> (Board, ItemId) {
        let path = format!(
            "{}/../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(path).expect("the board is in vendor/kicad");
        let board = lf_pcb_io::read_board(&text).expect("the board reads");
        let id = board
            .items()
            .find(|(_, item)| matches!(item, BoardItem::DrillMap(_)))
            .map(|(id, _)| *id)
            .expect("the board has a drill map");
        (board, id)
    }

    fn map_layer(board: &Board, id: &ItemId) -> PcbLayerId {
        match board.item(id) {
            Some(BoardItem::DrillMap(m)) => m.layer,
            _ => panic!("not a drill map"),
        }
    }

    /// After KiCad's `MapLayerPropertyKeepsTheMapOnADocumentationLayer` (test_drill_chart.cpp):
    /// the choices are documentation layers and include the map's own, a copper layer is
    /// ignored, a documentation layer is taken, and with none enabled the layer is read-only.
    #[test]
    fn the_layer_keeps_a_map_on_a_documentation_layer() {
        let (mut board, id) = kitchen_sink();
        let own = map_layer(&board, &id);
        let choices = LAYER.choices_on(&board, Some(own));
        assert!(choices.contains(&own.name()), "{choices:?}");
        for name in &choices {
            let layer = PcbLayerId::from_name(name).unwrap();
            assert!(is_documentation_layer(layer), "{name}");
        }

        let frame = crate::frame::Frame::default().resolve(&board);
        let mut item = board.item(&id).unwrap().clone();
        // A copper layer is ignored: the map stays on its layer.
        let copper = PropValue::Text(PcbLayerId::F_CU.name());
        LAYER.apply(&board, &id, &mut item, copper, &frame).unwrap();
        assert!(matches!(&item, BoardItem::DrillMap(m) if m.layer == own));
        let fab = PropValue::Text(PcbLayerId::F_FAB.name());
        LAYER.apply(&board, &id, &mut item, fab, &frame).unwrap();
        assert!(matches!(&item, BoardItem::DrillMap(m) if m.layer == PcbLayerId::F_FAB));

        let enabled: Vec<PcbLayerId> = board.layers.iter().map(|(l, _)| l).collect();
        let kept: LayerSet = enabled
            .into_iter()
            .filter(|l| !is_documentation_layer(*l))
            .collect();
        board.layers.set_enabled_layers(kept);
        let item = board.item(&id).unwrap();
        assert!(!LAYER.is_writable(&board, &id, item));
    }
}
