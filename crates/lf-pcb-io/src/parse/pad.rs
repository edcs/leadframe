// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePAD, parsePAD_option, parsePAD_primitives, parsePadstack) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A pad's footprint is passed as its transform at the time the pad is read (`None` for a pad read on its own), as the pad doesn't point at its footprint. A net is kept by name; a legacy net number whose name doesn't match the name after it gives no net, as KiCad's orphaned net writes none. An unknown token inside a padstack layer is skipped with its whole list, where KiCad's lexer skips the token alone and reads on inside that list. It also reads `transport_lib_at` and `transport_zone_layers`, which only text for a replica holds and KiCad doesn't know.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `pad`: a footprint's pad.

use lf_board::padstack::{
    CustomShapeZoneMode, DrillShape, PadPrimitive, PadShape, PadstackMode,
    RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT, RECT_CHAMFER_TOP_LEFT,
    RECT_CHAMFER_TOP_RIGHT, RECT_NO_CHAMFER, zone_connection_from_int,
};
use lf_board::pcb_track::is_copper_layer;
use lf_board::{
    Pad, PadAttrib, PadProp, PadSimElectricalType, Padstack, PcbLayerId, ZoneLayerOverride,
};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, mm_to_iu};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{atom, bad, child_list, double, end, int, symbol_or_number, units};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layers_as_mask, parse_custom_property, parse_uuid,
};
use super::pcb_shape::{Parent, parse_pcb_shape};
use super::pcb_track::{
    parse_front_back_opt_bool, parse_post_machining, parse_secondary_drill,
    parse_teardrop_parameters, parse_transport_zone_layers,
};
use crate::parse::header::convert_to_new_overbar_notation;
use crate::reader::ReadError;

const S: &str = "pad";

/// The version up to which a margin or clearance of 0 meant "inherit".
const LAST_ZERO_MEANS_INHERIT: u32 = 20240201;

/// `PAD_SHAPE` from its token.
fn pad_shape(token: Option<&Node>) -> Result<PadShape, ReadError> {
    match token.and_then(atom) {
        Some("circle") => Ok(PadShape::Circle),
        Some("rect") => Ok(PadShape::Rectangle),
        Some("oval") => Ok(PadShape::Oval),
        Some("trapezoid") => Ok(PadShape::Trapezoid),
        // ROUNDRECT, or CHAMFERED_RECT if chamfer parameters come later.
        Some("roundrect") => Ok(PadShape::RoundRect),
        Some("custom") => Ok(PadShape::Custom),
        _ => Err(bad(
            S,
            "expecting circle, rectangle, roundrect, oval, trapezoid or custom",
        )),
    }
}

/// The `(chamfer ...)` corner list as `RECT_CHAMFER_POSITIONS` bits.
fn chamfer_positions(args: &[Node]) -> Result<i32, ReadError> {
    let mut chamfers = RECT_NO_CHAMFER;
    for arg in args {
        chamfers |= match atom(arg) {
            Some("top_left") => RECT_CHAMFER_TOP_LEFT,
            Some("top_right") => RECT_CHAMFER_TOP_RIGHT,
            Some("bottom_left") => RECT_CHAMFER_BOTTOM_LEFT,
            Some("bottom_right") => RECT_CHAMFER_BOTTOM_RIGHT,
            _ => {
                return Err(bad(
                    S,
                    "expecting chamfer_top_left chamfer_top_right chamfer_bottom_left or chamfer_bottom_right",
                ));
            }
        };
    }
    Ok(chamfers)
}

/// The two values of `(size w h)`, `(rect_delta dx dy)` or `(offset x y)`.
fn pair(args: &[Node], x_what: &str, y_what: &str) -> Result<Vector2I, ReadError> {
    let x = units(args.first(), S, x_what)?;
    let y = units(args.get(1), S, y_what)?;
    end(args, 2, S)?;
    Ok(Vector2I::new(x, y))
}

