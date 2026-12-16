// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseBOARD_unchecked, parseDIMENSION), pcbnew/board.cpp (BOARD::cmp_drawings) @ 2608f6001b
// Deliberate differences: KiCad has no raw nodes; it parses every top-level token into an item or fails. Here a top-level node of a family that isn't typed yet stays a raw node, and this module says where the writer files it: which container parseBOARD_unchecked would add it to, and its KICAD_T where that is the first sort key of the container's comparator.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Raw top-level nodes: where they go in the written file.

use lf_board::KicadT;
use lf_sexpr::Node;

use crate::writer::Section;

/// Where `format( const BOARD* )` writes a node with this head, and the node's KICAD_T when it
/// is a drawing, since `BOARD::cmp_drawings` compares types first. `None` for heads the writer
/// doesn't place (legacy sections such as `net` and `net_class`); the writer leaves those
/// behind the child before them.
pub fn raw_sort_key(node: &Node) -> Option<(Section, Option<KicadT>)> {
    let head = node.head()?;
    let drawing = |t| Some((Section::Drawings, Some(t)));
    match head {
        "general" => Some((Section::General, None)),
        // `page` is the name of `paper` in files up to 20200119.
        "paper" | "page" => Some((Section::Paper, None)),
        "title_block" => Some((Section::TitleBlock, None)),
        "layers" => Some((Section::Layers, None)),
        "setup" => Some((Section::Setup, None)),
        "property" => Some((Section::Properties, None)),
        "variants" => Some((Section::Variants, None)),
        "footprint" | "module" => Some((Section::Footprints, None)),
        "gr_arc" | "gr_curve" | "gr_line" | "gr_poly" | "gr_circle" | "gr_rect" | "gr_ellipse"
        | "gr_ellipse_arc" => drawing(KicadT::PcbShapeT),
        "image" => drawing(KicadT::PcbReferenceImageT),
        "gr_text" => drawing(KicadT::PcbTextT),
        "gr_text_box" => drawing(KicadT::PcbTextboxT),
        "table" => drawing(KicadT::PcbTableT),
        "barcode" => drawing(KicadT::PcbBarcodeT),
        "dimension" => drawing(dimension_type(node)),
        "target" => drawing(KicadT::PcbTargetT),
        "grid_item" => drawing(KicadT::PcbGridItemT),
        "drill_chart" => drawing(KicadT::PcbDrillChartT),
        "drill_map" => drawing(KicadT::PcbDrillMapT),
        "stackup_table" => drawing(KicadT::PcbStackupTableT),
        "point" => Some((Section::Points, None)),
        "segment" | "arc" | "via" => Some((Section::Tracks, None)),
        "zone" => Some((Section::Zones, None)),
        "group" => Some((Section::Groups, None)),
        "generated" => Some((Section::Generators, None)),
        "constraint" => Some((Section::Constraints, None)),
        "net_chains" => Some((Section::NetChains, None)),
        "embedded_fonts" => Some((Section::EmbeddedFonts, None)),
        "embedded_files" => Some((Section::EmbeddedFiles, None)),
        _ => None,
    }
}

/// The dimension class `parseDIMENSION` makes: from `(type ...)`, or aligned when the file is
/// older than dimension types.
fn dimension_type(node: &Node) -> KicadT {
    let kind = node
        .children()
        .iter()
        .find(|c| c.head() == Some("type"))
        .and_then(|c| match c.children().first() {
            Some(Node::Symbol(s)) => Some(s.as_str()),
            _ => None,
        });
    match kind {
        Some("orthogonal") => KicadT::PcbDimOrthogonalT,
        Some("leader") => KicadT::PcbDimLeaderT,
        Some("center") => KicadT::PcbDimCenterT,
        Some("radial") => KicadT::PcbDimRadialT,
        _ => KicadT::PcbDimAlignedT,
    }
}
