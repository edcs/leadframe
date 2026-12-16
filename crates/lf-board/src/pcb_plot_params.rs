// Ported from KiCad: pcbnew/pcb_plot_params.cpp (PCB_PLOT_PARAMS::PCB_PLOT_PARAMS, SetGerberPrecision, SetSvgPrecision), pcbnew/pcb_plot_params.h, include/plotters/plotter.h (PLOT_FORMAT, DXF_UNITS, DXF_OUTLINE_MODE, PLOT_TEXT_MODE), include/plotters/plotter_png.h, common/jobs/job_export_pcb_svg.h, common/jobs/job_export_pcb_drill.h @ 2608f6001b
// Deliberate differences: only the parameters a board file reads or writes are modelled. The ones that exist for the plot dialogs and jobs (colour settings, background colour, scale and auto scale, fine scale adjustment, width adjustment, the skipped-NPTH flag, the reference, value and footprint-text flags, the sketch pad line width, the SVG fit-page flag, the multi-layer DXF flag and the layers-to-export list) are left out. The plot-on-all-layers sequence is held as a layer set, because the board writer only ever turns it back into a set.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::LayerSet;
use crate::PcbLayerId;

/// `GBR_DEFAULT_PRECISION`.
pub const GBR_DEFAULT_PRECISION: i32 = 6;
/// `SVG_PRECISION_MIN`.
pub const SVG_PRECISION_MIN: i32 = 3;
/// `SVG_PRECISION_MAX`.
pub const SVG_PRECISION_MAX: i32 = 6;
/// `SVG_PRECISION_DEFAULT`.
pub const SVG_PRECISION_DEFAULT: i32 = 4;
/// `DEFAULT_PNG_DPI`.
pub const DEFAULT_PNG_DPI: i32 = 300;
/// `MIN_PNG_DPI`.
pub const MIN_PNG_DPI: i32 = 72;
/// `MAX_PNG_DPI`.
pub const MAX_PNG_DPI: i32 = 2400;

/// `PLOT_FORMAT`, with the integer a board file stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotFormat {
    Hpgl = 0,
    Gerber = 1,
    Post = 2,
    Dxf = 3,
    Pdf = 4,
    Svg = 5,
    Png = 6,
}

impl PlotFormat {
    pub const FIRST: i32 = 0;
    pub const LAST: i32 = 6;

    /// `static_cast<PLOT_FORMAT>` of a value already clamped to `FIRST..=LAST`.
    pub fn from_int(v: i32) -> PlotFormat {
        match v {
            0 => PlotFormat::Hpgl,
            1 => PlotFormat::Gerber,
            2 => PlotFormat::Post,
            3 => PlotFormat::Dxf,
            4 => PlotFormat::Pdf,
            5 => PlotFormat::Svg,
            _ => PlotFormat::Png,
        }
    }
}

/// `DRILL_MARKS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillMarks {
    NoDrillShape = 0,
    SmallDrillShape = 1,
    FullDrillShape = 2,
}

impl DrillMarks {
    /// `static_cast<DRILL_MARKS>` of a value already clamped to 0 to 2.
    pub fn from_int(v: i32) -> DrillMarks {
        match v {
            0 => DrillMarks::NoDrillShape,
            1 => DrillMarks::SmallDrillShape,
            _ => DrillMarks::FullDrillShape,
        }
    }
}

/// `PLOT_TEXT_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotTextMode {
    Stroke,
    Native,
    Phantom,
    Default,
}

/// `DXF_OUTLINE_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DxfOutlineMode {
    Sketch = 0,
    Filled = 1,
}

/// `DXF_UNITS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DxfUnits {
    Inch,
    Mm,
}