/// `parsePAD`: a pad of a footprint placed by `fp`.
pub(crate) fn parse_pad(
    node: &Node,
    ctx: &mut ReadContext,
    fp: Option<&TransformTrs>,
) -> Result<Pad, ReadError> {
    let mut pad = Pad::default();
    let args = node.children();

    pad.number = symbol_or_number(args.first(), S, "pad number")?;

    // All pre-padstack tokens go into the F_Cu layer. For a normal padstack that is all
    // there is; the other layers of a complex one come from `(padstack ...)`.
    match args.get(1).and_then(atom) {
        Some("thru_hole") => {
            pad.set_attribute(PadAttrib::Pth);
            // The drill token is usually missing if 0 drill size is specified. Emulate it
            // using 1 nm drill size to avoid errors.
            pad.set_drill_size(Vector2I::new(1, 1), fp);
        }
        Some("smd") => pad.set_attribute(PadAttrib::Smd),
        Some("connect") => pad.set_attribute(PadAttrib::Conn),
        Some("non_component") => pad.set_attribute(PadAttrib::NonComponent),
        Some("np_thru_hole") => pad.set_attribute(PadAttrib::Npth),
        _ => {
            return Err(bad(
                S,
                "expecting thru_hole, smd, connect, non_component, or np_thru_hole",
            ));
        }
    }

    let shape = pad_shape(args.get(2))?;
    pad.padstack.set_shape(shape, PcbLayerId::F_CU);

    let mut found_net = false;
    let mut thermal_angle_override: Option<EdaAngle> = None;

    for child in args.iter().skip(3) {
        // Pad locking is now a session preference.
        if matches!(child, Node::Symbol(s) if s == "locked") {
            continue;
        }
        let (head, a) = child_list(child, S)?;
        match head {
            "size" => {
                let size = pair(a, "width value", "height value")?;
                pad.padstack.set_size(size, PcbLayerId::F_CU);
            }
            "at" => {
                let x = units(a.first(), S, "X coordinate")?;
                let y = units(a.get(1), S, "Y coordinate")?;
                pad.set_fp_relative_position(Vector2I::new(x, y), fp);
                // The pad angle in the file is a board-frame value. If it is missing, the pad
                // is axis aligned whatever the footprint's orientation.
                match a.get(2) {
                    Some(Node::Number(_)) => {
                        let angle = double(a.get(2), S, "pad angle")?;
                        end(a, 3, S)?;
                        pad.set_orientation(EdaAngle(angle), fp);
                    }
                    None => pad.set_orientation(EdaAngle::ANGLE_0, fp),
                    Some(_) => return Err(bad(S, "expecting ) or angle value")),
                }
            }
            "rect_delta" => {
                let delta = pair(a, "rectangle delta width", "rectangle delta height")?;
                *pad.padstack.trapezoid_delta_size_mut(PcbLayerId::F_CU) = delta;
            }
            "drill" => parse_drill(a, &mut pad, fp)?,
            "backdrill" => parse_secondary_drill(
                a,
                &mut pad.padstack.secondary_drill,
                ctx,
                S,
                "backdrill size",
            )?,
            "tertiary_drill" => parse_secondary_drill(
                a,
                &mut pad.padstack.tertiary_drill,
                ctx,
                S,
                "tertiary drill size",
            )?,
            "layers" => {
                let mask = parse_board_item_layers_as_mask(a, S)?;
                pad.set_layer_set(mask);
            }
            "net" => {
                found_net = true;
                pad.net = parse_pad_net(a, ctx)?;
            }
            "pinfunction" => {
                pad.pin_function = symbol_or_number(a.first(), S, "pin function")?;
                end(a, 1, S)?;
            }
            "pintype" => {
                pad.pin_type = symbol_or_number(a.first(), S, "pin type")?;
                end(a, 1, S)?;
            }
            "sim_electrical_type" => {
                pad.sim_electrical_type = match a.first().and_then(atom) {
                    Some("source") => PadSimElectricalType::Source,
                    Some("sink") => PadSimElectricalType::Sink,
                    _ => return Err(bad(S, "expecting sink or source")),
                };
                end(a, 1, S)?;
            }
            "die_length" => {
                pad.length_pad_to_die = units(a.first(), S, "die_length")?;
                end(a, 1, S)?;
            }
            // A time from 20250926 on, which reads with the same scale.
            "die_delay" => {
                pad.delay_pad_to_die = units(a.first(), S, "die_delay")?;
                end(a, 1, S)?;
            }
            "solder_mask_margin" => {
                let v = units(a.first(), S, "local solder mask margin value")?;
                end(a, 1, S)?;
                pad.set_local_solder_mask_margin(inherit_zero(v, ctx.version));
            }
            "solder_paste_margin" => {
                let v = units(a.first(), S, "local solder paste margin value")?;
                end(a, 1, S)?;
                pad.set_local_solder_paste_margin(inherit_zero(v, ctx.version));
            }
            "solder_paste_margin_ratio" => {
                let v = double(a.first(), S, "local solder paste margin ratio value")?;
                end(a, 1, S)?;
                // In pre-9.0 files "0" meant inherit.
                let ratio = if ctx.version <= LAST_ZERO_MEANS_INHERIT && v == 0.0 {
                    None
                } else {
                    Some(v)
                };
                pad.set_local_solder_paste_margin_ratio(ratio);
            }
            "clearance" => {
                let v = units(a.first(), S, "local clearance value")?;
                end(a, 1, S)?;
                *pad.padstack.clearance_mut(PcbLayerId::F_CU) = inherit_zero(v, ctx.version);
            }
            "teardrops" => parse_teardrop_parameters(a, &mut pad.teardrop, S)?,
            "zone_connect" => {
                let v = int(a.first(), S, "zone connection value")?;
                end(a, 1, S)?;
                *pad.padstack.zone_connection_mut(PcbLayerId::F_CU) = Some(v);
            }
            // `thermal_width` is the legacy token.
            "thermal_width" | "thermal_bridge_width" => {
                let v = units(a.first(), S, head)?;
                end(a, 1, S)?;
                *pad.padstack.thermal_spoke_width_mut(PcbLayerId::F_CU) = Some(v);
            }
            "thermal_bridge_angle" => {
                thermal_angle_override =
                    Some(EdaAngle(double(a.first(), S, "thermal spoke angle")?));
                end(a, 1, S)?;
            }
            "thermal_gap" => {
                let v = units(a.first(), S, "thermal relief gap value")?;
                end(a, 1, S)?;
                *pad.padstack.thermal_gap_mut(PcbLayerId::F_CU) = Some(v);
            }
            "roundrect_rratio" => {
                let v = double(a.first(), S, "roundrect radius ratio")?;
                end(a, 1, S)?;
                set_round_rect_ratio(&mut pad, v, PcbLayerId::F_CU);
            }
            "chamfer_ratio" => {
                let v = double(a.first(), S, "chamfer ratio")?;
                end(a, 1, S)?;
                pad.padstack.set_chamfer_ratio(v, PcbLayerId::F_CU);
                if pad.padstack.chamfer_ratio(PcbLayerId::F_CU) > 0.0 {
                    pad.padstack
                        .set_shape(PadShape::ChamferedRect, PcbLayerId::F_CU);
                }
            }
            "chamfer" => {
                let chamfers = chamfer_positions(a)?;
                pad.padstack
                    .set_chamfer_positions(chamfers, PcbLayerId::F_CU);
                if pad.padstack.chamfer_positions(PcbLayerId::F_CU) != RECT_NO_CHAMFER {
                    pad.padstack
                        .set_shape(PadShape::ChamferedRect, PcbLayerId::F_CU);
                }
            }
            "property" => {
                for arg in a {
                    match atom(arg) {
                        Some("pad_prop_bga") => pad.property = PadProp::Bga,
                        Some("pad_prop_fiducial_glob") => pad.property = PadProp::FiducialGlbl,
                        Some("pad_prop_fiducial_loc") => pad.property = PadProp::FiducialLocal,
                        Some("pad_prop_testpoint") => pad.property = PadProp::Testpoint,
                        Some("pad_prop_castellated") => pad.property = PadProp::Castellated,
                        Some("pad_prop_heatsink") => pad.property = PadProp::Heatsink,
                        Some("pad_prop_mechanical") => pad.property = PadProp::Mechanical,
                        Some("pad_prop_pressfit") => pad.property = PadProp::Pressfit,
                        Some("none") => pad.property = PadProp::None,
                        // Currently an unknown property is skipped.
                        _ => {}
                    }
                }
            }
            "options" => parse_pad_option(a, &mut pad, PcbLayerId::F_CU)?,
            "padstack" => parse_padstack(a, &mut pad, ctx)?,
            // Primitives at the top level go into the F_Cu layer; the other layers' come from
            // `(padstack ...)`.
            "primitives" => parse_pad_primitives(a, &mut pad, PcbLayerId::F_CU, ctx)?,
            "remove_unused_layers" => {
                let remove = maybe_absent_bool(child, true, S)?;
                pad.set_remove_unconnected(remove);
            }
            "keep_end_layers" => {
                let keep = maybe_absent_bool(child, true, S)?;
                pad.set_keep_top_bottom(keep);
            }
            "tenting" => {
                let (front, back) = parse_front_back_opt_bool(a, true, S)?;
                pad.padstack.front_outer.has_solder_mask = front;
                pad.padstack.back_outer.has_solder_mask = back;
            }
            "transport_zone_layers" => {
                parse_transport_zone_layers(a, |l, v| pad.set_zone_layer_override(l, v), S)?
            }
            // Text for transport only: the library position and angle as the server holds
            // them, which `at` read through the footprint's frame may round away from.
            "transport_lib_at" => {
                let x = units(a.first(), S, "X coordinate")?;
                let y = units(a.get(1), S, "Y coordinate")?;
                let angle = double(a.get(2), S, "library angle")?;
                end(a, 3, S)?;
                pad.lib_pos = Vector2I::new(x, y);
                pad.lib_orientation = EdaAngle(angle);
            }
            "zone_layer_connections" => {
                let cu = pad.layer_set().0 & lf_board::LayerSet::all_cu_mask().0;
                for layer in lf_board::LayerSet(cu).seq() {
                    pad.set_zone_layer_override(layer, ZoneLayerOverride::ForceNoZoneConnection);
                }
                for arg in a {
                    let name = atom(arg).ok_or_else(|| bad(S, "expecting copper layer name"))?;
                    let layer = ctx.look_up_layer(name);
                    if !is_copper_layer(layer) {
                        return Err(bad(S, "expecting copper layer name"));
                    }
                    pad.set_zone_layer_override(layer, ZoneLayerOverride::ForceFlashed);
                }
            }
            // The `(locked)` form written during 5.99 development; locking is now a session
            // preference.
            "locked" => {
                maybe_absent_bool(child, true, S)?;
            }
            "tstamp" | "uuid" => pad.uuid = parse_uuid(a, S)?,
            "front_post_machining" => {
                parse_post_machining(a, &mut pad.padstack.front_post_machining, S)?;
            }
            "back_post_machining" => {
                parse_post_machining(a, &mut pad.padstack.back_post_machining, S)?;
            }
            "custom_property" => parse_custom_property(a, &mut pad.custom_properties, S)?,
            _ => {
                return Err(bad(
                    S,
                    "expecting at, locked, drill, layers, net, die_length, roundrect_rratio, solder_mask_margin, solder_paste_margin, solder_paste_margin_ratio, uuid, clearance, tstamp, primitives, remove_unused_layers, keep_end_layers, pinfunction, pintype, zone_connect, thermal_width, thermal_gap, padstack, teardrops, front_post_machining, back_post_machining, or custom_property",
                ));
            }
        }
    }

    // A pad that doesn't name a net is on net 0.
    if !found_net {
        pad.net = None;
    }

    match thermal_angle_override {
        Some(angle) => pad
            .padstack
            .set_thermal_spoke_angle(angle, PcbLayerId::F_CU),
        None => {
            // The anchor shape of a custom pad isn't known before `(options ...)` is read.
            let angle = match pad.shape(PcbLayerId::F_CU) {
                PadShape::Circle => EdaAngle::ANGLE_45,
                PadShape::Custom
                    if pad.padstack.anchor_shape(PcbLayerId::F_CU) == PadShape::Circle =>
                {
                    // 6.0
                    if ctx.version <= 20211014 {
                        EdaAngle::ANGLE_90
                    } else {
                        EdaAngle::ANGLE_45
                    }
                }
                _ => EdaAngle::ANGLE_90,
            };
            pad.padstack
                .set_thermal_spoke_angle(angle, PcbLayerId::F_CU);
        }
    }

    // At some point it was possible to give aperture pads a number.
    if !pad.can_have_number() {
        pad.number.clear();
    }

    // Zero-sized pads are likely algorithmically unsafe: pinned to 1 µm.
    for layer in pad.padstack.unique_layers() {
        let size = pad.size(layer, fp);
        if size.x <= 0 || size.y <= 0 {
            let micron = mm_to_iu(0.001);
            pad.set_size(layer, Vector2I::new(micron, micron), fp);
        }
    }

    Ok(pad)
}

