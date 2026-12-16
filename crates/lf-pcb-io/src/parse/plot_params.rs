// Ported from KiCad: pcbnew/pcb_plot_params.cpp (PCB_PLOT_PARAMS_PARSER::Parse, parseBool, parseInt, parseDouble, remapLegacyLayerLSET, LEGACY_PCB_LAYER_ID) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children" and an unknown parameter is skipped by ignoring its node. A value that isn't in a list of its own (a bare word where `(name value)` should be) is an error here; KiCad's lexer would take it as a parameter name. A legacy `layerselection` is remapped through the legacy layer table as in KiCad.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The plot-parameter parser.

use lf_board::pcb_plot_params::{GBR_DEFAULT_PRECISION, MAX_PNG_DPI, MIN_PNG_DPI};
use lf_board::pcb_plot_params::{SVG_PRECISION_MAX, SVG_PRECISION_MIN};
use lf_board::{
    DrillMarks, DxfUnits, LayerSet, PcbLayerId, PcbPlotParams, PlotFormat, PlotTextMode,
};
use lf_sexpr::Node;

use super::header::{atom, bad, child_list, double, end, strtol};
use crate::reader::ReadError;

const S: &str = "pcbplotparams";

/// `LEGACY_PCB_LAYER_ID_COUNT`: the size of the legacy layer set.
const LEGACY_PCB_LAYER_ID_COUNT: u32 = 60;

/// `s_legacyLayerIdMap`: each legacy layer number and the layer it became.
fn legacy_layer_map() -> Vec<(u32, PcbLayerId)> {
    let mut map = vec![(0, PcbLayerId::F_CU), (31, PcbLayerId::B_CU)];
    // `LEGACY_In1_Cu` to `LEGACY_In30_Cu` are 1 to 30.
    for n in 1..=30 {
        map.push((n as u32, PcbLayerId(PcbLayerId::IN1_CU.0 + (n - 1) * 2)));
    }
    map.extend([
        (39, PcbLayerId::F_MASK),
        (38, PcbLayerId::B_MASK),
        (37, PcbLayerId::F_SILKS),
        (36, PcbLayerId::B_SILKS),
        (33, PcbLayerId::F_ADHES),
        (32, PcbLayerId::B_ADHES),
        (35, PcbLayerId::F_PASTE),
        (34, PcbLayerId::B_PASTE),
        (40, PcbLayerId::DWGS_USER),
        (41, PcbLayerId::CMTS_USER),
        (42, PcbLayerId::ECO1_USER),
        (43, PcbLayerId::ECO2_USER),
        (44, PcbLayerId::EDGE_CUTS),
        (45, PcbLayerId::MARGIN),
        (46, PcbLayerId::B_CRTYD),
        (47, PcbLayerId::F_CRTYD),
        (48, PcbLayerId::B_FAB),
        (49, PcbLayerId::F_FAB),
    ]);
    // `LEGACY_User_1` to `LEGACY_User_9` are 50 to 58.
    for n in 0..9 {
        map.push((50 + n as u32, PcbLayerId(PcbLayerId::USER_1.0 + n * 2)));
    }
    map.push((59, PcbLayerId::RESCUE));
    map
}

/// `remapLegacyLayerLSET`.
fn remap_legacy_layer_lset(legacy: LayerSet) -> LayerSet {
    let mut new_layers = LayerSet::new();
    for (old, new) in legacy_layer_map() {
        if legacy.0 & (1u128 << old) != 0 {
            new_layers.set(new);
        }
    }
    new_layers
}

/// `parseBool`: `NeedSYMBOL` then one of `true`, `false`, `yes`, `no`; then `NeedRIGHT`.
fn parse_bool(args: &[Node]) -> Result<bool, ReadError> {
    let value = match args.first() {
        Some(Node::Symbol(s) | Node::Str(s)) => match s.as_str() {
            "false" | "no" => false,
            "true" | "yes" => true,
            _ => return Err(bad(S, "expecting true, false, yes, or no")),
        },
        _ => return Err(bad(S, "expecting a symbol")),
    };
    end(args, 1, S)?;
    Ok(value)
}

