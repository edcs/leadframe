// Ported from KiCad: pcbnew/pcb_plot_params.cpp (PCB_PLOT_PARAMS::Format) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `(pcbplotparams ...)` block of `setup`.

use lf_board::pcb_plot_params::GBR_DEFAULT_PRECISION;
use lf_board::{DxfOutlineMode, DxfUnits, PcbPlotParams, PlotTextMode};
use lf_geom::format_double;
use lf_sexpr::Node;

use super::header::{boolean, list, sym, text};

fn int(v: i32) -> Node {
    Node::Number(v.to_string())
}

/// `PCB_PLOT_PARAMS::Format`.
pub(crate) fn format_plot_params(p: &PcbPlotParams) -> Node {
    let mut items = vec![sym("pcbplotparams")];

    items.push(list(
        "layerselection",
        vec![sym(&format!("0x{}", p.layer_selection.fmt_hex()))],
    ));
    items.push(list(
        "plot_on_all_layers_selection",
        vec![sym(&format!("0x{}", p.plot_on_all_layers.fmt_hex()))],
    ));

    items.push(boolean("disableapertmacros", p.gerber_disable_apert_macros));
    items.push(boolean(
        "usegerberextensions",
        p.use_gerber_protel_extensions,
    ));
    items.push(boolean("usegerberattributes", p.use_gerber_x2_format));
    items.push(boolean(
        "usegerberadvancedattributes",
        p.include_gerber_netlist_info,
    ));
    items.push(boolean("creategerberjobfile", p.create_gerber_job_file));

    // Save this option only if it is not the default value, to avoid incompatibility with
    // older Pcbnew versions.
    if p.gerber_precision != GBR_DEFAULT_PRECISION {
        items.push(list("gerberprecision", vec![int(p.gerber_precision)]));
    }

    items.push(list(
        "dashed_line_dash_ratio",
        vec![Node::Number(format_double(p.dashed_line_dash_ratio))],
    ));
    items.push(list(
        "dashed_line_gap_ratio",
        vec![Node::Number(format_double(p.dashed_line_gap_ratio))],
    ));

    // SVG options.
    items.push(list("svgprecision", vec![int(p.svg_precision)]));

    // PNG options.
    items.push(list("pngdpi", vec![int(p.png_dpi)]));
    items.push(boolean("pngantialias", p.png_antialias));

    items.push(boolean("plotframeref", p.plot_drawing_sheet));
    // Written from the DXF plot mode; the reader reads `mode` and drops it, as KiCad's does.
    items.push(list(
        "mode",
        vec![int(if p.dxf_plot_mode == DxfOutlineMode::Sketch {
            2
        } else {
            1
        })],
    ));
    items.push(boolean("useauxorigin", p.use_aux_origin));

    // PDF options.
    items.push(boolean(
        "pdf_front_fp_property_popups",
        p.pdf_front_fp_property_popups,
    ));
    items.push(boolean(
        "pdf_back_fp_property_popups",
        p.pdf_back_fp_property_popups,
    ));
    items.push(boolean("pdf_metadata", p.pdf_metadata));
    items.push(boolean("pdf_single_document", p.pdf_single));

    // DXF options.
    items.push(boolean("dxfpolygonmode", p.dxf_polygon_mode));
    items.push(boolean("dxfimperialunits", p.dxf_units == DxfUnits::Inch));
    items.push(boolean(
        "dxfusepcbnewfont",
        p.text_mode != PlotTextMode::Native,
    ));

    items.push(boolean("psnegative", p.negative));
    items.push(boolean("psa4output", p.a4_output));

    items.push(boolean("plot_black_and_white", p.black_and_white));

    items.push(boolean("sketchpadsonfab", p.sketch_pads_on_fab_layers));
    items.push(boolean("plotpadnumbers", p.plot_pad_numbers));
    items.push(boolean("hidednponfab", p.hide_dnp_fps_on_fab_layers));
    items.push(boolean("sketchdnponfab", p.sketch_dnp_fps_on_fab_layers));
    items.push(boolean(
        "crossoutdnponfab",
        p.crossout_dnp_fps_on_fab_layers,
    ));
    items.push(boolean("subtractmaskfromsilk", p.subtract_mask_from_silk));
    items.push(list("outputformat", vec![int(p.format as i32)]));
    items.push(boolean("mirror", p.mirror));
    items.push(list("drillshape", vec![int(p.drill_marks as i32)]));
    items.push(list("scaleselection", vec![int(p.scale_selection)]));
    items.push(list("outputdirectory", vec![text(&p.output_directory)]));
    Node::List(items)
}