/// In pre-9.0 files a margin or clearance of 0 meant inherit.
fn inherit_zero(value: i32, version: u32) -> Option<i32> {
    if version <= LAST_ZERO_MEANS_INHERIT && value == 0 {
        None
    } else {
        Some(value)
    }
}

/// `PAD::SetRoundRectRadiusRatio`: clamped to `[0, 0.5]`.
fn set_round_rect_ratio(pad: &mut Pad, ratio: f64, layer: PcbLayerId) {
    pad.padstack
        .set_round_rect_radius_ratio(ratio.clamp(0.0, 0.5), layer);
}

/// The `(drill ...)` of `parsePAD`: `oval`, the width and height, and the shape offset.
fn parse_drill(args: &[Node], pad: &mut Pad, fp: Option<&TransformTrs>) -> Result<(), ReadError> {
    let mut have_width = false;
    let mut drill_size = pad.drill_size(fp);
    for arg in args {
        match arg {
            Node::Symbol(s) if s == "oval" => pad.padstack.drill.shape = DrillShape::Oblong,
            Node::Number(_) => {
                let v = units(Some(arg), S, "drill size")?;
                if !have_width {
                    // If the height isn't given, width and height are the same.
                    drill_size = Vector2I::new(v, v);
                    have_width = true;
                } else {
                    drill_size.y = v;
                }
            }
            Node::List(_) if arg.head() == Some("offset") => {
                let offset = pair(arg.children(), "drill offset x", "drill offset y")?;
                *pad.padstack.offset_mut(PcbLayerId::F_CU) = offset;
            }
            _ => return Err(bad(S, "expecting oval, size, or offset")),
        }
    }
    // A pad with no hole keeps no drill, whatever the file says.
    pad.padstack.drill.size = match pad.attribute() {
        PadAttrib::Smd | PadAttrib::Conn | PadAttrib::NonComponent => Vector2I::default(),
        PadAttrib::Pth | PadAttrib::Npth => drill_size,
    };
    Ok(())
}

