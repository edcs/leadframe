// Ported from KiCad: pcbnew/pcb_barcode.cpp (PCB_BARCODE::GetShownText, AssembleBarcode's placement, the BARCODE_T property names), pcbnew/pcb_painter.cpp (PCB_PAINTER::draw( const PCB_BARCODE* )'s layer) @ 2608f6001b
// Deliberate differences: KiCad draws a barcode's symbol, built by zint, and the text under it. Leadframe has no zint port yet, so a barcode draws as a stand-in: the outline of its box (its width and height, centred on its position and turned by its angle) and a `<kind>: <text>` label in the stroke font, centred in the box and turned with it, on the barcode's layer. The label is the barcode's text height, made smaller to fit the box; the outline's width is a hundredth of the box's shorter side. The query core marks it approximate. Knockout and margins aren't drawn.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing barcodes as labelled stand-ins, and the labelled outline that a reference image
//! that can't be decoded draws as.

use lf_board::text_vars::{TextEnv, shown_text};
use lf_board::{Barcode, BarcodeKind, Footprint, HorizAlign, TextAttributes, VertAlign, font};
use lf_geom::{EdaAngle, Vector2I, ki_round};
use lf_inspect::barcode_quad;

use super::text::note_variables;
use super::{Context, Sink};
use crate::layers::RenderLayer;

/// The multiple of the board's maximum error that a label is cut to, as for other text.
const TEXT_ERROR_FACTOR: i32 = 4;

/// The share of a stand-in's width its label may take.
const LABEL_FILL: f64 = 0.9;

/// The `BARCODE_T` names KiCad's property panel shows.
fn kind_name(kind: BarcodeKind) -> &'static str {
    match kind {
        BarcodeKind::Code39 => "CODE_39",
        BarcodeKind::Code128 => "CODE_128",
        BarcodeKind::DataMatrix => "DATA_MATRIX",
        BarcodeKind::QrCode => "QR_CODE",
        BarcodeKind::MicroQrCode => "MICRO_QR_CODE",
    }
}

/// A barcode's stand-in label for the text it shows: `<kind>: <text>`.
fn label_for(barcode: &Barcode, shown: &str) -> String {
    format!("{}: {shown}", kind_name(barcode.kind))
}

/// A barcode's stand-in label, with its text as written.
#[cfg(test)]
pub(super) fn label(barcode: &Barcode) -> String {
    label_for(barcode, &barcode.text)
}

/// `draw( const PCB_BARCODE* )`'s stand-in: the barcode's box and its label on its layer.
pub(super) fn draw_barcode(
    ctx: &Context,
    sink: &mut Sink,
    barcode: &Barcode,
    fp: Option<&Footprint>,
) {
    let t = fp.map(|f| &f.transform);
    note_variables(sink, &barcode.text);
    let env = TextEnv {
        board: ctx.board,
        variables: ctx.variables,
    };
    let shown = shown_text(&env, &barcode.text, barcode.layer, fp);
    let stand_in = StandIn {
        layer: RenderLayer::Board(barcode.layer),
        quad: barcode_quad(barcode, t),
        angle: barcode.angle(t),
        label: label_for(barcode, &shown),
        text_height: Some(barcode.text_height),
    };
    draw_stand_in(ctx, sink, &stand_in);
}

/// A labelled outline standing in for an item Leadframe can't draw.
pub(super) struct StandIn {
    pub(super) layer: RenderLayer,
    /// The box, in board units: top left, top right, bottom right, bottom left before the turn.
    pub(super) quad: [(f64, f64); 4],
    /// The box's turn, which the label follows.
    pub(super) angle: EdaAngle,
    pub(super) label: String,
    /// The label's height before it is fitted to the box; a third of the box's height if
    /// `None`.
    pub(super) text_height: Option<i32>,
}

/// Draws a stand-in's outline and its label, centred in it and no wider than it.
pub(super) fn draw_stand_in(ctx: &Context, sink: &mut Sink, s: &StandIn) {
    let [a, b, c, _] = s.quad;
    let width = (b.0 - a.0).hypot(b.1 - a.1);
    let height = (c.0 - b.0).hypot(c.1 - b.1);
    let pen = (width.min(height) / 100.0).max(1.0);
    let centre = s
        .quad
        .iter()
        .fold((0.0, 0.0), |acc, p| (acc.0 + p.0 / 4.0, acc.1 + p.1 / 4.0));

    // The label's size: its own height, no taller than a third of the box and no wider than
    // most of it.
    let mut size = f64::from(s.text_height.unwrap_or(i32::MAX)).min(height / 3.0);
    let attrs_at = |size: f64| {
        let size = ki_round(size).max(1);
        TextAttributes {
            size: Vector2I::new(size, size),
            stroke_width: ki_round(f64::from(size) / 8.0).max(1),
            h_align: HorizAlign::Center,
            v_align: VertAlign::Center,
            ..TextAttributes::default()
        }
    };
    let measure = |size: f64| {
        let attrs = attrs_at(size);
        f64::from(font::string_boundary_limits(&s.label, attrs.size, attrs.stroke_width, false).x)
    };
    let wide = measure(size);
    if wide > LABEL_FILL * width && wide > 0.0 {
        size *= LABEL_FILL * width / wide;
    }
    let attrs = attrs_at(size);
    let at = Vector2I::new(ki_round(centre.0), ki_round(centre.1));
    let lines = font::stroke_polylines(&s.label, &attrs, at, s.angle);
    let text_error = ctx.max_error.saturating_mul(TEXT_ERROR_FACTOR);
    let text_pen = f64::from(attrs.stroke_width);

    // The quad is in the board frame.
    let previous = sink.transform.take();
    sink.draw(s.layer, |m| {
        m.add_polyline(&s.quad, true, pen, ctx.max_error);
        for line in &lines {
            m.add_stroke(line, text_pen, text_error);
        }
    });
    sink.transform = previous;
}