/// `parseInt( aMin, aMax )` then `NeedRIGHT`: a number, clamped.
fn parse_int(args: &[Node], min: i32, max: i32) -> Result<i32, ReadError> {
    let val = match args.first() {
        // `atoi`.
        Some(Node::Number(n)) => {
            strtol(n, 10).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        }
        _ => return Err(bad(S, "expecting a number")),
    };
    end(args, 1, S)?;
    Ok(val.clamp(min, max))
}

/// `parseDouble` then `NeedRIGHT`.
fn parse_double(args: &[Node]) -> Result<f64, ReadError> {
    let v = double(args.first(), S, "a value")?;
    end(args, 1, S)?;
    Ok(v)
}

/// The layer set a `0x...` value spells, remapped when the file is older than the layer
/// renumbering. `cur.find_first_of( "0x" ) == 0` is true when the text starts with `0` or `x`.
fn hex_layers(cur: &str, board_file_version: u32) -> LayerSet {
    // Skip the leading 2 `0x` bytes.
    let digits = cur.get(2..).unwrap_or("");
    // The layers were renumbered in 5e0abadb23425765e164f49ee2f893e94ddb97fc, but there wasn't
    // a board file version change with it, so this value is the one immediately after that
    // happened.
    if board_file_version < 20240819 {
        remap_legacy_layer_lset(LayerSet::parse_hex(digits, LEGACY_PCB_LAYER_ID_COUNT))
    } else {
        LayerSet::parse_hex(digits, PcbLayerId::COUNT as u32)
    }
}

fn starts_with_0_or_x(s: &str) -> bool {
    s.starts_with('0') || s.starts_with('x')
}