/// `parseNet` as `parsePAD` does it: a legacy net number, which is authoritative, then the
/// net name. A name that doesn't match the number's net gives no net.
fn parse_pad_net(args: &[Node], ctx: &mut ReadContext) -> Result<Option<String>, ReadError> {
    let mut rest = args;
    let mut from_code: Option<String> = None;
    if let Some(Node::Number(_)) = rest.first() {
        // `getNetCode`, then `SetNetCode`, which fails for a number no net has.
        let code = int(rest.first(), S, "net number")?;
        from_code = ctx.net_codes.get(&code).cloned();
        rest = &rest[1..];
    }
    // Legacy net names are unquoted, so a name like +12 reads as a number.
    let name = match rest.first() {
        Some(Node::Symbol(s) | Node::Str(s) | Node::Number(s)) => s.clone(),
        _ => return Err(bad(S, "expecting net name")),
    };
    end(rest, 1, S)?;
    // Convert overbar syntax from `~...~` to `~{...}`.
    let name = if ctx.version < 20210606 {
        convert_to_new_overbar_notation(&name)
    } else {
        name
    };
    if let Some(code_name) = from_code {
        // An orphaned net when the names differ.
        if code_name != name {
            crate::reader::note_drop(crate::reader::DROP_PAD_ORPHANED_NET);
            return Ok(None);
        }
        return Ok((!name.is_empty()).then_some(name));
    }
    if name.is_empty() {
        return Ok(None);
    }
    ctx.net_refs.push(name.clone());
    Ok(Some(name))
}

