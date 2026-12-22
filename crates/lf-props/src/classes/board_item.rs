// Ported from KiCad: pcbnew/board_item.cpp (BOARD_ITEM_DESC), include/board_item.h (BOARD_ITEM::SetX, SetY, SetLayer, SetLocked), pcbnew/pcb_text.h (GetPosition, SetPosition), common/eda_shape.cpp (EDA_SHAPE::getPosition, setPosition), pcbnew/pcb_table.cpp (PCB_TABLE::GetPosition, SetPosition) @ 2608f6001b
// Deliberate differences: `Parent` is left out, as KiCad hides it from the panel (see desc_pending.toml). `Locked` reads and sets the item's own flag: KiCad's `IsLocked` also answers true inside a locked group, which the commands check on their own. A board here is never a footprint holder, so `Locked` always shows. The accessors cover every kind. A footprint's pad, shape, text, text box or point is read in the board frame, through the footprint's transform, and written back through its inverse. A footprint's `Position X` and `Position Y` set the footprint's own position only: its children follow in `footprint_children`, as `FOOTPRINT::SetPosition` moves them. A point and a target have no lock in the board file, so `Locked` reads false and a change is refused. A drill chart's position is its table's.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `BOARD_ITEM`'s properties: position, layer and lock.

use lf_board::{Board, BoardItem, EdaText, Footprint, ItemId, PcbLayerId, ShapeKind};
use lf_geom::{TransformTrs, Vector2I};

use crate::classes::eda_shape;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, as_text, coord_x, coord_y, with_x, with_y};

pub(crate) const CLASS: &str = "BOARD_ITEM";
pub(crate) const BASIC: &str = "Basic Properties";

/// The footprint that lists `id` among its children, if one does. The index also knows the
/// groups and generators that name an item, which aren't owners here, so only a footprint is
/// taken from what lists it.
pub(crate) fn owner_footprint<'a>(board: &'a Board, id: &ItemId) -> Option<&'a Footprint> {
    board
        .index()
        .listed_by(id)
        .iter()
        .find_map(|owner| match board.item(owner) {
            Some(BoardItem::Footprint(fp)) => Some(&**fp),
            _ => None,
        })
}

/// The transform of the footprint that holds `id`, which takes its library-frame values to the
/// board frame; `None` for an item that isn't a footprint's.
pub(crate) fn owner_transform(board: &Board, id: &ItemId) -> Option<TransformTrs> {
    owner_footprint(board, id).map(|fp| fp.transform)
}

/// `BOARD_ITEM::GetPosition`, in the board frame.
fn position(board: &Board, id: &ItemId, item: &BoardItem) -> Option<Vector2I> {
    let t = owner_transform(board, id);
    let at = |p: Vector2I| t.map_or(p, |t| t.apply(p));
    match item {
        BoardItem::Via(v) => Some(v.position),
        BoardItem::Pad(pad) => Some(pad.position(t.as_ref())),
        BoardItem::Text(text) => Some(match &t {
            Some(t) => text.fp_text_pos(t),
            None => text.text.pos,
        }),
        BoardItem::Field(field) => Some(match &t {
            Some(t) => field.text.fp_text_pos(t),
            None => field.text.text.pos,
        }),
        BoardItem::Shape(s) => eda_shape::position(s).map(at),
        BoardItem::TextBox(tb) => match tb.shape.kind {
            ShapeKind::Rectangle => Some(tb.board_rect(t.as_ref()).0),
            _ => eda_shape::position(&tb.shape).map(at),
        },
        BoardItem::Table(table) => Some(at(table.position())),
        BoardItem::DrillChart(chart) => Some(at(chart.table.position())),
        BoardItem::Footprint(fp) => Some(fp.position()),
        BoardItem::Point(point) => Some(point.position(t.as_ref())),
        BoardItem::Target(target) => Some(target.pos),
        BoardItem::Barcode(barcode) => Some(barcode.position(t.as_ref())),
        BoardItem::ReferenceImage(image) => Some(image.pos),
        BoardItem::Dimension(dim) => Some(dim.board_start(t.as_ref())),
        BoardItem::Generator(g) => crate::classes::pcb_generator::position(g),
        _ => None,
    }
}

/// Moves a text's cached glyphs by `delta`, a board-frame difference: the glyphs are kept in
/// the board frame, and `EDA_TEXT::SetTextPos` takes them along (`Offset`).
fn shift_cache(text: &mut EdaText, delta: Vector2I) {
    if delta == Vector2I::default() {
        return;
    }
    if let Some(cache) = &mut text.render_cache {
        for glyph in &mut cache.glyphs {
            glyph.for_each_point_mut(&mut |p| *p = *p + delta);
        }
    }
}

