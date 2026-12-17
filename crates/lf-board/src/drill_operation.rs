// Ported from KiCad: pcbnew/drill/drill_operation.h, pcbnew/drill/drill_span.h @ 2608f6001b
// Deliberate differences: an operation names its source by the board's item key rather than holding a pointer to the item as well. `DRILL_SPAN` itself lives in `padstack`, where a drill map reads it; its layer helpers and ordering are here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! One machining action, and the query that selects them.

use std::cmp::Ordering;

use lf_geom::{EdaAngle, Vector2I};

use crate::PcbLayerId;
use crate::kiid::ItemId;
use crate::padstack::{DrillSpan, PostMachiningMode, PostMachiningProps};
use crate::pcb_track::is_copper_layer_lower_than;

/// `HOLE_ATTRIBUTE`: the hole's function, for comments in drill files and chart rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum HoleAttribute {
    #[default]
    Unknown = 0,
    ViaThrough = 1,
    ViaBuried = 2,
    ViaBackdrill = 3,
    Pad = 4,
    PadCastellated = 5,
    PadPressfit = 6,
    Mechanical = 7,
    PadBackdrill = 8,
}

/// `DRILL_LAYER_PAIR`: the top and bottom layers.
pub type DrillLayerPair = (PcbLayerId, PcbLayerId);

impl DrillSpan {
    /// `DRILL_SPAN( start, end, backdrill, nonPlated )`.
    pub fn new(start: PcbLayerId, end: PcbLayerId, backdrill: bool, non_plated: bool) -> DrillSpan {
        DrillSpan {
            start_layer: start,
            end_layer: end,
            is_backdrill: backdrill,
            is_non_plated_file: non_plated,
        }
    }

    /// `TopLayer`: the higher of the two layers in the stack (B.Cu is the lowest).
    pub fn top_layer(&self) -> PcbLayerId {
        if is_copper_layer_lower_than(self.start_layer, self.end_layer) {
            self.end_layer
        } else {
            self.start_layer
        }
    }

    /// `BottomLayer`.
    pub fn bottom_layer(&self) -> PcbLayerId {
        if is_copper_layer_lower_than(self.start_layer, self.end_layer) {
            self.start_layer
        } else {
            self.end_layer
        }
    }

    /// `Pair`.
    pub fn pair(&self) -> DrillLayerPair {
        (self.top_layer(), self.bottom_layer())
    }
}

impl PartialOrd for DrillSpan {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DrillSpan {
    /// `DRILL_SPAN::operator<`: by top layer, bottom layer, backdrills first, the non-plated
    /// file first, then the stored layers.
    fn cmp(&self, other: &Self) -> Ordering {
        self.top_layer()
            .cmp(&other.top_layer())
            .then(self.bottom_layer().cmp(&other.bottom_layer()))
            .then(other.is_backdrill.cmp(&self.is_backdrill))
            .then(other.is_non_plated_file.cmp(&self.is_non_plated_file))
            .then(self.start_layer.cmp(&other.start_layer))
            .then(self.end_layer.cmp(&other.end_layer))
    }
}

/// `DRILL_OP_KIND`: which of the padstack's drills produced the operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DrillOpKind {
    #[default]
    PrimaryDrill = 0,
    SecondaryDrill = 1,
    TertiaryDrill = 2,
}

/// `DRILL_POST_MACHINING`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrillPostMachining {
    /// `m_Mode`; `None` is `UNKNOWN`.
    pub mode: Option<PostMachiningMode>,
    pub size: i32,
    pub depth: i32,
    pub angle: i32,
}

impl DrillPostMachining {
    /// `fromPadstack`.
    pub fn from_padstack(props: &PostMachiningProps) -> DrillPostMachining {
        DrillPostMachining {
            mode: props.mode,
            size: props.size,
            depth: props.depth,
            angle: props.angle,
        }
    }

    /// `static_cast<int>( m_Mode )`: `PAD_DRILL_POST_MACHINING_MODE` counts `UNKNOWN` first.
    pub fn mode_value(&self) -> i32 {
        match self.mode {
            None | Some(PostMachiningMode::Unknown) => 0,
            Some(PostMachiningMode::NotPostMachined) => 1,
            Some(PostMachiningMode::Counterbore) => 2,
            Some(PostMachiningMode::Countersink) => 3,
        }
    }

