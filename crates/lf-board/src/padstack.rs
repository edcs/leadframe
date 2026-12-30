// Ported from KiCad: pcbnew/padstack.h, pcbnew/padstack.cpp (PADSTACK: the constructor, SHAPE_PROPS, CopperLayer, ForEachUniqueLayer, EffectiveLayerFor, GetMaxHoleSize, HasExplicitDefinitionForLayer, FlipLayers, Size, SetSize, Shape, SetShape, Offset, AnchorShape, SetAnchorShape, TrapezoidDeltaSize, RoundRectRadiusRatio, SetRoundRectRadiusRatio, ChamferRatio, SetChamferRatio, ChamferPositions, Clearance, SolderMaskMargin, SolderPasteMargin, SolderPasteMarginRatio, ZoneConnection, ThermalSpokeWidth, ThermalGap, DefaultThermalSpokeAngleForShape, ThermalSpokeAngle, SetThermalSpokeAngle, Primitives, AddPrimitive, ClearPrimitives), pcbnew/pad_utils.cpp (RemoveAllDrillsFromPadstack), include/layer_ids.h (IsFrontLayer, IsBackLayer, IsNonCopperLayer), libs/kimath/include/convert_basic_shapes_to_polygon.h (RECT_CHAMFER_POSITIONS), pcbnew/zones.h (ZONE_CONNECTION), pcbnew/drill/drill_span.h (DRILL_SPAN), the backdrill accessors (findBackdrillDrill, backdrillWriteSlot, clearBackdrillSide, GetBackdrillMode, SetBackdrillMode, GetBackdrillSize, SetBackdrillSize, GetBackdrillEndLayer, SetBackdrillEndLayer) @ 97647cd
// Deliberate differences: the copper layer properties are kept in a map ordered by layer, where KiCad's is unordered; the custom-mode loop over unique layers therefore visits them front to back. The padstack's own orientation (`m_orientation`) is a cache of the parent's angle and isn't kept, nor is the custom IPC name, which a board file never holds. A zone connection is kept as its `ZONE_CONNECTION` number. A custom pad's primitive keeps the geometry its file gave, in the pad's frame, and whether it is a proxy (`gr_bbox`, `gr_vector`).
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::{EdaAngle, Vector2I};

use crate::eda_text::orientation;
use crate::{LayerSet, PcbLayerId, Shape};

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

/// `PAD_SHAPE`. The discriminants are KiCad's, which the pad comparator orders by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PadShape {
    Circle = 0,
    Rectangle = 1,
    Oval = 2,
    Trapezoid = 3,
    RoundRect = 4,
    /// A rectangle with chamfered corners (and the other corners rounded).
    ChamferedRect = 5,
    /// A shape made of primitives.
    Custom = 6,
}

/// `CUSTOM_SHAPE_ZONE_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomShapeZoneMode {
    Outline,
    Convexhull,
}

/// `RECT_CHAMFER_POSITIONS`, kept with the polygon builders in `lf_geom::shape_polygon`.
pub const RECT_NO_CHAMFER: i32 = 0;
pub use lf_geom::shape_polygon::{
    RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT, RECT_CHAMFER_TOP_LEFT,
    RECT_CHAMFER_TOP_RIGHT,
};

/// `ZONE_CONNECTION::INHERITED`.
pub const ZONE_CONNECTION_INHERITED: i32 = -1;

/// `magic_enum::enum_cast<ZONE_CONNECTION>`: a number that names a zone connection.
pub fn zone_connection_from_int(value: i32) -> Option<i32> {
    (-1..=3).contains(&value).then_some(value)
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

/// `BACKDRILL_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdrillMode {
    NoBackdrill,
    Bottom,
    Top,
    Both,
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

/// `PADSTACK::MASK_LAYER_PROPS`: the overrides of one side's outer technical layers. `None`
/// means "use the parent's or the board's setting".
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MaskLayerProps {
    pub solder_mask_margin: Option<i32>,
    pub solder_paste_margin: Option<i32>,
    pub solder_paste_margin_ratio: Option<f64>,
    /// `has_solder_mask`: the side has mask (is not tented).
    pub has_solder_mask: Option<bool>,
    pub has_solder_paste: Option<bool>,
    pub has_covering: Option<bool>,
    pub has_plugging: Option<bool>,
}

/// `PADSTACK::SHAPE_PROPS`: a pad's shape on one copper layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeProps {
    pub shape: PadShape,
    /// The anchor's shape when `shape` is custom.
    pub anchor_shape: PadShape,
    /// The shape's size, or the anchor's for a custom shape.
    pub size: Vector2I,
    /// The offset of the shape's centre from the pad's (the hole).
    pub offset: Vector2I,
    pub round_rect_radius_ratio: f64,
    /// The chamfer as a ratio of the smaller of the two sides.
    pub chamfered_rect_ratio: f64,
    /// `RECT_CHAMFER_POSITIONS` bits.
    pub chamfered_rect_positions: i32,
    /// A trapezoid's delta: half of it squeezes one end and half widens the other.
    pub trapezoid_delta_size: Vector2I,
}