/// `parsePAD_option`: the anchor shape and, for F.Cu, the zone clearance mode of a custom pad.
fn parse_pad_option(args: &[Node], pad: &mut Pad, layer: PcbLayerId) -> Result<(), ReadError> {
    for child in args {
        let (head, a) = child_list(child, S)?;
        match head {
            "anchor" => {
                // Only the two basic shapes anchor a custom pad.
                let shape = match a.first().and_then(atom) {
                    Some("circle") => PadShape::Circle,
                    Some("rect") => PadShape::Rectangle,
                    _ => return Err(bad(S, "expecting circle or rect")),
                };
                pad.padstack.set_anchor_shape(shape, layer);
                end(a, 1, S)?;
            }
            "clearance" => {
                // The zone mode isn't kept per layer yet.
                if layer == PcbLayerId::F_CU {
                    pad.padstack.custom_shape_in_zone_mode = match a.first().and_then(atom) {
                        Some("outline") => CustomShapeZoneMode::Outline,
                        Some("convexhull") => CustomShapeZoneMode::Convexhull,
                        _ => return Err(bad(S, "expecting outline or convexhull")),
                    };
                }
                end(a, 1, S)?;
            }
            _ => return Err(bad(S, "expecting anchor or clearance")),
        }
    }
    Ok(())
}