/// `BOARD_ITEM::SetPosition` from `from`, the item's board position now, to `p`: a via moves
/// both ends, which are one point; a pad keeps the library position the board one maps back to
/// (`PAD::SetPosition`); a text sets its position (in a footprint, the library one
/// the board position maps back to); a shape, text box or table moves by the difference, as
/// `move( aPos - getPosition() )` does. A text's glyphs move by the board-frame difference
/// whatever the footprint's turn, as `EDA_TEXT::SetTextPos` moves them.
fn set_position(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    from: Vector2I,
    p: Vector2I,
) -> Result<(), PropError> {
    let t = owner_transform(board, id);
    let delta = p - from;
    match item {
        BoardItem::Via(v) => {
            v.position = p;
            return Ok(());
        }
        BoardItem::Pad(pad) => {
            pad.set_position(p, t.as_ref());
            return Ok(());
        }
        BoardItem::Text(text) if t.is_some() => {
            text.fp_set_text_pos(&t.expect("a footprint"), p);
            shift_cache(&mut text.text, delta);
            return Ok(());
        }
        BoardItem::Field(field) => {
            match &t {
                Some(t) => field.text.fp_set_text_pos(t, p),
                None => field.text.text.pos = p,
            }
            shift_cache(&mut field.text.text, delta);
            return Ok(());
        }
        // `FOOTPRINT::SetPosition` moves the children too; `footprint_children` does that.
        BoardItem::Footprint(fp) => {
            fp.transform.translate = p;
            return Ok(());
        }
        BoardItem::Point(point) => {
            point.lib_pos = t.map_or(p, |t| t.inverse_apply(p));
            return Ok(());
        }
        BoardItem::Target(target) => {
            target.pos = p;
            return Ok(());
        }
        BoardItem::Barcode(barcode) => {
            barcode.set_position(t.as_ref(), p);
            return Ok(());
        }
        BoardItem::ReferenceImage(image) => {
            image.pos = p;
            return Ok(());
        }
        // `PCB_DIMENSION_BASE::SetPosition` is `SetStart`, with no `Update`.
        BoardItem::Dimension(dim) => {
            dim.set_board_start(t.as_ref(), p);
            return Ok(());
        }
        BoardItem::Generator(g) => return crate::classes::pcb_generator::set_position(g, p),
        BoardItem::DrillChart(chart) => {
            let mut table = BoardItem::Table(Box::new(chart.table.clone()));
            set_position(board, id, &mut table, from, p)?;
            if let BoardItem::Table(table) = table {
                chart.table = *table;
            }
            return Ok(());
        }
        _ => {}
    }
    // The move shifts a text box's glyphs by the library-frame offset; they are put back and
    // shifted by the board-frame one.
    let caches: Vec<_> = match &*item {
        BoardItem::TextBox(tb) => vec![tb.text.render_cache.clone()],
        BoardItem::Table(table) => table
            .cells
            .iter()
            .map(|c| c.text_box.text.render_cache.clone())
            .collect(),
        _ => Vec::new(),
    };
    let lib = |q: Vector2I| t.map_or(q, |t| t.inverse_apply(q));
    if !item.move_drawing_by(lib(p) - lib(from)) {
        return Err(unported(item));
    }
    match item {
        BoardItem::TextBox(tb) => {
            tb.text.render_cache = caches.into_iter().next().flatten();
            shift_cache(&mut tb.text, delta);
        }
        BoardItem::Table(table) => {
            for (cell, cache) in table.cells.iter_mut().zip(caches) {
                cell.text_box.text.render_cache = cache;
                shift_cache(&mut cell.text_box.text, delta);
            }
        }
        _ => {}
    }
    Ok(())
}

/// `BOARD_ITEM::GetLayer`: a via's is its start layer.
pub(crate) fn layer(item: &BoardItem) -> Option<PcbLayerId> {
    match item {
        BoardItem::Track(t) => Some(t.layer),
        BoardItem::Arc(a) => Some(a.track.layer),
        BoardItem::Via(v) => Some(v.layer()),
        BoardItem::Shape(s) => Some(s.layer),
        BoardItem::Text(t) => Some(t.layer),
        BoardItem::Field(f) => Some(f.text.layer),
        BoardItem::TextBox(tb) => Some(tb.shape.layer),
        BoardItem::Table(t) => Some(t.layer),
        BoardItem::DrillChart(c) => Some(c.table.layer),
        BoardItem::Footprint(fp) => Some(fp.layer),
        BoardItem::Zone(z) => Some(z.layer()),
        BoardItem::Point(p) => Some(p.layer),
        BoardItem::Target(t) => Some(t.layer),
        BoardItem::Barcode(b) => Some(b.layer),
        BoardItem::ReferenceImage(i) => Some(i.layer),
        BoardItem::Dimension(d) => Some(d.text.layer),
        BoardItem::Generator(g) => Some(g.layer),
        BoardItem::DrillMap(m) => Some(m.layer),
        _ => None,
    }
}

