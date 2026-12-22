// Ported from KiCad: pcbnew/board_stackup_manager/board_stackup.cpp (BOARD_STACKUP::FormatBoardStackup) @ 717864d
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `(stackup ...)` block of `setup`.

use lf_board::board_stackup::{NOT_SPECIFIED, is_prm_specified};
use lf_board::{BoardStackup, BoardStackupItem, BoardStackupItemType, DielectricModel, PcbLayerId};
use lf_geom::format_double;
use lf_sexpr::Node;

use super::header::{boolean, list, num, sym, text};

/// `FormatBoardStackup`: nothing for an empty stackup.
pub(crate) fn format_board_stackup(stackup: &BoardStackup) -> Option<Node> {
    // Board stackup is the ordered list from top to bottom of physical layers and substrate
    // used to build the board.
    if stackup.items.is_empty() {
        return None;
    }
    let mut items = vec![sym("stackup")];

    // Note: unspecified parameters are not stored in file.
    for item in &stackup.items {
        let layer_name = if item.layer_id == PcbLayerId::UNDEFINED {
            format!("dielectric {}", item.dielectric_layer_id)
        } else {
            item.layer_id.name()
        };
        let mut layer = vec![
            sym("layer"),
            text(&layer_name),
            list("type", vec![text(&item.type_name)]),
        ];

        // The reader rebuilds omitted values from a default item, so only differing ones need
        // writing.
        let mut defaults = BoardStackupItem::new(item.type_);
        for idx in 1..item.sublayers_count() {
            defaults.add_dielectric_prms(idx);
        }

        // Output other parameters (in sub layer list there is at least one item).
        for idx in 0..item.sublayers_count() {
            if idx > 0 {
                // Not for the main (first) layer.
                layer.push(sym("addsublayer"));
            }
            if item.is_color_editable() && is_prm_specified(item.color(idx)) {
                layer.push(list("color", vec![text(item.color(idx))]));
            }
            if item.is_thickness_editable() {
                let mut t = vec![num(item.thickness(idx))];
                if item.type_ == BoardStackupItemType::Dielectric && item.is_thickness_locked(idx) {
                    t.push(sym("locked"));
                }
                layer.push(list("thickness", t));
            }
            let has_material = item.has_material_value(idx);
            if has_material {
                layer.push(list("material", vec![text(item.material(idx))]));
            } else if defaults.has_material_value(idx) {
                layer.push(list("material", vec![text(NOT_SPECIFIED)]));
            }
            if item.has_epsilon_r_value()
                && (has_material || item.epsilon_r(idx) != defaults.epsilon_r(idx))
            {
                layer.push(list(
                    "epsilon_r",
                    vec![Node::Number(format_double(item.epsilon_r(idx)))],
                ));
            }
            if item.has_loss_tangent_value()
                && (has_material || item.loss_tangent(idx) != defaults.loss_tangent(idx))
            {
                layer.push(list(
                    "loss_tangent",
                    vec![Node::Number(format_double(item.loss_tangent(idx)))],
                ));
            }
            if item.has_spec_freq_value() {
                if has_material || item.spec_freq(idx) != defaults.spec_freq(idx) {
                    layer.push(list(
                        "spec_frequency",
                        vec![Node::Number(format_double(item.spec_freq(idx)))],
                    ));
                }
                if has_material || item.dielectric_model(idx) != defaults.dielectric_model(idx) {
                    let model = if item.dielectric_model(idx) == DielectricModel::DjordjevicSarkar {
                        "djordjevic_sarkar"
                    } else {
                        "constant"
                    };
                    layer.push(list("dielectric_model", vec![sym(model)]));
                }
            }
        }
        items.push(Node::List(layer));
    }

    // Other infos about board, related to layers and other fabrication specifications.
    if is_prm_specified(&stackup.finish_type) {
        items.push(list("copper_finish", vec![text(&stackup.finish_type)]));
    }
    items.push(boolean(
        "dielectric_constraints",
        stackup.has_dielectric_constraints,
    ));

    if stackup.edge_connector_constraints as i32 > 0 {
        let v = if stackup.edge_connector_constraints as i32 > 1 {
            "bevelled"
        } else {
            "yes"
        };
        items.push(list("edge_connector", vec![sym(v)]));
    }
    if stackup.edge_plating {
        items.push(boolean("edge_plating", true));
    }
    Some(Node::List(items))
}
