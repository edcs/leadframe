// Ported from KiCad: pcbnew/padstack.h, pcbnew/padstack.cpp (PADSTACK: the constructor, Size, SetSize, CopperLayer), include/layer_ids.h (IsFrontLayer, IsBackLayer), pcbnew/drill/drill_span.h (DRILL_SPAN) @ 2608f6001b
// Deliberate differences: only what a via's padstack holds is modelled: the copper size per layer, the drills, the post-machining and the outer-layer protection flags. A via's shape is always a circle, so a layer's size is one diameter kept as a point. The pad family adds the pad shape fields.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::Vector2I;

use crate::PcbLayerId;

/// `PADSTACK::MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadstackMode {
    Normal,
    FrontInnerBack,
    Custom,
}

/// `UNCONNECTED_LAYER_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnconnectedLayerMode {
    KeepAll,
    RemoveAll,
    RemoveExceptStartAndEnd,
    StartEndOnly,
}

/// `PAD_DRILL_SHAPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillShape {
    Undefined,
    Circle,
    Oblong,
}

/// `PADSTACK::DRILL_PROPS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrillProps {
    /// A drill diameter (x equals y), or the slot dimensions.
    pub size: Vector2I,
    pub shape: DrillShape,
    pub start: PcbLayerId,
    pub end: PcbLayerId,
    /// `is_filled`: `None` leaves it to the board.
    pub is_filled: Option<bool>,
    /// `is_capped`: `None` leaves it to the board.
    pub is_capped: Option<bool>,
}

impl DrillProps {
    /// A drill nobody has set: `DRILL_PROPS` with its member defaults.
    pub fn undefined() -> DrillProps {
        DrillProps {
            size: Vector2I::default(),
            shape: DrillShape::Undefined,
            start: PcbLayerId::UNDEFINED,
            end: PcbLayerId::UNDEFINED,
            is_filled: None,
            is_capped: None,
        }
    }
}

/// `PAD_DRILL_POST_MACHINING_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostMachiningMode {
    NotPostMachined,
    Counterbore,
    Countersink,
    Unknown,
}

/// `PADSTACK::POST_MACHINING_PROPS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PostMachiningProps {
    pub mode: Option<PostMachiningMode>,
    pub size: i32,
    pub depth: i32,
    /// In tenths of a degree.
    pub angle: i32,
}

/// The flags of `PADSTACK::MASK_LAYER_PROPS` that a via reads and writes. `None` means "use
/// the board's setting".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MaskLayerProps {
    /// `has_solder_mask`: the side has mask (is not tented).
    pub has_solder_mask: Option<bool>,
    pub has_covering: Option<bool>,
    pub has_plugging: Option<bool>,
}

/// `IsFrontLayer`.
pub fn is_front_layer(layer: PcbLayerId) -> bool {
    [
        PcbLayerId::F_CU,
        PcbLayerId::F_ADHES,
        PcbLayerId::F_PASTE,
        PcbLayerId::F_SILKS,
        PcbLayerId::F_MASK,
        PcbLayerId::F_CRTYD,
        PcbLayerId::F_FAB,
    ]
    .contains(&layer)
}

/// `IsBackLayer`.
pub fn is_back_layer(layer: PcbLayerId) -> bool {
    [
        PcbLayerId::B_CU,
        PcbLayerId::B_ADHES,
        PcbLayerId::B_PASTE,
        PcbLayerId::B_SILKS,
        PcbLayerId::B_MASK,
        PcbLayerId::B_CRTYD,
        PcbLayerId::B_FAB,
    ]
    .contains(&layer)
}

/// `PADSTACK`.
#[derive(Debug, Clone, PartialEq)]
pub struct Padstack {
    mode: PadstackMode,
    /// The copper size by layer (`m_copperProps`): `ALL_LAYERS` (F.Cu) always has an entry; the
    /// other modes add entries for the layers they set.
    sizes: BTreeMap<PcbLayerId, Vector2I>,
    pub unconnected_layer_mode: UnconnectedLayerMode,
    /// `m_drill`.
    pub drill: DrillProps,
    /// `m_secondaryDrill`.
    pub secondary_drill: DrillProps,
    /// `m_tertiaryDrill`.
    pub tertiary_drill: DrillProps,
    pub front_outer: MaskLayerProps,
    pub back_outer: MaskLayerProps,
    pub front_post_machining: PostMachiningProps,
    pub back_post_machining: PostMachiningProps,
}

impl PadstackMode {
    fn is_normal(self) -> bool {
        self == PadstackMode::Normal
    }
}

impl Padstack {
    /// `PADSTACK::ALL_LAYERS`.
    pub const ALL_LAYERS: PcbLayerId = PcbLayerId::F_CU;
    /// `PADSTACK::INNER_LAYERS`.
    pub const INNER_LAYERS: PcbLayerId = PcbLayerId::IN1_CU;

