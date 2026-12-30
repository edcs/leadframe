// Ported from KiCad: common/eda_text.cpp (EDA_TEXT::Format), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (formatLayer, formatLayers, formatPolyPts, formatRenderCache), common/io/kicad/kicad_io_utils.cpp (FormatUuid, FormatCustomProperties) @ e3efa3e
// Deliberate differences: KiCad prints to the output formatter; these functions build the node and the board writer prettifies the whole tree. A render cache is written from the glyphs the item holds, where KiCad lays the text out again (the board is laid out again when it is read with a font lookup), and a glyph outline with holes is written as the outline followed by its holes, where KiCad unions and fractures the glyph into one outline first: KiCad's parser reads the same shape back, and the conformance gate compares caches by shape. Text colour and hyperlink are never written, as `CTL_OMIT_COLOR` and `CTL_OMIT_HYPERLINK` say for items in a board file, and they aren't in the model. Text for a replica (`write_board_transport`) names `F.Cu` and `B.Cu` for an item other than a zone on the outer pair, where a save writes `*.Cu`, which reads back on every copper layer.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pieces every drawing item writes: text effects, layers, polygon points, UUID and
//! custom properties.

use std::collections::BTreeMap;

use lf_board::{Board, EdaText, HorizAlign, Kiid, LayerSet, PcbLayerId, RenderCache, VertAlign};
use lf_geom::{ShapeLineChain, format_angle, format_double};
use lf_sexpr::Node;

use super::header::{boolean, list, num, sym, text};

/// `MAX_CU_LAYERS`.
const MAX_CU_LAYERS: usize = 32;

/// `FormatUuid`.
pub(super) fn format_uuid(uuid: &Kiid) -> Node {
    list("uuid", vec![text(&uuid.as_string())])
}

/// `FormatCustomProperties`: in key order, as the item's map holds them.
pub(super) fn format_custom_properties(props: &BTreeMap<String, String>, out: &mut Vec<Node>) {
    for (key, value) in props {
        out.push(list("custom_property", vec![text(key), text(value)]));
    }
}

/// `formatLayer`.
pub(super) fn format_layer(layer: PcbLayerId, knockout: bool) -> Node {
    let mut args = vec![text(&layer.name())];
    if knockout {
        args.push(sym("knockout"));
    }
    list("layer", args)
}

/// `LSET::AllCuMask( aCuLayerCount )`: the front and back layers and the inner ones between.
fn all_cu_mask(count: usize) -> LayerSet {
    if count >= MAX_CU_LAYERS {
        return LayerSet::all_cu_mask();
    }
    let mut mask = LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]);
    for n in 0..count.saturating_sub(2) {
        mask.set(PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n as i32));
    }
    mask
}

/// `formatLayers( aLayerMask, false )`: the layers an item is on, with the wildcard names for
/// the pairs.
pub(super) fn format_layers(mask: LayerSet, board: Option<&Board>) -> Node {
    format_layers_for(mask, board, false, false)
}

/// `formatLayers( aLayerMask, aEnumerateLayers, aIsZone )`: with `enumerate` every layer is
/// named; for a zone the front and back copper pair is `F&B.Cu`.
pub(super) fn format_layers_for(
    mask: LayerSet,
    board: Option<&Board>,
    enumerate: bool,
    is_zone: bool,
) -> Node {
    let cu_all = LayerSet::all_cu_mask();
    let fr_bk = LayerSet::from_layers(&[PcbLayerId::B_CU, PcbLayerId::F_CU]);
    let pairs = [
        (
            LayerSet::from_layers(&[PcbLayerId::B_ADHES, PcbLayerId::F_ADHES]),
            "*.Adhes",
        ),
        (
            LayerSet::from_layers(&[PcbLayerId::B_PASTE, PcbLayerId::F_PASTE]),
            "*.Paste",
        ),
        (
            LayerSet::from_layers(&[PcbLayerId::B_SILKS, PcbLayerId::F_SILKS]),
            "*.SilkS",
        ),
        (
            LayerSet::from_layers(&[PcbLayerId::B_MASK, PcbLayerId::F_MASK]),
            "*.Mask",
        ),
        (
            LayerSet::from_layers(&[PcbLayerId::B_CRTYD, PcbLayerId::F_CRTYD]),
            "*.CrtYd",
        ),
        (
            LayerSet::from_layers(&[PcbLayerId::B_FAB, PcbLayerId::F_FAB]),
            "*.Fab",
        ),
    ];
    let cu_board_mask = all_cu_mask(board.map_or(MAX_CU_LAYERS, |b| b.layers.copper_layer_count()));

    let mut mask = mask;
    let mut names: Vec<String> = Vec::new();
    if !enumerate {
        // If all copper layers present on the board are enabled, then output the wildcard.
        if mask.0 & cu_board_mask.0 == cu_board_mask.0 {
            names.push("*.Cu".into());
            // Clear all copper bits because pads might have internal layers that aren't part
            // of the board enabled, and we don't want to output those if we already output
            // the wildcard.
            mask.0 &= !cu_all.0;
        } else if mask.0 & cu_board_mask.0 == fr_bk.0 && (is_zone || !crate::writer::replica_text())
        {
            // An item other than a zone on the outer pair is written `*.Cu`, which reads back on
            // every copper layer. Text for transport names the two layers instead, so a reader
            // gets the item's own layers.
            names.push(if is_zone { "F&B.Cu" } else { "*.Cu" }.into());
            mask.0 &= !fr_bk.0;
        }
        for (pair, name) in pairs {
            if mask.0 & pair.0 == pair.0 {
                names.push(name.into());
                mask.0 &= !pair.0;
            }
        }
    }
    // Output any individual layers not handled in wildcard combos above.
    for id in 0..PcbLayerId::COUNT {
        let layer = PcbLayerId(id);
        if mask.contains(layer) {
            names.push(layer.name());
        }
    }
    list("layers", names.iter().map(|n| text(n)).collect())
}

