// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_TEXT* ), format( const PCB_TEXTBOX* )) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A text writes the values it holds, which are relative to the footprint inside one, so no inverse transform is applied here; the footprint family converts to and from the board frame. A text without a UUID writes none, where KiCad would write the one it made up. The `type` word of an `fp_text` and a field's headerless form are the footprint family's to write.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `gr_text` and `gr_text_box`, and their `fp_` forms.

use lf_board::{ShapeKind, Stroke, TableCell, Text, TextBox};
use lf_geom::{TransformTrs, format_angle};
use lf_sexpr::Node;

use super::eda_text::{
    format_custom_properties, format_eda_text, format_layer, format_poly_pts, format_render_cache,
    format_uuid,
};
use super::header::{boolean, list, num, sym, text};
use super::pcb_shape::{format_stroke, written_textbox_width};
use crate::parse::pcb_shape::Parent;

/// `format( const PCB_TEXT* )`. `fp_kind` is the word that follows `fp_text`.
pub(crate) fn format_pcb_text(t: &Text, parent: Parent, fp_kind: Option<&str>) -> Node {
    let in_footprint = parent == Parent::Footprint;
    let mut items = vec![sym(if in_footprint { "fp_text" } else { "gr_text" })];
    if in_footprint {
        items.push(sym(fp_kind.unwrap_or("user")));
    }
    items.push(text(&t.text.text));

    if t.locked {
        items.push(boolean("locked", true));
    }
    items.push(list(
        "at",
        vec![
            num(t.text.pos.x),
            num(t.text.pos.y),
            Node::Number(format_angle(t.text_angle().0)),
        ],
    ));
    if in_footprint && !t.text.attributes.keep_upright {
        items.push(boolean("unlocked", true));
    }
    items.push(format_layer(t.layer, t.knockout));
    if let Some(uuid) = &t.uuid {
        items.push(format_uuid(uuid));
    }
    items.push(format_eda_text(&t.text));
    if let Some(cache) = &t.text.render_cache {
        items.push(format_render_cache(cache, t.draw_rotation(in_footprint)));
    }
    format_custom_properties(&t.custom_properties, &mut items);
    Node::List(items)
}

/// `format( const PCB_TEXTBOX* )`. Inside a footprint placed by `fp`, the text box holds its
/// library angle and the file gets the board angle less the footprint's rotation.
pub(crate) fn format_pcb_textbox(tb: &TextBox, parent: Parent, fp: Option<&TransformTrs>) -> Node {
    format_textbox(tb, parent, fp, None)
}

/// `format( const PCB_TEXTBOX* )` for a table cell: `table_cell`, with its span after the
/// margins and no border or stroke.
pub(crate) fn format_table_cell(cell: &TableCell, fp: Option<&TransformTrs>) -> Node {
    let parent = if fp.is_some() {
        Parent::Footprint
    } else {
        Parent::Board
    };
    format_textbox(
        &cell.text_box,
        parent,
        fp,
        Some((cell.col_span, cell.row_span)),
    )
}

fn format_textbox(
    tb: &TextBox,
    parent: Parent,
    fp: Option<&TransformTrs>,
    span: Option<(i32, i32)>,
) -> Node {
    let in_footprint = parent == Parent::Footprint;
    let mut items = vec![
        sym(match (span, in_footprint) {
            (Some(_), _) => "table_cell",
            (None, true) => "fp_text_box",
            (None, false) => "gr_text_box",
        }),
        text(&tb.text.text),
    ];
    if tb.locked {
        items.push(boolean("locked", true));
    }

    if tb.shape.kind == ShapeKind::Rectangle {
        items.push(list(
            "start",
            vec![num(tb.shape.start.x), num(tb.shape.start.y)],
        ));
        items.push(list("end", vec![num(tb.shape.end.x), num(tb.shape.end.y)]));
    } else if tb.shape.poly.outline_count() > 0 {
        items.push(format_poly_pts(tb.shape.poly.outline(0)));
    }

    items.push(list(
        "margins",
        tb.margins.iter().map(|m| num(*m)).collect(),
    ));

    if let Some((cols, rows)) = span {
        items.push(list(
            "span",
            vec![
                Node::Number(cols.to_string()),
                Node::Number(rows.to_string()),
            ],
        ));
    }

    // `PCB_TEXTBOX::GetTextAngle`: the board angle.
    let board_angle = match fp {
        Some(t) => (tb.text.attributes.angle + t.rotate).normalized(),
        None => tb.text.attributes.angle,
    };
    let mut angle = board_angle;
    if let Some(t) = fp {
        angle = angle - t.rotate;
        angle.normalize720();
    }
    if angle.0 != 0.0 {
        items.push(list("angle", vec![Node::Number(format_angle(angle.0))]));
    }

    items.push(format_layer(tb.shape.layer, false));
    if let Some(uuid) = &tb.uuid {
        items.push(format_uuid(uuid));
    }
    items.push(format_eda_text(&tb.text));
    if span.is_none() {
        items.push(boolean("border", tb.border));
        items.push(format_stroke(&Stroke {
            width: written_textbox_width(&tb.shape, fp),
            ..tb.shape.stroke
        }));
    }
    items.push(boolean("knockout", tb.knockout));
    if let Some(cache) = &tb.text.render_cache {
        // `GetDrawRotation` of a text box is its text angle.
        items.push(format_render_cache(cache, board_angle));
    }
    format_custom_properties(&tb.custom_properties, &mut items);
    Node::List(items)
}
