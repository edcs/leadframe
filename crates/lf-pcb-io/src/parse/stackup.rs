// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseBoardStackup), common/gal/color4d.cpp (COLOR4D::SetFromHexString, ToColour) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children" and `skipCurrent` is a no-op on a child that is already a whole node. A `(thickness N x)` whose second value isn't `locked` is ignored; KiCad's lexer would let the stray token end the layer early. A bare value inside a stackup layer other than `addsublayer` is ignored, as in KiCad. A legacy colour string that doesn't parse as hex is kept as written (KiCad builds an unspecified colour from it).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `parseBoardStackup`.

use std::collections::HashSet;

use lf_board::board_stackup::DEFAULT_SOLDERMASK_OPACITY;
use lf_board::{
    Board, BoardStackupItem, BoardStackupItemType, DielectricModel, EdgeConnectorConstraints,
    PcbLayerId,
};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{bad, child_list, double, end, symbol, units};
use crate::reader::ReadError;

const S: &str = "stackup";

/// `MAX_STACKUP_ITEMS`: more than a 32-copper-layer board can have.
const MAX_STACKUP_ITEMS: usize = 128;

/// One value then `)`: `NextTok` + `NeedRIGHT`. Gives the value's node.
fn one_value<'a>(args: &'a [Node], what: &str) -> Result<&'a Node, ReadError> {
    match args.first() {
        Some(v) if !matches!(v, Node::List(_)) => {
            end(args, 1, S)?;
            Ok(v)
        }
        _ => Err(bad(S, format!("expecting a value for {what}"))),
    }
}

/// `NextTok` compared with `T_yes`.
fn is_yes(node: &Node) -> bool {
    matches!(node, Node::Symbol(s) if s == "yes")
}