/// `BOARD_ITEM::SetLayer`; a table's cells follow it.
pub(crate) fn set_layer(item: &mut BoardItem, layer: PcbLayerId) -> Result<(), PropError> {
    match item {
        BoardItem::Track(t) => t.layer = layer,
        BoardItem::Arc(a) => a.track.layer = layer,
        BoardItem::Shape(s) => s.layer = layer,
        BoardItem::Text(t) => t.layer = layer,
        BoardItem::Field(f) => f.text.layer = layer,
        BoardItem::TextBox(tb) => tb.shape.layer = layer,
        BoardItem::Table(t) => t.set_layer(layer),
        BoardItem::DrillChart(c) => c.table.set_layer(layer),
        BoardItem::Point(p) => p.layer = layer,
        BoardItem::Target(t) => t.layer = layer,
        BoardItem::Barcode(b) => b.layer = layer,
        BoardItem::ReferenceImage(i) => i.layer = layer,
        BoardItem::Dimension(d) => d.text.layer = layer,
        BoardItem::DrillMap(m) => m.layer = layer,
        _ => return Err(unported(item)),
    }
    Ok(())
}

fn locked(item: &BoardItem) -> Option<bool> {
    match item {
        BoardItem::Track(t) => Some(t.locked),
        BoardItem::Arc(a) => Some(a.track.locked),
        BoardItem::Via(v) => Some(v.locked),
        BoardItem::Shape(s) => Some(s.locked),
        BoardItem::Text(t) => Some(t.locked),
        BoardItem::Field(f) => Some(f.text.locked),
        BoardItem::TextBox(tb) => Some(tb.locked),
        BoardItem::Table(t) => Some(t.locked),
        BoardItem::DrillChart(c) => Some(c.table.locked),
        BoardItem::Footprint(fp) => Some(fp.locked),
        BoardItem::Zone(z) => Some(z.locked),
        // The board file keeps no lock for a point or a target.
        BoardItem::Point(_) | BoardItem::Target(_) => Some(false),
        BoardItem::Barcode(b) => Some(b.locked),
        BoardItem::ReferenceImage(i) => Some(i.locked),
        BoardItem::Dimension(d) => Some(d.text.locked),
        BoardItem::Group(g) => Some(g.locked),
        BoardItem::Generator(g) => Some(g.locked),
        BoardItem::DrillMap(m) => Some(m.locked),
        _ => None,
    }
}

fn set_locked(item: &mut BoardItem, locked: bool) -> Result<(), PropError> {
    match item {
        BoardItem::Track(t) => t.locked = locked,
        BoardItem::Arc(a) => a.track.locked = locked,
        BoardItem::Via(v) => v.locked = locked,
        BoardItem::Shape(s) => s.locked = locked,
        BoardItem::Text(t) => t.locked = locked,
        BoardItem::Field(f) => f.text.locked = locked,
        BoardItem::TextBox(tb) => tb.locked = locked,
        BoardItem::Table(t) => t.locked = locked,
        BoardItem::DrillChart(c) => c.table.locked = locked,
        BoardItem::Footprint(fp) => fp.locked = locked,
        BoardItem::Zone(z) => z.locked = locked,
        BoardItem::Point(_) | BoardItem::Target(_) => {
            return Err(PropError::Unsupported(format!(
                "a {} has no lock in the board file",
                crate::registry::kind_name(item)
            )));
        }
        BoardItem::Barcode(b) => b.locked = locked,
        BoardItem::ReferenceImage(i) => i.locked = locked,
        BoardItem::Dimension(d) => d.text.locked = locked,
        BoardItem::Group(g) => g.locked = locked,
        BoardItem::Generator(g) => g.locked = locked,
        BoardItem::DrillMap(m) => m.locked = locked,
        _ => return Err(unported(item)),
    }
    Ok(())
}

pub(crate) fn unported(item: &BoardItem) -> PropError {
    PropError::Unsupported(format!(
        "{} properties aren't ported yet",
        crate::registry::kind_name(item)
    ))
}