/// `PCB_PLOT_PARAMS_PARSER::Parse` of a `(pcbplotparams ...)` node.
pub(crate) fn parse_plot_params(
    node: &Node,
    board_file_version: u32,
) -> Result<PcbPlotParams, ReadError> {
    let mut p = PcbPlotParams::default();

    for child in node.children() {
        let (head, args) = child_list(child, S)?;
        match head {
            "layerselection" => {
                let first = args
                    .first()
                    .ok_or_else(|| bad(S, "expecting a symbol or number"))?;
                let cur = atom(first).ok_or_else(|| bad(S, "expecting a symbol or number"))?;
                if matches!(first, Node::Number(_)) {
                    // Pretty 3 format had legacy Cu stack. It's not possible to convert a legacy
                    // Cu layer number to a new Cu layer number without knowing the number of
                    // total Cu layers in the legacy board, so simply set all layers on.
                    p.layer_selection =
                        LayerSet::from_layers(&[PcbLayerId::F_SILKS, PcbLayerId::B_SILKS])
                            | LayerSet::all_cu_mask();
                } else if starts_with_0_or_x(cur) {
                    // Pretty ver. 4.
                    p.layer_selection = hex_layers(cur, board_file_version);
                } else {
                    return Err(bad(S, "expecting integer or hex layerSelection"));
                }
                end(args, 1, S)?;
            }
            "plot_on_all_layers_selection" => {
                let cur = args
                    .first()
                    .and_then(atom)
                    .ok_or_else(|| bad(S, "expecting a symbol or number"))?;
                if starts_with_0_or_x(cur) {
                    let layers = hex_layers(cur, board_file_version);
                    // `SetPlotOnAllLayersSequence( layers.SeqStackupForPlotting() )`.
                    p.plot_on_all_layers = layers.seq_stackup_for_plotting().into_iter().collect();
                } else {
                    return Err(bad(S, "expecting hex plot_on_all_layers_selection"));
                }
                end(args, 1, S)?;
            }
            "disableapertmacros" => p.gerber_disable_apert_macros = parse_bool(args)?,
            "usegerberextensions" => p.use_gerber_protel_extensions = parse_bool(args)?,
            "usegerberattributes" => p.use_gerber_x2_format = parse_bool(args)?,
            "usegerberadvancedattributes" => p.include_gerber_netlist_info = parse_bool(args)?,
            "creategerberjobfile" => p.create_gerber_job_file = parse_bool(args)?,
            "gerberprecision" => {
                p.gerber_precision =
                    parse_int(args, GBR_DEFAULT_PRECISION - 1, GBR_DEFAULT_PRECISION)?;
            }
            "dashed_line_dash_ratio" => p.dashed_line_dash_ratio = parse_double(args)?,
            "dashed_line_gap_ratio" => p.dashed_line_gap_ratio = parse_double(args)?,
            "svgprecision" => {
                p.svg_precision = parse_int(args, SVG_PRECISION_MIN, SVG_PRECISION_MAX)?;
            }
            "pngdpi" => p.png_dpi = parse_int(args, MIN_PNG_DPI, MAX_PNG_DPI)?,
            "pngantialias" => p.png_antialias = parse_bool(args)?,
            // Unused. For compatibility.
            "svguseinch" => {
                parse_bool(args)?;
            }
            "psa4output" => p.a4_output = parse_bool(args)?,
            "excludeedgelayer" => {
                if !parse_bool(args)? {
                    p.plot_on_all_layers.set(PcbLayerId::EDGE_CUTS);
                }
            }
            "plotframeref" => p.plot_drawing_sheet = parse_bool(args)?,
            "viasonmask" => p.plot_via_on_mask_layer = Some(parse_bool(args)?),
            "useauxorigin" => p.use_aux_origin = parse_bool(args)?,
            // HPGL is no longer supported. `mode` is written from the DXF plot mode, then read
            // and dropped here, as `PCB_PLOT_PARAMS_PARSER::Parse` does.
            "mode" | "hpglpennumber" | "hpglpenspeed" | "hpglpenoverlay" => {
                parse_int(args, i32::MIN, i32::MAX)?;
            }
            "pdf_front_fp_property_popups" => p.pdf_front_fp_property_popups = parse_bool(args)?,
            "pdf_back_fp_property_popups" => p.pdf_back_fp_property_popups = parse_bool(args)?,
            "pdf_metadata" => p.pdf_metadata = parse_bool(args)?,
            "pdf_single_document" => p.pdf_single = parse_bool(args)?,
            "dxfpolygonmode" => p.dxf_polygon_mode = parse_bool(args)?,
            "dxfimperialunits" => {
                p.dxf_units = if parse_bool(args)? {
                    DxfUnits::Inch
                } else {
                    DxfUnits::Mm
                };
            }
            "dxfusepcbnewfont" => {
                p.text_mode = if parse_bool(args)? {
                    PlotTextMode::Default
                } else {
                    PlotTextMode::Native
                };
            }
            // This actually was never used...
            "pscolor" => {
                if !matches!(args.first(), Some(Node::Symbol(_) | Node::Str(_))) {
                    return Err(bad(S, "expecting a symbol"));
                }
                end(args, 1, S)?;
            }
            "psnegative" => p.negative = parse_bool(args)?,
            "plot_black_and_white" => p.black_and_white = parse_bool(args)?,
            // Legacy token; no longer supported.
            "plotinvisibletext" => {
                parse_bool(args)?;
            }
            "sketchpadsonfab" => p.sketch_pads_on_fab_layers = parse_bool(args)?,
            "plotpadnumbers" => p.plot_pad_numbers = parse_bool(args)?,
            "hidednponfab" => p.hide_dnp_fps_on_fab_layers = parse_bool(args)?,
            "sketchdnponfab" => p.sketch_dnp_fps_on_fab_layers = parse_bool(args)?,
            "crossoutdnponfab" => p.crossout_dnp_fps_on_fab_layers = parse_bool(args)?,
            "subtractmaskfromsilk" => p.subtract_mask_from_silk = parse_bool(args)?,
            "outputformat" => {
                p.format =
                    PlotFormat::from_int(parse_int(args, PlotFormat::FIRST, PlotFormat::LAST)?);
            }
            "mirror" => p.mirror = parse_bool(args)?,
            "drillshape" => p.drill_marks = DrillMarks::from_int(parse_int(args, 0, 2)?),
            "scaleselection" => p.scale_selection = parse_int(args, 0, 4)?,
            "outputdirectory" => {
                // A dir name can be like a number.
                p.output_directory = args
                    .first()
                    .and_then(atom)
                    .ok_or_else(|| bad(S, "expecting a symbol or number"))?
                    .to_string();
                end(args, 1, S)?;
            }
            // Skip unknown or outdated plot parameter.
            _ => {}
        }
    }
    Ok(p)
}