/// The `#rrggbb` to `#RRGGBBAA` rewrite for colours written before opacity was stored.
fn legacy_color(name: &str, soldermask: bool) -> String {
    // `COLOR4D::SetFromHexString`.
    let trimmed = name.trim();
    if trimmed.len() < 7 || !trimmed.starts_with('#') {
        return name.to_string();
    }
    let digits: String = trimmed[1..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    if digits.is_empty() {
        return name.to_string();
    }
    let tmp = u64::from_str_radix(&digits, 16).unwrap_or(u64::MAX);
    // Eight digits carry an alpha, which `WithAlpha` replaces below.
    let (r, g, b) = if trimmed.len() >= 9 {
        ((tmp >> 24) & 0xFF, (tmp >> 16) & 0xFF, (tmp >> 8) & 0xFF)
    } else {
        ((tmp >> 16) & 0xFF, (tmp >> 8) & 0xFF, tmp & 0xFF)
    };
    // `color.WithAlpha( ... )` then `ToColour`: each channel is `x / 255.0 * 255 + 0.5`,
    // truncated.
    let channel = |v: f64| (v * 255.0 + 0.5) as u8;
    let alpha = if soldermask {
        DEFAULT_SOLDERMASK_OPACITY
    } else {
        1.0
    };
    format!(
        "#{:02X}{:02X}{:02X}{:02X}",
        channel(r as f64 / 255.0),
        channel(g as f64 / 255.0),
        channel(b as f64 / 255.0),
        channel(alpha)
    )
}

/// `parseBoardStackup`.
pub(crate) fn parse_board_stackup(
    node: &Node,
    board: &mut Board,
    ctx: &ReadContext,
) -> Result<(), ReadError> {
    let stackup = &mut board.design_settings.stackup;
    let mut dielectric_idx = 1;

    // Remove existing stack or we end up just appending to the existing stackup.
    stackup.items.clear();

    // Board appends in older versions could duplicate the whole stackup. Stop adding items once
    // a board layer id repeats; still parse the duplicates to keep the token stream consistent.
    let mut seen_brd_layers: HashSet<PcbLayerId> = HashSet::new();
    let mut duplicated_stackup = false;

    for child in node.children() {
        let (head, args) = child_list(child, S)?;

        if head != "layer" {
            match head {
                "copper_finish" => {
                    stackup.finish_type = symbol(args.first(), S, "a finish type")?;
                    end(args, 1, S)?;
                }
                "edge_plating" => stackup.edge_plating = is_yes(one_value(args, head)?),
                "dielectric_constraints" => {
                    stackup.has_dielectric_constraints = is_yes(one_value(args, head)?)
                }
                "edge_connector" => {
                    let v = one_value(args, head)?;
                    stackup.edge_connector_constraints = if is_yes(v) {
                        EdgeConnectorConstraints::InUse
                    } else if matches!(v, Node::Symbol(s) if s == "bevelled") {
                        EdgeConnectorConstraints::Bevelled
                    } else {
                        EdgeConnectorConstraints::None
                    };
                }
                // Legacy compatibility: just skip it.
                "castellated_pads" => {
                    one_value(args, head)?;
                }
                // Currently, skip this item if not defined, because the stackup def is a
                // moving target.
                _ => {}
            }
            continue;
        }

        let name = symbol(args.first(), S, "a layer name")?;

        // Match the canonical names that we write, not GetLayerID() because the user-name
        // matching could end up being the same as a canonical name and corrupt the stack.
        let layer_id = PcbLayerId::from_name(&name).unwrap_or(PcbLayerId::UNDEFINED);

        // Init the type.
        let type_ = if layer_id == PcbLayerId::F_SILKS || layer_id == PcbLayerId::B_SILKS {
            BoardStackupItemType::Silkscreen
        } else if layer_id == PcbLayerId::F_MASK || layer_id == PcbLayerId::B_MASK {
            BoardStackupItemType::SolderMask
        } else if layer_id == PcbLayerId::F_PASTE || layer_id == PcbLayerId::B_PASTE {
            BoardStackupItemType::SolderPaste
        } else if layer_id == PcbLayerId::UNDEFINED {
            BoardStackupItemType::Dielectric
        } else if layer_id.0 & 1 == 0 {
            BoardStackupItemType::Copper
        } else {
            BoardStackupItemType::Undefined
        };

        if layer_id != PcbLayerId::UNDEFINED && !seen_brd_layers.insert(layer_id) {
            duplicated_stackup = true;
        }

        if type_ == BoardStackupItemType::Undefined {
            return Err(bad(S, "expecting layer_name"));
        }

        let mut item = BoardStackupItem::new(type_);
        item.layer_id = layer_id;
        if type_ == BoardStackupItemType::Dielectric {
            item.dielectric_layer_id = dielectric_idx;
            dielectric_idx += 1;
        }
        // A 32-copper-layer board has at most 69 stackup items (32 copper + 31 dielectric +
        // 6 mask/paste/silk). Anything far beyond that indicates a corrupted file. Parse the
        // item so tokens are consumed correctly, but don't keep it.
        let keep = !duplicated_stackup && stackup.items.len() < MAX_STACKUP_ITEMS;

        let mut sublayer_idx = 0usize; // sublayer 0 is always existing (main sublayer)
        for part in &args[1..] {
            if matches!(part, Node::Symbol(s) if s == "addsublayer") {
                // Prepare reading the next sublayer description.
                sublayer_idx += 1;
                item.add_dielectric_prms(sublayer_idx);
                continue;
            }
            if !matches!(part, Node::List(_)) {
                continue;
            }
            let (phead, pargs) = child_list(part, S)?;
            match phead {
                "type" => {
                    item.type_name = symbol(pargs.first(), S, "a type")?;
                    end(pargs, 1, S)?;
                }
                "thickness" => {
                    item.set_thickness(units(pargs.first(), S, "thickness")?, sublayer_idx);
                    if matches!(pargs.get(1), Some(Node::Symbol(s)) if s == "locked") {
                        // Dielectric thickness can be locked (for impedance controlled layers).
                        if type_ == BoardStackupItemType::Dielectric {
                            item.set_thickness_locked(true, sublayer_idx);
                        }
                        end(pargs, 2, S)?;
                    }
                }
                "material" => {
                    item.set_material(&symbol(pargs.first(), S, "a material")?, sublayer_idx);
                    end(pargs, 1, S)?;
                }
                "epsilon_r" => {
                    item.set_epsilon_r(double(pargs.first(), S, "epsilon_r")?, sublayer_idx);
                    end(pargs, 1, S)?;
                }
                "loss_tangent" => {
                    item.set_loss_tangent(double(pargs.first(), S, "loss_tangent")?, sublayer_idx);
                    end(pargs, 1, S)?;
                }
                "spec_frequency" => {
                    item.set_spec_freq(double(pargs.first(), S, "spec_frequency")?, sublayer_idx);
                    end(pargs, 1, S)?;
                }
                "dielectric_model" => {
                    let model = match pargs.first() {
                        Some(Node::Symbol(s)) if s == "constant" => DielectricModel::Constant,
                        Some(Node::Symbol(s)) if s == "djordjevic_sarkar" => {
                            DielectricModel::DjordjevicSarkar
                        }
                        _ => return Err(bad(S, "expecting constant or djordjevic_sarkar")),
                    };
                    item.set_dielectric_model(model, sublayer_idx);
                    end(pargs, 1, S)?;
                }
                "color" => {
                    let mut color = symbol(pargs.first(), S, "a colour")?;
                    // Older versions didn't store opacity with custom colors.
                    if color.starts_with('#') && ctx.version < 20210824 {
                        color =
                            legacy_color(&color, item.type_ == BoardStackupItemType::SolderMask);
                    }
                    item.set_color(&color, sublayer_idx);
                    end(pargs, 1, S)?;
                }
                // Currently, skip this item if not defined, because the stackup def is a
                // moving target.
                _ => {}
            }
        }

        if keep {
            stackup.items.push(item);
        }
    }

    // Success.
    board.design_settings.has_stackup = true;
    Ok(())
}