/// `PCB_PLOT_PARAMS`.
#[derive(Debug, Clone, PartialEq)]
pub struct PcbPlotParams {
    pub use_gerber_protel_extensions: bool,
    pub gerber_disable_apert_macros: bool,
    pub use_gerber_x2_format: bool,
    pub include_gerber_netlist_info: bool,
    pub create_gerber_job_file: bool,
    pub gerber_precision: i32,
    pub dashed_line_dash_ratio: f64,
    pub dashed_line_gap_ratio: f64,
    pub svg_precision: i32,
    pub png_dpi: i32,
    pub png_antialias: bool,
    pub plot_drawing_sheet: bool,
    pub dxf_plot_mode: DxfOutlineMode,
    pub dxf_polygon_mode: bool,
    pub dxf_units: DxfUnits,
    pub use_aux_origin: bool,
    pub negative: bool,
    pub a4_output: bool,
    pub sketch_pads_on_fab_layers: bool,
    pub hide_dnp_fps_on_fab_layers: bool,
    pub sketch_dnp_fps_on_fab_layers: bool,
    pub crossout_dnp_fps_on_fab_layers: bool,
    pub plot_pad_numbers: bool,
    pub subtract_mask_from_silk: bool,
    pub format: PlotFormat,
    pub mirror: bool,
    pub drill_marks: DrillMarks,
    pub scale_selection: i32,
    pub text_mode: PlotTextMode,
    pub output_directory: String,
    /// `m_layerSelection`.
    pub layer_selection: LayerSet,
    /// `m_plotOnAllLayersSequence`, as a set.
    pub plot_on_all_layers: LayerSet,
    pub pdf_front_fp_property_popups: bool,
    pub pdf_back_fp_property_popups: bool,
    pub pdf_metadata: bool,
    pub pdf_single: bool,
    pub black_and_white: bool,
    /// `m_plotViaOnMaskLayer`: deprecated, only set when a legacy file has `viasonmask`.
    pub plot_via_on_mask_layer: Option<bool>,
}

impl Default for PcbPlotParams {
    /// `PCB_PLOT_PARAMS::PCB_PLOT_PARAMS`.
    fn default() -> Self {
        PcbPlotParams {
            use_gerber_protel_extensions: false,
            gerber_disable_apert_macros: false,
            use_gerber_x2_format: true,
            include_gerber_netlist_info: true,
            create_gerber_job_file: true,
            gerber_precision: GBR_DEFAULT_PRECISION,
            dashed_line_dash_ratio: 12.0,
            dashed_line_gap_ratio: 3.0,
            svg_precision: SVG_PRECISION_DEFAULT,
            png_dpi: DEFAULT_PNG_DPI,
            png_antialias: true,
            plot_drawing_sheet: false,
            dxf_plot_mode: DxfOutlineMode::Filled,
            dxf_polygon_mode: true,
            dxf_units: DxfUnits::Inch,
            use_aux_origin: false,
            negative: false,
            a4_output: false,
            sketch_pads_on_fab_layers: false,
            hide_dnp_fps_on_fab_layers: false,
            sketch_dnp_fps_on_fab_layers: true,
            crossout_dnp_fps_on_fab_layers: true,
            plot_pad_numbers: false,
            subtract_mask_from_silk: false,
            format: PlotFormat::Gerber,
            mirror: false,
            drill_marks: DrillMarks::SmallDrillShape,
            scale_selection: 1,
            text_mode: PlotTextMode::Default,
            output_directory: String::new(),
            layer_selection: LayerSet::from_layers(&[
                PcbLayerId::F_SILKS,
                PcbLayerId::B_SILKS,
                PcbLayerId::F_MASK,
                PcbLayerId::B_MASK,
                PcbLayerId::F_PASTE,
                PcbLayerId::B_PASTE,
                PcbLayerId::EDGE_CUTS,
            ]) | LayerSet::all_cu_mask(),
            plot_on_all_layers: LayerSet::new(),
            pdf_front_fp_property_popups: true,
            pdf_back_fp_property_popups: true,
            pdf_metadata: true,
            pdf_single: false,
            black_and_white: true,
            plot_via_on_mask_layer: None,
        }
    }
}

impl PcbPlotParams {
    /// `SetGerberPrecision`: only 5 and 6 are accepted.
    pub fn set_gerber_precision(&mut self, precision: i32) {
        self.gerber_precision = if precision == GBR_DEFAULT_PRECISION - 1 {
            GBR_DEFAULT_PRECISION - 1
        } else {
            GBR_DEFAULT_PRECISION
        };
    }

    /// `SetSvgPrecision`.
    pub fn set_svg_precision(&mut self, precision: u32) {
        self.svg_precision =
            precision.clamp(SVG_PRECISION_MIN as u32, SVG_PRECISION_MAX as u32) as i32;
    }
}