    /// `IsSet`.
    pub fn is_set(&self) -> bool {
        self.mode_value() != 0
    }
}

/// `DRILL_OPERATION`: one machining action, which is also one NC hit and one tool assignment.
#[derive(Debug, Clone, PartialEq)]
pub struct DrillOperation {
    pub kind: DrillOpKind,
    /// `m_SourceId`: the pad or via that owns the hole.
    pub source: ItemId,
    pub position: Vector2I,
    /// Source axes, never normalised to (width, length).
    pub size_xy: Vector2I,
    pub orientation: EdaAngle,
    pub diameter: i32,
    pub is_slot: bool,
    pub top_layer: PcbLayerId,
    pub bottom_layer: PcbLayerId,
    pub drill_start: PcbLayerId,
    pub drill_end: PcbLayerId,
    pub not_plated: bool,
    pub attribute: HoleAttribute,
    pub filled: bool,
    pub capped: bool,
    pub top_covered: bool,
    pub bottom_covered: bool,
    pub top_plugged: bool,
    pub bottom_plugged: bool,
    pub top_tented: bool,
    pub bottom_tented: bool,
    pub front_post_machining: DrillPostMachining,
    pub back_post_machining: DrillPostMachining,
    pub stub_length: Option<i32>,
}

impl DrillOperation {
    /// An operation with `DRILL_OPERATION`'s member defaults, owned by `source`.
    pub fn new(source: ItemId) -> DrillOperation {
        DrillOperation {
            kind: DrillOpKind::PrimaryDrill,
            source,
            position: Vector2I::default(),
            size_xy: Vector2I::default(),
            orientation: EdaAngle::ANGLE_0,
            diameter: 0,
            is_slot: false,
            top_layer: PcbLayerId::F_CU,
            bottom_layer: PcbLayerId::B_CU,
            drill_start: PcbLayerId::UNDEFINED,
            drill_end: PcbLayerId::UNDEFINED,
            not_plated: false,
            attribute: HoleAttribute::Unknown,
            filled: false,
            capped: false,
            top_covered: false,
            bottom_covered: false,
            top_plugged: false,
            bottom_plugged: false,
            top_tented: false,
            bottom_tented: false,
            front_post_machining: DrillPostMachining::default(),
            back_post_machining: DrillPostMachining::default(),
            stub_length: None,
        }
    }

    /// `Id`: the owner and the kind.
    pub fn id(&self) -> (ItemId, DrillOpKind) {
        (self.source, self.kind)
    }

    /// `IsBackdrill`.
    pub fn is_backdrill(&self) -> bool {
        self.kind != DrillOpKind::PrimaryDrill
    }
}

/// `DRILL_QUERY`: which operations `enumerate_drill_operations` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrillQuery {
    pub span: DrillSpan,
    /// Only non-plated holes: vias are suppressed, and for pads the flag is ignored when
    /// `merge_pth_npth` is set.
    pub non_plated_only: bool,
    /// Plated and non-plated together, as the merged drill file does.
    pub merge_pth_npth: bool,
    /// Pad backdrills and post-machining.
    pub pad_machining: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_order_by_their_layers_in_the_stack() {
        let through = DrillSpan::default();
        let blind = DrillSpan::new(PcbLayerId::F_CU, PcbLayerId::IN1_CU, false, false);
        let back = DrillSpan::new(PcbLayerId::B_CU, PcbLayerId::IN1_CU, true, false);
        // The top is F.Cu for both; In1.Cu (4) sorts before B.Cu (2) only by number, which
        // is what `operator<` compares.
        assert_eq!(blind.bottom_layer(), PcbLayerId::IN1_CU);
        assert!(through < blind);
        assert_eq!(back.top_layer(), PcbLayerId::IN1_CU);
        assert_eq!(back.bottom_layer(), PcbLayerId::B_CU);
        assert!(through < back);
    }
}
