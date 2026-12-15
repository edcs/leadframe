// Ported from KiCad: pcbnew/pcb_text.h, pcbnew/pcb_text.cpp (PCB_TEXT, GetDrawRotation, Compare), common/eda_text.cpp @ 2608f6001b
// Deliberate differences: the text's position and angle live in the `EdaText` and are the values the file gave, which inside a footprint are relative to it; the footprint family adds the baked board-frame values. A hidden board text isn't kept, as in KiCad, which makes it visible on load.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::EdaAngle;

use crate::eda_text::EdaText;
use crate::{Kiid, PcbLayerId};

/// `PCB_TEXT`: the text of `gr_text`, and of `fp_text` inside a footprint.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub text: EdaText,
    pub layer: PcbLayerId,
    /// `(layer "..." knockout)`.
    pub knockout: bool,
    pub locked: bool,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Text {
    /// `PCB_TEXT( nullptr )`: on F.Cu, as `BOARD_ITEM` defaults every item.
    fn default() -> Self {
        Text {
            uuid: None,
            text: EdaText::default(),
            layer: PcbLayerId::F_CU,
            knockout: false,
            locked: false,
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Text {
    /// `PCB_TEXT::GetTextAngle`, with no parent footprint.
    pub fn text_angle(&self) -> EdaAngle {
        self.text.attributes.angle
    }

    /// `PCB_TEXT::GetDrawRotation`: the angle the text is drawn at. In a footprint a text that
    /// keeps upright is turned into `(-90, 90]`.
    pub fn draw_rotation(&self, in_footprint: bool) -> EdaAngle {
        let mut rotation = self.text_angle();
        if in_footprint && self.text.attributes.keep_upright {
            while rotation.0 > 90.0 {
                rotation = rotation - EdaAngle::ANGLE_180;
            }
            while rotation.0 <= -90.0 {
                rotation = rotation + EdaAngle::ANGLE_180;
            }
            rotation
        } else {
            rotation.normalized()
        }
    }

    /// `EDA_TEXT::Compare`, which is what `PCB_TEXT::Compare` is.
    pub fn compare(&self, other: &Text) -> Ordering {
        self.text.compare(&other.text)
    }

    /// Raw sub-nodes this item holds: none, because every token a text can hold is typed.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