/// `formatPolyPts`.
pub(super) fn format_poly_pts(chain: &ShapeLineChain) -> Node {
    debug_assert!(chain.check().is_ok(), "{:?}", chain.check());
    let mut items = vec![sym("pts")];
    let mut i = 0;
    while i < chain.point_count() {
        match chain.arc_index(i) {
            None => {
                let p = chain.points[i];
                items.push(list("xy", vec![num(p.x), num(p.y)]));
            }
            Some(index) => {
                let arc = &chain.arcs[index];
                let point = |name: &str, p: lf_geom::Vector2I| list(name, vec![num(p.x), num(p.y)]);
                items.push(list(
                    "arc",
                    vec![
                        point("start", arc.start),
                        point("mid", arc.mid),
                        point("end", arc.end),
                    ],
                ));
                loop {
                    i += 1;
                    if i >= chain.point_count() || chain.arc_index(i) != Some(index) {
                        break;
                    }
                }
                i -= 1;
            }
        }
        i += 1;
    }
    Node::List(items)
}

/// `EDA_TEXT::Format`.
pub(super) fn format_eda_text(t: &EdaText) -> Node {
    let a = &t.attributes;
    let mut font = vec![sym("font")];
    if !a.font_name.is_empty() {
        font.push(list("face", vec![text(&a.font_name)]));
    }
    // Text size, height first.
    font.push(list("size", vec![num(a.size.y), num(a.size.x)]));
    if a.line_spacing != 1.0 {
        font.push(list(
            "line_spacing",
            vec![Node::Number(format_double(a.line_spacing))],
        ));
    }
    if !t.auto_thickness() {
        font.push(list("thickness", vec![num(a.stroke_width)]));
    }
    if a.bold {
        font.push(boolean("bold", true));
    }
    if a.italic {
        font.push(boolean("italic", true));
    }

    let mut effects = vec![sym("effects"), Node::List(font)];
    if a.mirrored || a.h_align != HorizAlign::Center || a.v_align != VertAlign::Center {
        let mut justify = vec![sym("justify")];
        if a.h_align != HorizAlign::Center {
            justify.push(sym(if a.h_align == HorizAlign::Left {
                "left"
            } else {
                "right"
            }));
        }
        if a.v_align != VertAlign::Center {
            justify.push(sym(if a.v_align == VertAlign::Top {
                "top"
            } else {
                "bottom"
            }));
        }
        if a.mirrored {
            justify.push(sym("mirror"));
        }
        effects.push(Node::List(justify));
    }
    Node::List(effects)
}

/// `formatRenderCache`; `rotation` is the item's draw rotation. `CALLBACK_GAL::DrawGlyph`
/// calls back once per outline of each glyph, so each outline is a `polygon` of its own; an
/// overbar is already an oval outline in the cache. An outline with holes is written as its
/// outline and then its holes, each a `pts` list, where KiCad fractures the holes into the
/// outline first: KiCad's parser reads the further lists as holes, so the shape is the same.
pub(super) fn format_render_cache(cache: &RenderCache, rotation: lf_geom::EdaAngle) -> Node {
    let mut items = vec![
        sym("render_cache"),
        text(&cache.text),
        Node::Number(format_angle(rotation.0)),
    ];
    for outline in cache.glyphs.iter().flat_map(|glyph| &glyph.polys) {
        let mut polygon = vec![sym("polygon")];
        for chain in outline {
            polygon.push(format_poly_pts(chain));
        }
        items.push(Node::List(polygon));
    }
    Node::List(items)
}