    /// `PADSTACK::PADSTACK( parent )`.
    pub fn new() -> Padstack {
        let mut sizes = BTreeMap::new();
        sizes.insert(Self::ALL_LAYERS, Vector2I::default());
        Padstack {
            mode: PadstackMode::Normal,
            sizes,
            unconnected_layer_mode: UnconnectedLayerMode::KeepAll,
            drill: DrillProps {
                shape: DrillShape::Circle,
                start: PcbLayerId::F_CU,
                end: PcbLayerId::B_CU,
                ..DrillProps::undefined()
            },
            secondary_drill: DrillProps::undefined(),
            tertiary_drill: DrillProps::undefined(),
            front_outer: MaskLayerProps::default(),
            back_outer: MaskLayerProps::default(),
            front_post_machining: PostMachiningProps::default(),
            back_post_machining: PostMachiningProps::default(),
        }
    }

    pub fn mode(&self) -> PadstackMode {
        self.mode
    }

    /// `PADSTACK::SetMode`.
    pub fn set_mode(&mut self, mode: PadstackMode) {
        self.mode = mode;
    }

    /// `PADSTACK::Size`: the entry `CopperLayer( layer )` reads.
    pub fn size(&self, layer: PcbLayerId) -> Vector2I {
        let all = self.sizes[&Self::ALL_LAYERS];
        let at = |key: PcbLayerId| self.sizes.get(&key).copied();
        match self.mode {
            PadstackMode::FrontInnerBack => {
                if is_front_layer(layer)
                    && let Some(s) = at(PcbLayerId::F_CU)
                {
                    s
                } else if is_back_layer(layer)
                    && let Some(s) = at(PcbLayerId::B_CU)
                {
                    s
                } else {
                    at(Self::INNER_LAYERS).unwrap_or(all)
                }
            }
            PadstackMode::Custom => {
                if is_front_layer(layer)
                    && let Some(s) = at(PcbLayerId::F_CU)
                {
                    s
                } else if is_back_layer(layer)
                    && let Some(s) = at(PcbLayerId::B_CU)
                {
                    s
                } else {
                    at(layer).unwrap_or(all)
                }
            }
            PadstackMode::Normal => all,
        }
    }

    /// `PADSTACK::SetSize`: a negative side becomes zero. The entry written is the one
    /// `CopperLayer( layer )` returns for writing.
    pub fn set_size(&mut self, size: Vector2I, layer: PcbLayerId) {
        let size = Vector2I::new(size.x.max(0), size.y.max(0));
        let key = match self.mode {
            m if m.is_normal() => Self::ALL_LAYERS,
            PadstackMode::FrontInnerBack => {
                if is_front_layer(layer) {
                    PcbLayerId::F_CU
                } else if is_back_layer(layer) {
                    PcbLayerId::B_CU
                } else {
                    Self::INNER_LAYERS
                }
            }
            _ => layer,
        };
        self.sizes.insert(key, size);
    }
}

impl Default for Padstack {
    fn default() -> Self {
        Padstack::new()
    }
}

/// `DRILL_SPAN`: the layers a drill map covers, and whether it is for backdrills or for the
/// unplated holes file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrillSpan {
    pub start_layer: PcbLayerId,
    pub end_layer: PcbLayerId,
    pub is_backdrill: bool,
    pub is_non_plated_file: bool,
}

impl Default for DrillSpan {
    /// `DRILL_SPAN()`: the whole board.
    fn default() -> Self {
        DrillSpan {
            start_layer: PcbLayerId::F_CU,
            end_layer: PcbLayerId::B_CU,
            is_backdrill: false,
            is_non_plated_file: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(n: i32) -> Vector2I {
        Vector2I::new(n, n)
    }

    #[test]
    fn a_normal_padstack_has_one_size_for_every_layer() {
        let mut p = Padstack::new();
        p.set_size(d(600), PcbLayerId::B_CU);
        assert_eq!(p.size(PcbLayerId::F_CU), d(600));
        assert_eq!(p.size(PcbLayerId::IN1_CU), d(600));
    }

    #[test]
    fn front_inner_back_gives_each_side_its_own_size() {
        let mut p = Padstack::new();
        p.set_size(d(600), PcbLayerId::F_CU);
        p.set_mode(PadstackMode::FrontInnerBack);
        p.set_size(d(500), Padstack::INNER_LAYERS);
        p.set_size(d(400), PcbLayerId::B_CU);
        assert_eq!(p.size(PcbLayerId::F_CU), d(600));
        assert_eq!(p.size(PcbLayerId(8)), d(500));
        assert_eq!(p.size(PcbLayerId::B_CU), d(400));
        // Mask layers follow the copper on their side.
        assert_eq!(p.size(PcbLayerId::B_MASK), d(400));
    }

    #[test]
    fn a_custom_padstack_keeps_a_size_per_layer_and_falls_back_to_the_first() {
        let mut p = Padstack::new();
        p.set_size(d(600), PcbLayerId::F_CU);
        p.set_mode(PadstackMode::Custom);
        p.set_size(d(500), PcbLayerId(6));
        assert_eq!(p.size(PcbLayerId(6)), d(500));
        assert_eq!(p.size(PcbLayerId::IN1_CU), d(600));
    }

    #[test]
    fn a_negative_size_is_stored_as_zero() {
        let mut p = Padstack::new();
        p.set_size(Vector2I::new(-5, 7), PcbLayerId::F_CU);
        assert_eq!(p.size(PcbLayerId::F_CU), Vector2I::new(0, 7));
    }
}