/// A layer by its canonical name, one of the property's choices on this board
/// ([`PropertyDesc::choices_on`]) or the item's `current` layer, as the panel's choices allow
/// (`PCB_PROPERTIES_PANEL::updateLists`).
pub(crate) fn parse_layer(
    desc: &PropertyDesc,
    board: &Board,
    value: &PropValue,
    current: Option<PcbLayerId>,
) -> Result<PcbLayerId, PropError> {
    let name = as_text(desc, value)?;
    let layer = PcbLayerId::from_name(name)
        .ok_or_else(|| PropError::BadValue(format!("{}: no layer is named {name}", desc.name)))?;
    let choices = desc.choices_on(board, current);
    if choices.iter().any(|c| c == name) {
        return Ok(layer);
    }
    Err(PropError::BadValue(if !desc.choices.is_empty() {
        format!("{} takes one of {}", desc.name, choices.join(", "))
    } else if !board.layers.is_enabled(layer) {
        format!("{}: {name} isn't enabled on the board", desc.name)
    } else {
        format!("{}: {name} isn't a copper layer", desc.name)
    }))
}

pub(crate) fn layer_value(layer: Option<PcbLayerId>) -> PropValue {
    layer.map_or(PropValue::Unset, |l| PropValue::Text(l.name()))
}

fn get_x(board: &Board, id: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    position(board, id, item).map_or(PropValue::Unset, |p| coord_x(frame, p))
}

fn set_x(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let from = position(board, id, item).ok_or_else(|| unported(item))?;
    let p = with_x(&POSITION_X, frame, from, &v)?;
    set_position(board, id, item, from, p)
}

fn get_y(board: &Board, id: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    position(board, id, item).map_or(PropValue::Unset, |p| coord_y(frame, p))
}

fn set_y(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let from = position(board, id, item).ok_or_else(|| unported(item))?;
    let p = with_y(&POSITION_Y, frame, from, &v)?;
    set_position(board, id, item, from, p)
}

fn get_layer(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    layer_value(layer(item))
}

fn set_layer_prop(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = parse_layer(&LAYER, board, &v, layer(item))?;
    set_layer(item, layer)
}

fn get_locked(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    locked(item).map_or(PropValue::Unset, PropValue::Bool)
}

fn set_locked_prop(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let locked = as_bool(&LOCKED, &v)?;
    set_locked(item, locked)
}

pub static POSITION_X: PropertyDesc =
    PropertyDesc::new("Position X", BASIC, CLASS, PropType::Coord, get_x).with_set(set_x);
pub static POSITION_Y: PropertyDesc =
    PropertyDesc::new("Position Y", BASIC, CLASS, PropType::Coord, get_y).with_set(set_y);
pub static LAYER: PropertyDesc =
    PropertyDesc::new("Layer", BASIC, CLASS, PropType::Layer, get_layer).with_set(set_layer_prop);
pub static LOCKED: PropertyDesc =
    PropertyDesc::new("Locked", BASIC, CLASS, PropType::Bool, get_locked).with_set(set_locked_prop);

/// The properties `BOARD_ITEM_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&POSITION_X, &POSITION_Y, &LAYER, &LOCKED];

#[cfg(test)]
mod tests {
    use lf_board::Header;

    use super::*;
    use crate::registry::ported;

    /// What a layer property lists is what its setter takes, with or without a current layer
    /// the board doesn't enable.
    fn layer_choices_match_parse_layer(board: &Board) {
        let currents = [None, Some(PcbLayerId::IN1_CU), Some(PcbLayerId::F_CU)];
        let mut seen = 0;
        for desc in ported().filter(|d| d.ty == PropType::Layer) {
            seen += 1;
            for current in currents {
                let choices = desc.choices_on(board, current);
                for n in 0..64 {
                    let layer = PcbLayerId(n);
                    let accepted =
                        parse_layer(desc, board, &PropValue::Text(layer.name()), current).is_ok();
                    assert_eq!(
                        accepted,
                        choices.contains(&layer.name()),
                        "{} {} with current {current:?}",
                        desc.name,
                        layer.name()
                    );
                }
            }
        }
        assert!(seen > 5, "{seen}");
    }

    #[test]
    fn layer_choices_are_what_parse_layer_accepts() {
        layer_choices_match_parse_layer(&Board::new(Header {
            version: 20260101,
            generator: "test".into(),
            generator_version: None,
        }));
    }

    /// The same on a ten-layer board, where inner layers beyond the first two are enabled.
    #[test]
    fn layer_choices_are_what_the_setter_takes_on_a_ten_layer_board() {
        let path = format!(
            "{}/../../vendor/kicad/qa/data/pcbnew/issue25021/backdrill.kicad_pcb",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(path).expect("the board is in vendor/kicad");
        let board = lf_pcb_io::read_board(&text).expect("the board reads");
        assert_eq!(board.layers.copper_layer_count(), 10);
        layer_choices_match_parse_layer(&board);
    }
}
