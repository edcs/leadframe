// Ported from KiCad: pcbnew/board_connected_item.cpp (BOARD_CONNECTED_ITEM_DESC, BOARD_CONNECTED_ITEM::SetNetCode, GetNetname) @ 2608f6001b
// Deliberate differences: a text box shows the property, as KiCad does, but no net can be set on it. The net is read and set by name, since items hold their net's name; the empty name is no net. Setting a name the board has no net for is refused with `PropError::UnknownNet`, which the command maps: it refuses the change, or adds the net and sets it again. The net-class aliases KiCad hides from the panel and the teardrop properties are left out (see desc_pending.toml).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `BOARD_CONNECTED_ITEM`'s properties: its copper layer and its net.

use lf_board::{Board, BoardItem, ItemId};

use crate::classes::board_item::{BASIC, layer, layer_value, parse_layer, set_layer};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_text};

const CLASS: &str = "BOARD_CONNECTED_ITEM";

fn get_layer(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    layer_value(layer(item))
}

/// `BOARD_CONNECTED_ITEM::SetLayer`, from the copper layers the panel offers.
fn set_layer_prop(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = parse_layer(
        &LAYER,
        board,
        &v,
        true,
        crate::classes::board_item::layer(item),
    )?;
    set_layer(item, layer)
}

/// `GetNetname`, with no net as the empty name.
fn get_net(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    PropValue::Text(item.net().unwrap_or_default().to_string())
}

/// `SetNetCode`, by name: a net the board has, or none.
fn set_net(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let name = as_text(&NET, &v)?;
    if !name.is_empty() && matches!(item, BoardItem::TextBox(_)) {
        return Err(PropError::Unsupported(
            "a text box has no net in the board model".into(),
        ));
    }
    if !name.is_empty() && board.find_net(name).is_none() {
        return Err(PropError::UnknownNet(name.to_string()));
    }
    item.set_net((!name.is_empty()).then(|| name.to_string()));
    Ok(())
}

/// Replaces `BOARD_ITEM`'s `Layer`, with copper layers for its choices.
pub static LAYER: PropertyDesc =
    PropertyDesc::new("Layer", BASIC, CLASS, PropType::Layer, get_layer)
        .with_set(set_layer_prop)
        .with_copper_layers();
pub static NET: PropertyDesc =
    PropertyDesc::new("Net", BASIC, CLASS, PropType::Net, get_net).with_set(set_net);

/// The properties `BOARD_CONNECTED_ITEM_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&LAYER, &NET];
