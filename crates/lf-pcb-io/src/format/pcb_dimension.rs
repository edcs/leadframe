// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_DIMENSION_BASE* ), and format( const PCB_TEXT* ) as it writes a dimension's text) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A dimension without a UUID writes none, where KiCad writes the one it made up. The dimension and its text share one UUID, as they do in KiCad, where the text is the dimension.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `dimension`.

use lf_board::{ArrowDirection, Dimension, DimensionKind};
use lf_geom::{TransformTrs, format_angle};
use lf_sexpr::Node;

use super::eda_text::{
    format_custom_properties, format_eda_text, format_layer, format_render_cache, format_uuid,
};
use super::header::{boolean, list, num, sym, text};

/// `format( const PCB_DIMENSION_BASE* )`. `fp` places a dimension that is in a footprint.
pub(crate) fn format_dimension(dim: &Dimension, fp: Option<&TransformTrs>) -> Node {
    let aligned = matches!(dim.kind, DimensionKind::Aligned | DimensionKind::Orthogonal);
    let mut items = vec![sym("dimension")];
    items.push(list(
        "type",
        vec![sym(match dim.kind {
            DimensionKind::Orthogonal => "orthogonal",
            DimensionKind::Aligned => "aligned",
            DimensionKind::Leader => "leader",
            DimensionKind::Center => "center",
            DimensionKind::Radial => "radial",
        })],
    ));
    if dim.text.locked {
        items.push(boolean("locked", true));
    }
    items.push(format_layer(dim.text.layer, false));
    if let Some(uuid) = &dim.text.uuid {
        items.push(format_uuid(uuid));
    }

    let (start, end) = (dim.board_start(fp), dim.board_end(fp));
    items.push(list(
        "pts",
        vec![
            list("xy", vec![num(start.x), num(start.y)]),
            list("xy", vec![num(end.x), num(end.y)]),
        ],
    ));

    if aligned {
        items.push(list("height", vec![num(dim.height)]));
    }
    if dim.kind == DimensionKind::Radial {
        items.push(list("leader_length", vec![num(dim.leader_length)]));
    }
    if dim.kind == DimensionKind::Orthogonal {
        items.push(list(
            "orientation",
            vec![Node::Number((dim.orientation as i32).to_string())],
        ));
    }

    if dim.kind != DimensionKind::Center {
        let mut format = vec![
            list("prefix", vec![text(&dim.prefix)]),
            list("suffix", vec![text(&dim.suffix)]),
            list("units", vec![Node::Number(dim.units_mode().to_string())]),
            list(
                "units_format",
                vec![Node::Number(dim.units_format.to_string())],
            ),
            list("precision", vec![Node::Number(dim.precision.to_string())]),
        ];
        if dim.override_text_enabled {
            format.push(list("override_value", vec![text(&dim.override_text)]));
        }
        if dim.suppress_zeroes {
            format.push(boolean("suppress_zeroes", true));
        }
        items.push(list("format", format));
    }

    let mut style = vec![
        list("thickness", vec![num(dim.line_thickness)]),
        list("arrow_length", vec![num(dim.arrow_length)]),
        list(
            "text_position_mode",
            vec![Node::Number(dim.text_position.to_string())],
        ),
    ];
    if aligned {
        style.push(list(
            "arrow_direction",
            vec![sym(match dim.arrow_direction {
                ArrowDirection::Outward => "outward",
                ArrowDirection::Inward => "inward",
            })],
        ));
        style.push(list("extension_height", vec![num(dim.extension_height)]));
    }
    if dim.kind == DimensionKind::Leader {
        style.push(list(
            "text_frame",
            vec![Node::Number(dim.text_border.to_string())],
        ));
    }
    style.push(list("extension_offset", vec![num(dim.extension_offset)]));
    if dim.keep_text_aligned {
        style.push(boolean("keep_text_aligned", true));
    }
    items.push(list("style", style));

    // Write the text after all other options, to be sure the text options are known when
    // reading the file. A dimension's text is always `gr_text`, even in a footprint.
    if dim.kind != DimensionKind::Center {
        items.push(format_dimension_text(dim, fp));
    }

    format_custom_properties(&dim.text.custom_properties, &mut items);
    Node::List(items)
}

/// `format( const PCB_TEXT* )` for the text of a dimension.
fn format_dimension_text(dim: &Dimension, fp: Option<&TransformTrs>) -> Node {
    let mut items = vec![sym("gr_text"), text(&dim.text.text.text)];
    if dim.text.locked {
        items.push(boolean("locked", true));
    }
    let pos = dim.text_pos(fp);
    items.push(list(
        "at",
        vec![
            num(pos.x),
            num(pos.y),
            Node::Number(format_angle(dim.text_angle(fp).0)),
        ],
    ));
    items.push(format_layer(dim.text.layer, dim.text.knockout));
    if let Some(uuid) = &dim.text.uuid {
        items.push(format_uuid(uuid));
    }
    items.push(format_eda_text(&dim.text.text));
    if let Some(cache) = &dim.text.text.render_cache {
        let rotation = match fp {
            Some(t) => dim.text.fp_draw_rotation(t),
            None => dim.text.draw_rotation(false),
        };
        items.push(format_render_cache(cache, rotation));
    }
    format_custom_properties(&dim.text.custom_properties, &mut items);
    Node::List(items)
}