/// `parsePAD_primitives`: the shapes of a custom pad on `layer`.
fn parse_pad_primitives(
    args: &[Node],
    pad: &mut Pad,
    layer: PcbLayerId,
    ctx: &mut ReadContext,
) -> Result<(), ReadError> {
    for child in args {
        let is_proxy_item = match child.head() {
            Some("gr_arc" | "gr_line" | "gr_circle" | "gr_rect" | "gr_poly" | "gr_curve") => false,
            // A number box and a spoke template.
            Some("gr_bbox" | "gr_vector") => true,
            _ => {
                return Err(bad(
                    S,
                    "expecting gr_line, gr_arc, gr_circle, gr_curve, gr_rect, gr_bbox or gr_poly",
                ));
            }
        };
        let shape = parse_pcb_shape(child, ctx, Parent::Board)?;
        pad.padstack.add_primitive(
            PadPrimitive {
                shape,
                is_proxy_item,
            },
            layer,
        );
    }
    Ok(())
}

/// `parsePadstack`: the mode, and the layers that differ from F.Cu.
fn parse_padstack(args: &[Node], pad: &mut Pad, ctx: &mut ReadContext) -> Result<(), ReadError> {
    for child in args {
        let (head, a) = child_list(child, S)?;
        match head {
            "mode" => {
                let mode = match a.first().and_then(atom) {
                    Some("front_inner_back") => PadstackMode::FrontInnerBack,
                    Some("custom") => PadstackMode::Custom,
                    _ => return Err(bad(S, "expecting front_inner_back or custom")),
                };
                pad.padstack.set_mode(mode);
                end(a, 1, S)?;
            }
            "layer" => {
                let name = symbol_or_number(a.first(), S, "layer name")?;
                let layer = if name == "Inner" {
                    if pad.padstack.mode() != PadstackMode::FrontInnerBack {
                        return Err(bad(S, "invalid padstack layer"));
                    }
                    Padstack::INNER_LAYERS
                } else {
                    ctx.look_up_layer(&name)
                };
                if !is_copper_layer(layer) {
                    return Err(bad(S, format!("invalid padstack layer '{name}'")));
                }
                parse_padstack_layer(&a[1..], pad, layer, ctx)?;
            }
            _ => return Err(bad(S, "expecting mode or layer")),
        }
    }
    Ok(())
}

