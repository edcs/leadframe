// Ported from KiCad: pcbnew/pcb_textbox.h, pcbnew/pcb_textbox.cpp (PCB_TEXTBOX, GetLegacyTextMargin, Flip), common/eda_shape.cpp (Compare) @ 2608f6001b
// Deliberate differences: as for `Shape`, a text box holds the geometry its file gave. Its text angle is the one the file gave; KiCad keeps a separate library-frame copy that equals it at board level. A table cell is a text box in KiCad; the table family adds its own type.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::{FlipDirection, ShapePolySet, TransformTrs, Vector2I, ki_round};

use crate::eda_text::{EdaText, HorizAlign, VertAlign};
use crate::pcb_shape::{Shape, ShapeKind};
use crate::pcb_text::{is_side_specific, reflect_and_turn};
use crate::{Kiid, LayerType, PcbLayerId};

/// `PCB_TEXTBOX`: the text box of `gr_text_box`, and of `fp_text_box` inside a footprint.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub text: EdaText,
    /// The box: a rectangle (`start` and `end`) or a polygon (`poly`).
    pub shape: Shape,
    /// Left, top, right and bottom margins.
    pub margins: [i32; 4],
    /// `m_borderEnabled`.
    pub border: bool,
    pub knockout: bool,
    pub locked: bool,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for TextBox {
    /// `PCB_TEXTBOX( nullptr )`: a rectangle, with the text left aligned, and the margins the
    /// legacy rule gives.
    fn default() -> Self {
        let mut text = EdaText::default();
        text.attributes.h_align = HorizAlign::Left;
        text.attributes.v_align = VertAlign::Center;
        let shape = Shape {
            kind: ShapeKind::Rectangle,
            poly: ShapePolySet::default(),
            ..Shape::default()
        };
        let mut tb = TextBox {
            uuid: None,
            text,
            shape,
            margins: [0; 4],
            border: true,
            knockout: false,
            locked: false,
            custom_properties: BTreeMap::new(),
        };
        tb.margins = [tb.legacy_text_margin(); 4];
        tb
    }
}

impl TextBox {
    /// `PCB_TEXTBOX::Flip` in a footprint: the box flips as a shape does, then the library
    /// text angle reflects and turns half a turn, and the mirroring changes on a side-specific
    /// layer.
    pub fn fp_flip(
        &mut self,
        fp: &TransformTrs,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        self.shape
            .flip_lib(fp.inverse_apply(centre), direction, flip_layer);
        self.text.attributes.angle = reflect_and_turn(self.text.attributes.angle, direction);
        if is_side_specific(self.shape.layer, layer_type) {
            self.text.attributes.mirrored = !self.text.attributes.mirrored;
        }
    }

    /// `GetLegacyTextMargin`.
    pub fn legacy_text_margin(&self) -> i32 {
        ki_round(f64::from(self.shape.stroke.width) / 2.0)
            + ki_round(f64::from(self.text.attributes.size.y) * 0.75)
    }

    /// `PCB_SHAPE::Compare`, then `EDA_TEXT::Compare`, as `BOARD::cmp_drawings` does for a
    /// text box.
    pub fn compare(&self, other: &TextBox) -> Ordering {
        self.shape
            .compare(&other.shape)
            .then_with(|| self.text.compare(&other.text))
    }

    /// Raw sub-nodes this item holds: none, because every token a text box can hold is typed.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