impl Default for ShapeProps {
    /// `SHAPE_PROPS::SHAPE_PROPS`.
    fn default() -> Self {
        ShapeProps {
            shape: PadShape::Circle,
            anchor_shape: PadShape::Rectangle,
            size: Vector2I::default(),
            offset: Vector2I::default(),
            round_rect_radius_ratio: 0.0,
            chamfered_rect_ratio: 0.0,
            chamfered_rect_positions: RECT_NO_CHAMFER,
            trapezoid_delta_size: Vector2I::default(),
        }
    }
}

/// One primitive of a custom pad shape, in the pad's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct PadPrimitive {
    pub shape: Shape,
    /// `IsProxyItem`: a number box (`gr_bbox`) or a spoke template (`gr_vector`).
    pub is_proxy_item: bool,
}

/// `PADSTACK::COPPER_LAYER_PROPS`: what can differ between copper layers. `None` means "use
/// the parent's or the rules' value".
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CopperLayerProps {
    pub shape: ShapeProps,
    /// A `ZONE_CONNECTION` number.
    pub zone_connection: Option<i32>,
    pub thermal_spoke_width: Option<i32>,
    /// An `EDA_ORIENTATION`, in `[0, 360)`.
    pub thermal_spoke_angle: Option<EdaAngle>,
    pub thermal_gap: Option<i32>,
    pub clearance: Option<i32>,
    /// The primitives of a custom shape.
    pub custom_shapes: Vec<PadPrimitive>,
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

/// `IsNonCopperLayer`: odd layer numbers, which takes in `UNDEFINED_LAYER` too.
pub fn is_non_copper_layer(layer: PcbLayerId) -> bool {
    layer.0 & 1 != 0 && layer.0 <= PcbLayerId::COUNT
}

/// `PADSTACK`.
#[derive(Debug, Clone, PartialEq)]
pub struct Padstack {
    mode: PadstackMode,
    /// `m_layerSet`: the board layers the padstack is on.
    pub layer_set: LayerSet,
    /// `m_copperProps`.
    copper_props: BTreeMap<PcbLayerId, CopperLayerProps>,
    /// `m_frontMaskProps`.
    pub front_outer: MaskLayerProps,
    /// `m_backMaskProps`.
    pub back_outer: MaskLayerProps,
    pub unconnected_layer_mode: UnconnectedLayerMode,
    pub custom_shape_in_zone_mode: CustomShapeZoneMode,
    /// `m_drill`.
    pub drill: DrillProps,
    /// `m_secondaryDrill`.
    pub secondary_drill: DrillProps,
    /// `m_tertiaryDrill`.
    pub tertiary_drill: DrillProps,
    pub front_post_machining: PostMachiningProps,
    pub back_post_machining: PostMachiningProps,
}

impl Padstack {
    /// `PADSTACK::ALL_LAYERS`.
    pub const ALL_LAYERS: PcbLayerId = PcbLayerId::F_CU;
    /// `PADSTACK::INNER_LAYERS`.
    pub const INNER_LAYERS: PcbLayerId = PcbLayerId::IN1_CU;

    /// `PADSTACK::PADSTACK( parent )`.
    pub fn new() -> Padstack {
        let all = CopperLayerProps {
            shape: ShapeProps::default(),
            zone_connection: Some(ZONE_CONNECTION_INHERITED),
            thermal_spoke_width: None,
            thermal_spoke_angle: Some(EdaAngle::ANGLE_45),
            thermal_gap: None,
            clearance: None,
            custom_shapes: Vec::new(),
        };
        let mut copper_props = BTreeMap::new();
        copper_props.insert(Self::ALL_LAYERS, all);
        Padstack {
            mode: PadstackMode::Normal,
            layer_set: LayerSet::new(),
            copper_props,
            front_outer: MaskLayerProps::default(),
            back_outer: MaskLayerProps::default(),
            unconnected_layer_mode: UnconnectedLayerMode::KeepAll,
            custom_shape_in_zone_mode: CustomShapeZoneMode::Outline,
            drill: DrillProps {
                shape: DrillShape::Circle,
                start: PcbLayerId::F_CU,
                end: PcbLayerId::B_CU,
                ..DrillProps::undefined()
            },
            secondary_drill: DrillProps::undefined(),
            tertiary_drill: DrillProps::undefined(),
            front_post_machining: PostMachiningProps::default(),
            back_post_machining: PostMachiningProps::default(),
        }
    }

    /// `PADSTACK::findBackdrillDrill`: the drill that holds one side's backdrill. A side is
    /// found by its start layer (F.Cu is the top, B.Cu the bottom), not by its slot, and is
    /// present when its size is positive.
    fn backdrill_slot(&self, top: bool) -> Option<&DrillProps> {
        let side = if top {
            PcbLayerId::F_CU
        } else {
            PcbLayerId::B_CU
        };
        [&self.secondary_drill, &self.tertiary_drill]
            .into_iter()
            .find(|d| d.size.x > 0 && d.start == side)
    }

    /// `PADSTACK::backdrillWriteSlot`: the slot one side is written into, which is the one
    /// already holding it, or else the canonical one (the top's is the secondary drill, the
    /// bottom's the tertiary), unless that holds the other side already.
    fn backdrill_write_slot(&mut self, top: bool) -> &mut DrillProps {
        let side = if top {
            PcbLayerId::F_CU
        } else {
            PcbLayerId::B_CU
        };
        let other_side = if top {
            PcbLayerId::B_CU
        } else {
            PcbLayerId::F_CU
        };
        let holder = [&self.secondary_drill, &self.tertiary_drill]
            .into_iter()
            .position(|d| d.size.x > 0 && d.start == side);
        let (home, other) = if top { (0, 1) } else { (1, 0) };
        let slot = match holder {
            Some(i) => i,
            None => {
                let home_drill = if home == 0 {
                    &self.secondary_drill
                } else {
                    &self.tertiary_drill
                };
                if home_drill.size.x > 0 && home_drill.start == other_side {
                    other
                } else {
                    home
                }
            }
        };
        if slot == 0 {
            &mut self.secondary_drill
        } else {
            &mut self.tertiary_drill
        }
    }

    /// `PADSTACK::clearBackdrillSide`: every slot that starts on this side loses its size.
    fn clear_backdrill_side(&mut self, top: bool) {
        let side = if top {
            PcbLayerId::F_CU
        } else {
            PcbLayerId::B_CU
        };
        for d in [&mut self.secondary_drill, &mut self.tertiary_drill] {
            if d.start == side {
                d.size = Vector2I::new(0, 0);
            }
        }
    }

    /// `PADSTACK::GetBackdrillMode`.
    pub fn backdrill_mode(&self) -> BackdrillMode {
        match (
            self.backdrill_slot(true).is_some(),
            self.backdrill_slot(false).is_some(),
        ) {
            (true, true) => BackdrillMode::Both,
            (true, false) => BackdrillMode::Top,
            (false, true) => BackdrillMode::Bottom,
            (false, false) => BackdrillMode::NoBackdrill,
        }
    }

    /// `PADSTACK::SetBackdrillMode`: a side wanted gets a round drill from its outer layer, one
    /// layer deep and 1.1 times the primary drill (cut to whole internal units) unless it has
    /// those already; a side not wanted is cleared.
    pub fn set_backdrill_mode(&mut self, mode: BackdrillMode) {
        let primary = self.drill.size;
        let apply = |this: &mut Padstack, top: bool, want: bool| {
            if want {
                let start = if top {
                    PcbLayerId::F_CU
                } else {
                    PcbLayerId::B_CU
                };
                let drill = this.backdrill_write_slot(top);
                drill.start = start;
                drill.shape = DrillShape::Circle;
                if drill.end == PcbLayerId::UNDEFINED {
                    drill.end = drill.start;
                }
                if drill.size.x <= 0 {
                    // `VECTOR2I * double` is a `VECTOR2D`, which the assignment casts back
                    // to integers by truncating.
                    drill.size = Vector2I::new(
                        (f64::from(primary.x) * 1.1) as i32,
                        (f64::from(primary.y) * 1.1) as i32,
                    );
                }
            } else {
                this.clear_backdrill_side(top);
            }
        };
        apply(
            self,
            true,
            matches!(mode, BackdrillMode::Top | BackdrillMode::Both),
        );
        apply(
            self,
            false,
            matches!(mode, BackdrillMode::Bottom | BackdrillMode::Both),
        );
    }

    /// `PADSTACK::GetBackdrillSize`: one side's, when it has one.
    pub fn backdrill_size(&self, top: bool) -> Option<i32> {
        self.backdrill_slot(top).map(|d| d.size.x)
    }

    /// `PADSTACK::SetBackdrillSize`: a size gives the side a round drill of that size from its
    /// outer layer; none clears the side.
    pub fn set_backdrill_size(&mut self, top: bool, size: Option<i32>) {
        match size {
            Some(size) => {
                let start = if top {
                    PcbLayerId::F_CU
                } else {
                    PcbLayerId::B_CU
                };
                let drill = self.backdrill_write_slot(top);
                drill.size = Vector2I::new(size, size);
                drill.shape = DrillShape::Circle;
                drill.start = start;
            }
            None => self.clear_backdrill_side(top),
        }
    }

    /// `PADSTACK::GetBackdrillEndLayer`: the layer one side must cut, undefined when it has no
    /// backdrill.
    pub fn backdrill_end_layer(&self, top: bool) -> PcbLayerId {
        self.backdrill_slot(top)
            .map_or(PcbLayerId::UNDEFINED, |d| d.end)
    }

    /// `PADSTACK::SetBackdrillEndLayer`: an undefined layer clears the side, as a backdrill
    /// with no layer to cut doesn't exist.
    pub fn set_backdrill_end_layer(&mut self, top: bool, layer: PcbLayerId) {
        if layer == PcbLayerId::UNDEFINED {
            self.clear_backdrill_side(top);
            return;
        }
        let start = if top {
            PcbLayerId::F_CU
        } else {
            PcbLayerId::B_CU
        };
        let drill = self.backdrill_write_slot(top);
        drill.end = layer;
        drill.start = start;
    }

    pub fn mode(&self) -> PadstackMode {
        self.mode
    }

    /// `PADSTACK::SetMode`.
    pub fn set_mode(&mut self, mode: PadstackMode) {
        self.mode = mode;
    }

    /// Sets the mode and the copper layers' shapes, leaving no other entry. An entry keeps
    /// what else it had (its clearance, thermal settings and primitives). A new one starts, as
    /// the pad dialog starts it on a change of mode, from what the inner layers or F.Cu read.
    pub fn replace_copper_layers(
        &mut self,
        mode: PadstackMode,
        shapes: impl IntoIterator<Item = (PcbLayerId, ShapeProps)>,
    ) {
        let copper = shapes
            .into_iter()
            .map(|(layer, shape)| {
                let inner = layer != PcbLayerId::F_CU
                    && layer != PcbLayerId::B_CU
                    && layer != Self::INNER_LAYERS;
                let from = self.copper_props.get(&layer).unwrap_or_else(|| {
                    self.copper_layer(if inner {
                        Self::INNER_LAYERS
                    } else {
                        PcbLayerId::F_CU
                    })
                });
                let props = CopperLayerProps {
                    shape,
                    ..from.clone()
                };
                (layer, props)
            })
            .collect();
        self.mode = mode;
        self.copper_props = copper;
    }

    /// `PADSTACK::CopperLayer( aLayer ) const`: the entry a layer reads.
    pub fn copper_layer(&self, layer: PcbLayerId) -> &CopperLayerProps {
        let props = &self.copper_props;
        match self.mode {
            PadstackMode::FrontInnerBack => {
                if is_front_layer(layer)
                    && let Some(p) = props.get(&PcbLayerId::F_CU)
                {
                    return p;
                } else if is_back_layer(layer)
                    && let Some(p) = props.get(&PcbLayerId::B_CU)
                {
                    return p;
                } else if let Some(p) = props.get(&Self::INNER_LAYERS) {
                    return p;
                }
            }
            PadstackMode::Custom => {
                if is_front_layer(layer)
                    && let Some(p) = props.get(&PcbLayerId::F_CU)
                {
                    return p;
                } else if is_back_layer(layer)
                    && let Some(p) = props.get(&PcbLayerId::B_CU)
                {
                    return p;
                }
                if let Some(p) = props.get(&layer) {
                    return p;
                }
                // Fall back to ALL_LAYERS, or after a flip that renamed the only entry from
                // F.Cu to B.Cu, to whatever entry is first.
                return props
                    .get(&Self::ALL_LAYERS)
                    .or_else(|| props.values().next())
                    .expect("a padstack has a copper layer entry");
            }
            PadstackMode::Normal => {}
        }
        props
            .get(&Self::ALL_LAYERS)
            .or_else(|| props.values().next())
            .expect("a padstack has a copper layer entry")
    }

    /// `PADSTACK::CopperLayer( aLayer )`: the entry a layer writes. A layer that has no entry
    /// of its own starts one from the entry it read until now.
    pub fn copper_layer_mut(&mut self, layer: PcbLayerId) -> &mut CopperLayerProps {
        if self.mode == PadstackMode::Normal {
            return self.copper_props.entry(Self::ALL_LAYERS).or_default();
        }
        let mut key = layer;
        if self.mode == PadstackMode::FrontInnerBack {
            key = if is_front_layer(layer) {
                PcbLayerId::F_CU
            } else if is_back_layer(layer) {
                PcbLayerId::B_CU
            } else {
                Self::INNER_LAYERS
            };
        }
        // A write for an undefined non-copper layer must land where the readers look. Copper
        // layers keep their own entry, which per-layer padstacks rely on.
        if self.mode == PadstackMode::Custom && is_non_copper_layer(layer) {
            let read = self.read_key(layer);
            return self
                .copper_props
                .get_mut(&read)
                .expect("the entry a layer reads exists");
        }
        // A layer without an entry reads through to another one, so a new entry starts from
        // what was read.
        let reads_through = self.copper_props.contains_key(&Self::ALL_LAYERS)
            || (self.mode == PadstackMode::Custom && !self.copper_props.is_empty());
        if !self.copper_props.contains_key(&key) && reads_through {
            let inherited = self.copper_layer(layer).clone();
            self.copper_props.insert(key, inherited);
        }
        self.copper_props.entry(key).or_default()
    }

    /// The key of the entry `copper_layer( layer )` returns.
    fn read_key(&self, layer: PcbLayerId) -> PcbLayerId {
        let target: *const CopperLayerProps = self.copper_layer(layer);
        self.copper_props
            .iter()
            .find(|(_, p)| std::ptr::eq(*p, target))
            .map(|(k, _)| *k)
            .expect("the entry a layer reads is in the map")
    }

    /// `PADSTACK::ForEachUniqueLayer`: F.Cu for a normal padstack; F.Cu, the inner layers and
    /// B.Cu for front/inner/back; every layer with an entry for a custom one.
    pub fn unique_layers(&self) -> Vec<PcbLayerId> {
        match self.mode {
            PadstackMode::Normal => vec![Self::ALL_LAYERS],
            PadstackMode::FrontInnerBack => {
                vec![PcbLayerId::F_CU, Self::INNER_LAYERS, PcbLayerId::B_CU]
            }
            PadstackMode::Custom => self.copper_props.keys().copied().collect(),
        }
    }

    /// `PADSTACK::EffectiveLayerFor`: the unique layer whose shape `layer` takes.
    pub fn effective_layer_for(&self, layer: PcbLayerId) -> PcbLayerId {
        if self.mode == PadstackMode::Normal {
            return Self::ALL_LAYERS;
        }
        if self.mode == PadstackMode::FrontInnerBack || is_non_copper_layer(layer) {
            let candidate = if is_front_layer(layer) {
                PcbLayerId::F_CU
            } else if is_back_layer(layer) {
                PcbLayerId::B_CU
            } else {
                Self::INNER_LAYERS
            };
            // In custom mode only a side the pad defines.
            if self.mode == PadstackMode::FrontInnerBack
                || self.copper_props.contains_key(&candidate)
            {
                return candidate;
            }
        }
        if self.copper_props.contains_key(&layer) {
            return layer;
        }
        if self.copper_props.contains_key(&Self::ALL_LAYERS) {
            return Self::ALL_LAYERS;
        }
        self.copper_props
            .keys()
            .next()
            .copied()
            .unwrap_or(Self::ALL_LAYERS)
    }

    /// `PADSTACK::GetMaxHoleSize`: the drill's, or any wider machining's or backdrill's.
    pub fn max_hole_size(&self) -> i32 {
        let mut size = self.drill.size.x;
        for side in [&self.front_post_machining, &self.back_post_machining] {
            if !matches!(
                side.mode,
                None | Some(PostMachiningMode::NotPostMachined | PostMachiningMode::Unknown)
            ) {
                size = size.max(side.size);
            }
        }
        for drill in [&self.secondary_drill, &self.tertiary_drill] {
            if drill.start != PcbLayerId::UNDEFINED && drill.end != PcbLayerId::UNDEFINED {
                size = size.max(drill.size.x);
            }
        }
        size
    }

    /// `PADSTACK::HasExplicitDefinitionForLayer`.
    pub fn has_explicit_definition_for_layer(&self, layer: PcbLayerId) -> bool {
        self.copper_props.contains_key(&layer)
    }

    /// `PADSTACK::Size`.
    pub fn size(&self, layer: PcbLayerId) -> Vector2I {
        self.copper_layer(layer).shape.size
    }

    /// `PADSTACK::SetSize`: a negative side becomes zero.
    pub fn set_size(&mut self, size: Vector2I, layer: PcbLayerId) {
        let size = Vector2I::new(size.x.max(0), size.y.max(0));
        self.copper_layer_mut(layer).shape.size = size;
    }

    /// `PADSTACK::Shape`.
    pub fn shape(&self, layer: PcbLayerId) -> PadShape {
        self.copper_layer(layer).shape.shape
    }

    /// `PADSTACK::SetShape`.
    pub fn set_shape(&mut self, shape: PadShape, layer: PcbLayerId) {
        self.copper_layer_mut(layer).shape.shape = shape;
    }

    /// `PADSTACK::Offset`.
    pub fn offset(&self, layer: PcbLayerId) -> Vector2I {
        self.copper_layer(layer).shape.offset
    }

    /// `PADSTACK::Offset` for writing.
    pub fn offset_mut(&mut self, layer: PcbLayerId) -> &mut Vector2I {
        &mut self.copper_layer_mut(layer).shape.offset
    }

    /// `PADSTACK::AnchorShape`.
    pub fn anchor_shape(&self, layer: PcbLayerId) -> PadShape {
        self.copper_layer(layer).shape.anchor_shape
    }

    /// `PADSTACK::SetAnchorShape`.
    pub fn set_anchor_shape(&mut self, shape: PadShape, layer: PcbLayerId) {
        self.copper_layer_mut(layer).shape.anchor_shape = shape;
    }

    /// `PADSTACK::TrapezoidDeltaSize`.
    pub fn trapezoid_delta_size(&self, layer: PcbLayerId) -> Vector2I {
        self.copper_layer(layer).shape.trapezoid_delta_size
    }

    /// `PADSTACK::TrapezoidDeltaSize` for writing.
    pub fn trapezoid_delta_size_mut(&mut self, layer: PcbLayerId) -> &mut Vector2I {
        &mut self.copper_layer_mut(layer).shape.trapezoid_delta_size
    }

    /// `PADSTACK::RoundRectRadiusRatio`.
    pub fn round_rect_radius_ratio(&self, layer: PcbLayerId) -> f64 {
        self.copper_layer(layer).shape.round_rect_radius_ratio
    }

    /// `PADSTACK::SetRoundRectRadiusRatio`.
    pub fn set_round_rect_radius_ratio(&mut self, ratio: f64, layer: PcbLayerId) {
        self.copper_layer_mut(layer).shape.round_rect_radius_ratio = ratio;
    }

    /// `PADSTACK::ChamferRatio`.
    pub fn chamfer_ratio(&self, layer: PcbLayerId) -> f64 {
        self.copper_layer(layer).shape.chamfered_rect_ratio
    }

    /// `PADSTACK::SetChamferRatio`.
    pub fn set_chamfer_ratio(&mut self, ratio: f64, layer: PcbLayerId) {
        self.copper_layer_mut(layer).shape.chamfered_rect_ratio = ratio;
    }

    /// `PADSTACK::ChamferPositions`.
    pub fn chamfer_positions(&self, layer: PcbLayerId) -> i32 {
        self.copper_layer(layer).shape.chamfered_rect_positions
    }

    /// `PADSTACK::ChamferPositions` for writing.
    pub fn chamfer_positions_mut(&mut self, layer: PcbLayerId) -> &mut i32 {
        &mut self.copper_layer_mut(layer).shape.chamfered_rect_positions
    }

    /// `PADSTACK::SetChamferPositions`.
    pub fn set_chamfer_positions(&mut self, positions: i32, layer: PcbLayerId) {
        self.copper_layer_mut(layer).shape.chamfered_rect_positions = positions;
    }

    /// `PADSTACK::Clearance`.
    pub fn clearance(&self, layer: PcbLayerId) -> Option<i32> {
        self.copper_layer(layer).clearance
    }

    /// `PADSTACK::Clearance` for writing.
    pub fn clearance_mut(&mut self, layer: PcbLayerId) -> &mut Option<i32> {
        &mut self.copper_layer_mut(layer).clearance
    }

    /// The mask properties a layer's side reads: the front's for anything not on the back.
    fn outer(&self, layer: PcbLayerId) -> &MaskLayerProps {
        if is_back_layer(layer) && !is_front_layer(layer) {
            &self.back_outer
        } else {
            &self.front_outer
        }
    }

    fn outer_mut(&mut self, layer: PcbLayerId) -> &mut MaskLayerProps {
        if is_back_layer(layer) && !is_front_layer(layer) {
            &mut self.back_outer
        } else {
            &mut self.front_outer
        }
    }

    /// `PADSTACK::SolderMaskMargin`.
    pub fn solder_mask_margin(&self, layer: PcbLayerId) -> Option<i32> {
        self.outer(layer).solder_mask_margin
    }

    /// `PADSTACK::SolderMaskMargin` for writing.
    pub fn solder_mask_margin_mut(&mut self, layer: PcbLayerId) -> &mut Option<i32> {
        &mut self.outer_mut(layer).solder_mask_margin
    }

    /// `PADSTACK::SolderPasteMargin`.
    pub fn solder_paste_margin(&self, layer: PcbLayerId) -> Option<i32> {
        self.outer(layer).solder_paste_margin
    }

    /// `PADSTACK::SolderPasteMargin` for writing.
    pub fn solder_paste_margin_mut(&mut self, layer: PcbLayerId) -> &mut Option<i32> {
        &mut self.outer_mut(layer).solder_paste_margin
    }

    /// `PADSTACK::SolderPasteMarginRatio`.
    pub fn solder_paste_margin_ratio(&self, layer: PcbLayerId) -> Option<f64> {
        self.outer(layer).solder_paste_margin_ratio
    }

    /// `PADSTACK::SolderPasteMarginRatio` for writing.
    pub fn solder_paste_margin_ratio_mut(&mut self, layer: PcbLayerId) -> &mut Option<f64> {
        &mut self.outer_mut(layer).solder_paste_margin_ratio
    }

    /// `PADSTACK::ZoneConnection`.
    pub fn zone_connection(&self, layer: PcbLayerId) -> Option<i32> {
        self.copper_layer(layer).zone_connection
    }

    /// `PADSTACK::ZoneConnection` for writing.
    pub fn zone_connection_mut(&mut self, layer: PcbLayerId) -> &mut Option<i32> {
        &mut self.copper_layer_mut(layer).zone_connection
    }

    /// `PADSTACK::ThermalSpokeWidth`.
    pub fn thermal_spoke_width(&self, layer: PcbLayerId) -> Option<i32> {
        self.copper_layer(layer).thermal_spoke_width
    }

    /// `PADSTACK::ThermalSpokeWidth` for writing.
    pub fn thermal_spoke_width_mut(&mut self, layer: PcbLayerId) -> &mut Option<i32> {
        &mut self.copper_layer_mut(layer).thermal_spoke_width
    }

    /// `PADSTACK::ThermalGap`.
    pub fn thermal_gap(&self, layer: PcbLayerId) -> Option<i32> {
        self.copper_layer(layer).thermal_gap
    }

    /// `PADSTACK::ThermalGap` for writing.
    pub fn thermal_gap_mut(&mut self, layer: PcbLayerId) -> &mut Option<i32> {
        &mut self.copper_layer_mut(layer).thermal_gap
    }

    /// `PADSTACK::DefaultThermalSpokeAngleForShape`: 45 degrees for a round pad (or a custom
    /// pad with a round anchor), 90 for the others.
    pub fn default_thermal_spoke_angle_for_shape(&self, layer: PcbLayerId) -> EdaAngle {
        let mut shape = self.shape(layer);
        if shape == PadShape::Custom {
            shape = self.anchor_shape(layer);
        }
        if shape == PadShape::Circle {
            EdaAngle::ANGLE_45
        } else {
            EdaAngle::ANGLE_90
        }
    }

    /// `PADSTACK::ThermalSpokeAngle`.
    pub fn thermal_spoke_angle(&self, layer: PcbLayerId) -> EdaAngle {
        match self.copper_layer(layer).thermal_spoke_angle {
            Some(angle) => angle,
            None => self.default_thermal_spoke_angle_for_shape(layer),
        }
    }

    /// `PADSTACK::SetThermalSpokeAngle`: kept as an `EDA_ORIENTATION`.
    pub fn set_thermal_spoke_angle(&mut self, angle: EdaAngle, layer: PcbLayerId) {
        self.copper_layer_mut(layer).thermal_spoke_angle = Some(orientation(angle));
    }

    /// `PADSTACK::Primitives`.
    pub fn primitives(&self, layer: PcbLayerId) -> &[PadPrimitive] {
        &self.copper_layer(layer).custom_shapes
    }

    /// `PADSTACK::Primitives` for writing.
    pub fn primitives_mut(&mut self, layer: PcbLayerId) -> &mut Vec<PadPrimitive> {
        &mut self.copper_layer_mut(layer).custom_shapes
    }

    /// Every layer's primitives, for changing them all.
    pub fn all_primitives_mut(&mut self) -> impl Iterator<Item = &mut PadPrimitive> {
        self.copper_props
            .values_mut()
            .flat_map(|props| props.custom_shapes.iter_mut())
    }

    /// `PADSTACK::AddPrimitive`.
    pub fn add_primitive(&mut self, primitive: PadPrimitive, layer: PcbLayerId) {
        self.copper_layer_mut(layer).custom_shapes.push(primitive);
    }

    /// `PADSTACK::ClearPrimitives`.
    pub fn clear_primitives(&mut self, layer: PcbLayerId) {
        self.copper_layer_mut(layer).custom_shapes.clear();
    }

    /// `PADSTACK::FlipLayers`: the padstack's layers move to the other side, `flip_layer`
    /// being the board's (or the standard) layer pairing.
    pub fn flip_layers(&mut self, flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId) {
        match self.mode {
            PadstackMode::FrontInnerBack => {
                let mut old = std::mem::take(&mut self.copper_props);
                let mut take = |layer| old.remove(&layer).unwrap_or_default();
                let (front, inner, back) = (
                    take(PcbLayerId::F_CU),
                    take(Self::INNER_LAYERS),
                    take(PcbLayerId::B_CU),
                );
                self.copper_props
                    .insert(flip_layer(PcbLayerId::F_CU), front);
                self.copper_props.insert(Self::INNER_LAYERS, inner);
                self.copper_props.insert(flip_layer(PcbLayerId::B_CU), back);
            }
            PadstackMode::Custom => {
                let old = std::mem::take(&mut self.copper_props);
                for (layer, props) in old {
                    self.copper_props.insert(flip_layer(layer), props);
                }
            }
            PadstackMode::Normal => {}
        }

        std::mem::swap(&mut self.front_outer, &mut self.back_outer);

        for drill in [
            &mut self.drill,
            &mut self.secondary_drill,
            &mut self.tertiary_drill,
        ] {
            drill.start = flip_layer(drill.start);
            drill.end = flip_layer(drill.end);
        }

        std::mem::swap(
            &mut self.front_post_machining,
            &mut self.back_post_machining,
        );
    }

    /// `PAD_UTILS::RemoveAllDrillsFromPadstack`: no hole, so no drilling of any kind.
    pub fn remove_all_drills(&mut self) {
        self.drill = DrillProps::undefined();
        self.secondary_drill = DrillProps::undefined();
        self.tertiary_drill = DrillProps::undefined();
        self.front_post_machining = PostMachiningProps::default();
        self.back_post_machining = PostMachiningProps::default();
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

    #[test]
    fn a_new_layer_entry_starts_from_the_one_it_read() {
        // Every property, not just the one written, comes from the entry read until now.
        let mut p = Padstack::new();
        p.set_shape(PadShape::RoundRect, PcbLayerId::F_CU);
        p.set_round_rect_radius_ratio(0.25, PcbLayerId::F_CU);
        p.set_mode(PadstackMode::FrontInnerBack);
        p.set_size(d(400), PcbLayerId::B_CU);
        assert_eq!(p.shape(PcbLayerId::B_CU), PadShape::RoundRect);
        assert_eq!(p.round_rect_radius_ratio(PcbLayerId::B_CU), 0.25);
        // The inherited zone connection is copied too.
        assert_eq!(
            p.zone_connection(PcbLayerId::B_CU),
            Some(ZONE_CONNECTION_INHERITED)
        );
    }

    #[test]
    fn flipping_swaps_the_outer_sides_and_the_drill_layers() {
        let mut p = Padstack::new();
        p.set_mode(PadstackMode::FrontInnerBack);
        p.set_size(d(600), PcbLayerId::F_CU);
        p.set_size(d(400), PcbLayerId::B_CU);
        p.front_outer.has_solder_mask = Some(true);
        let flip = |l: PcbLayerId| match l {
            PcbLayerId::F_CU => PcbLayerId::B_CU,
            PcbLayerId::B_CU => PcbLayerId::F_CU,
            other => other,
        };
        p.flip_layers(&flip);
        assert_eq!(p.size(PcbLayerId::F_CU), d(400));
        assert_eq!(p.size(PcbLayerId::B_CU), d(600));
        assert_eq!(p.back_outer.has_solder_mask, Some(true));
        assert_eq!(p.front_outer.has_solder_mask, None);
        assert_eq!(p.drill.start, PcbLayerId::B_CU);
        assert_eq!(p.drill.end, PcbLayerId::F_CU);
    }

    #[test]
    fn the_default_spoke_angle_follows_the_shape() {
        let mut p = Padstack::new();
        assert_eq!(
            p.default_thermal_spoke_angle_for_shape(PcbLayerId::F_CU),
            EdaAngle::ANGLE_45
        );
        p.set_shape(PadShape::Custom, PcbLayerId::F_CU);
        // A custom pad's anchor is a rectangle until set.
        assert_eq!(
            p.default_thermal_spoke_angle_for_shape(PcbLayerId::F_CU),
            EdaAngle::ANGLE_90
        );
    }

    #[test]
    fn a_backdrill_mode_gives_each_side_its_own_drill() {
        let mut p = Padstack::new();
        p.drill.size = Vector2I::new(300_000, 300_000);
        assert_eq!(p.backdrill_mode(), BackdrillMode::NoBackdrill);
        p.set_backdrill_mode(BackdrillMode::Both);
        assert_eq!(p.backdrill_mode(), BackdrillMode::Both);
        // The top takes the secondary slot and the bottom the tertiary, one layer deep, at
        // 1.1 times the hole.
        assert_eq!(p.secondary_drill.start, PcbLayerId::F_CU);
        assert_eq!(p.secondary_drill.end, PcbLayerId::F_CU);
        assert_eq!(p.tertiary_drill.start, PcbLayerId::B_CU);
        assert_eq!(p.backdrill_size(true), Some(330_000));
        assert_eq!(p.backdrill_end_layer(false), PcbLayerId::B_CU);
        p.set_backdrill_mode(BackdrillMode::Top);
        assert_eq!(p.backdrill_size(false), None);
        assert_eq!(p.backdrill_end_layer(false), PcbLayerId::UNDEFINED);
        // A clear end layer clears the side.
        p.set_backdrill_end_layer(true, PcbLayerId::UNDEFINED);
        assert_eq!(p.backdrill_mode(), BackdrillMode::NoBackdrill);
    }

    #[test]
    fn a_backdrill_finds_its_side_in_either_slot() {
        // KiCad 10 stored a top backdrill in the tertiary slot.
        let mut p = Padstack::new();
        p.tertiary_drill = DrillProps {
            size: Vector2I::new(400_000, 400_000),
            start: PcbLayerId::F_CU,
            end: PcbLayerId::IN1_CU,
            ..DrillProps::undefined()
        };
        assert_eq!(p.backdrill_mode(), BackdrillMode::Top);
        p.set_backdrill_size(true, Some(500_000));
        assert_eq!(p.tertiary_drill.size.x, 500_000);
        assert_eq!(p.secondary_drill.size.x, 0);
        // The bottom goes to its own home, and the top stays where it was.
        p.set_backdrill_mode(BackdrillMode::Both);
        assert_eq!(p.tertiary_drill.start, PcbLayerId::F_CU);
        assert_eq!(p.secondary_drill.start, PcbLayerId::B_CU);
    }
}