/// One `(layer ...)` of `parsePadstack`.
fn parse_padstack_layer(
    args: &[Node],
    pad: &mut Pad,
    layer: PcbLayerId,
    ctx: &mut ReadContext,
) -> Result<(), ReadError> {
    // Reset what the formatter leaves out when it is the default.
    *pad.padstack.offset_mut(layer) = Vector2I::default();
    *pad.padstack.trapezoid_delta_size_mut(layer) = Vector2I::default();

    for child in args {
        let (head, a) = child_list(child, S)?;
        match head {
            "shape" => {
                let shape = pad_shape(a.first())?;
                pad.padstack.set_shape(shape, layer);
                end(a, 1, S)?;
            }
            "size" => {
                let size = pair(a, "width value", "height value")?;
                pad.padstack.set_size(size, layer);
            }
            "offset" => {
                *pad.padstack.offset_mut(layer) = pair(a, "drill offset x", "drill offset y")?;
            }
            "rect_delta" => {
                *pad.padstack.trapezoid_delta_size_mut(layer) =
                    pair(a, "rectangle delta width", "rectangle delta height")?;
            }
            "roundrect_rratio" => {
                let v = double(a.first(), S, "roundrect radius ratio")?;
                end(a, 1, S)?;
                set_round_rect_ratio(pad, v, layer);
            }
            "chamfer_ratio" => {
                let ratio = double(a.first(), S, "chamfer ratio")?;
                end(a, 1, S)?;
                pad.padstack.set_chamfer_ratio(ratio, layer);
                if ratio > 0.0 {
                    pad.padstack.set_shape(PadShape::ChamferedRect, layer);
                }
            }
            "chamfer" => {
                let chamfers = chamfer_positions(a)?;
                pad.padstack.set_chamfer_positions(chamfers, layer);
                if chamfers != RECT_NO_CHAMFER {
                    pad.padstack.set_shape(PadShape::ChamferedRect, layer);
                }
            }
            "thermal_bridge_width" => {
                let v = units(a.first(), S, "thermal relief spoke width")?;
                end(a, 1, S)?;
                *pad.padstack.thermal_spoke_width_mut(layer) = Some(v);
            }
            "thermal_gap" => {
                let v = units(a.first(), S, "thermal relief gap value")?;
                end(a, 1, S)?;
                *pad.padstack.thermal_gap_mut(layer) = Some(v);
            }
            "thermal_bridge_angle" => {
                let v = double(a.first(), S, "thermal spoke angle")?;
                end(a, 1, S)?;
                pad.padstack.set_thermal_spoke_angle(EdaAngle(v), layer);
            }
            "zone_connect" => {
                let v = int(a.first(), S, "zone connection value")?;
                end(a, 1, S)?;
                *pad.padstack.zone_connection_mut(layer) = zone_connection_from_int(v);
            }
            "clearance" => {
                let v = units(a.first(), S, "local clearance value")?;
                end(a, 1, S)?;
                *pad.padstack.clearance_mut(layer) = Some(v);
            }
            "tenting" => {
                let (front, back) = parse_front_back_opt_bool(a, true, S)?;
                pad.padstack.front_outer.has_solder_mask = front;
                pad.padstack.back_outer.has_solder_mask = back;
            }
            "options" => parse_pad_option(a, pad, layer)?,
            "primitives" => {
                // The file lists every primitive of the layer, so none inherited from another
                // layer stay.
                pad.padstack.clear_primitives(layer);
                parse_pad_primitives(a, pad, layer, ctx)?;
            }
            // Padstack layers aren't parsed strictly yet.
            _ => {}
        }
    }
    Ok(())
}
