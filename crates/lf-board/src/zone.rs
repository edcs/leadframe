// Ported from KiCad: pcbnew/zone.h, pcbnew/zone.cpp (ZONE: the constructor, cmp_zones, compareZoneOutlines, UnFill, GetFirstLayer, GetLayer, IsOnCopperLayer, SetNetCode, SetNet, SetLayer, SetFillMode, SetLayerSet, SetBorderDisplayStyle, AddPolygon, IsIsland, Move, Rotate, OnFootprintTransformed, Flip, Mirror, GetLocalClearance), pcbnew/zone_settings.h, pcbnew/zone_settings.cpp (ZONE_SETTINGS defaults, ExportSetting), pcbnew/zones.h (ZONE_CONNECTION and the zone constants), pcbnew/teardrop/teardrop_types.h (TEARDROP_TYPE), common/lset.cpp (LSET::UIOrder) @ 717864d
// Deliberate differences: (1) The zone keeps no caches: no bounding box, hatch lines, triangulation, filled-area hash, island polygons or fill flags, and no "needs refill" state. (2) A zone's net is its name, with `None` for the unconnected net (net code 0); `GetNetCode() < 1` reads as `net.is_none()`. (3) The fills are plain polygon sets, so the polylines KiCad's `SHAPE_LINE_CHAIN::Append( SHAPE_ARC )` makes from an arc aren't built: an arc keeps its three points, and `TotalVertices` and the vertex order of `compareZoneOutlines` count those. (4) A zone's constructor takes the defaults of a default `ZONE_SETTINGS` (what a board with no zone defaults of its own gives) rather than the board's own defaults. (5) The footprint Flip mirrors the outline about the footprint-relative axis start but does not mirror the fills: `OnFootprintTransformed` empties them straight after.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use lf_geom::{EdaAngle, FlipDirection, ShapeLineChain, ShapePolySet, Vector2I, mm_to_iu};

use crate::{Kiid, LayerSet, PcbLayerId, ZoneLayerProperties};

/// `ZONE_BORDER_DISPLAY_STYLE`, in the enum's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ZoneBorderDisplayStyle {
    NoHatch,
    DiagonalFull,
    DiagonalEdge,
    InvisibleBorder,
}

/// `ZONE_FILL_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ZoneFillMode {
    Polygons,
    HatchPattern,
    CopperThieving,
}

/// `ZONE_CONNECTION` without the inherited value, which a zone never holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ZoneConnection {
    None,
    Thermal,
    Full,
    ThtThermal,
}

/// `ZONE_SETTINGS::CORNER_SMOOTHING`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CornerSmoothing {
    NoSmoothing,
    Chamfer,
    Fillet,
}

/// `ISLAND_REMOVAL_MODE`; the number is what the file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IslandRemovalMode {
    Always,
    Never,
    Area,
}

/// `PLACEMENT_SOURCE_T`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlacementSource {
    Sheetname,
    ComponentClass,
    GroupPlacement,
    DesignBlock,
}

/// `TEARDROP_TYPE`, in the enum's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TeardropType {
    None,
    Unspecified,
    ViaPad,
    TrackEnd,
}

/// `THIEVING_PATTERN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ThievingPattern {
    Dots,
    Squares,
    Hatch,
}

/// `THIEVING_SETTINGS`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThievingSettings {
    pub pattern: ThievingPattern,
    pub element_size: i32,
    pub gap: i32,
    pub line_width: i32,
    pub stagger: bool,
    pub orientation: EdaAngle,
}

/// `REPEAT_LAYOUT_OPTIONS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepeatLayoutOptions {
    pub copy_routing: bool,
    pub connected_routing_only: bool,
    pub copy_placement: bool,
    pub copy_other_items: bool,
    pub group_items: bool,
    pub include_locked_items: bool,
    /// `m_anchor`: `None` for `niluuid`.
    pub anchor: Option<Kiid>,
}

impl Default for RepeatLayoutOptions {
    fn default() -> Self {
        RepeatLayoutOptions {
            copy_routing: true,
            connected_routing_only: false,
            copy_placement: true,
            copy_other_items: true,
            group_items: false,
            include_locked_items: true,
            anchor: None,
        }
    }
}

/// `ZONE_BORDER_HATCH_MINDIST_MM` and `ZONE_BORDER_HATCH_MAXDIST_MM`.
const BORDER_HATCH_MIN_MM: f64 = 0.1;
const BORDER_HATCH_MAX_MM: f64 = 2.0;

/// `ZONE`: a copper zone, a rule area (keepout or placement area) or a teardrop area.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none, as for a teardrop zone, which KiCad writes without one. The item's arena key can
    /// differ: the reader gives a duplicate or missing UUID a free key of its own.
    pub uuid: Option<Kiid>,
    /// The net's name; `None` for the unconnected net.
    pub net: Option<String>,
    /// `m_layerSet`. Changed through [`Zone::set_layer_set`], which empties the fills.
    layers: LayerSet,
    pub locked: bool,
    /// `m_zoneName`.
    pub name: String,
    /// `m_priority`, an unsigned value KiCad prints with `%d`.
    pub priority: u32,
    /// `m_borderStyle`.
    pub border_style: ZoneBorderDisplayStyle,
    /// `m_borderHatchPitch`.
    pub border_hatch_pitch: i32,
    /// `m_teardropType`.
    pub teardrop_type: TeardropType,
    /// `m_PadConnection`.
    pub pad_connection: ZoneConnection,
    /// `m_ZoneClearance`; read it through [`Zone::local_clearance`].
    pub zone_clearance: i32,
    /// `m_ZoneMinThickness`.
    pub min_thickness: i32,
    /// `m_isRuleArea`.
    pub is_rule_area: bool,
    pub placement_area_enabled: bool,
    pub placement_area_source_type: PlacementSource,
    pub placement_area_source: String,
    /// `m_linkSet`: `None` for `niluuid`.
    pub link_set: Option<Kiid>,
    /// `m_repeatOptions`.
    pub repeat_options: RepeatLayoutOptions,
    pub do_not_allow_zone_fills: bool,
    pub do_not_allow_vias: bool,
    pub do_not_allow_tracks: bool,
    pub do_not_allow_pads: bool,
    pub do_not_allow_footprints: bool,
    /// `m_isFilled`.
    pub is_filled: bool,
    /// `m_fillMode`; set it through [`Zone::set_fill_mode`].
    fill_mode: ZoneFillMode,
    pub thermal_relief_gap: i32,
    pub thermal_relief_spoke_width: i32,
    pub corner_smoothing: CornerSmoothing,
    pub corner_radius: i32,
    pub island_removal_mode: IslandRemovalMode,
    /// `m_minIslandArea`, in square internal units.
    pub min_island_area: i64,
    pub hatch_thickness: i32,
    pub hatch_gap: i32,
    pub hatch_orientation: EdaAngle,
    pub hatch_smoothing_level: i32,
    pub hatch_smoothing_value: f64,
    /// 1 for `hatch_thickness`, 0 for `min_thickness`.
    pub hatch_border_algorithm: i32,
    pub hatch_hole_min_area: f64,
    pub thieving: ThievingSettings,
    /// `m_layerProperties`.
    pub layer_properties: BTreeMap<PcbLayerId, ZoneLayerProperties>,
    /// `m_Poly`: the outline, then its holes, as one polygon.
    pub outline: ShapePolySet,
    /// `m_FilledPolysList`: the fill of each layer the zone is on.
    pub filled: BTreeMap<PcbLayerId, ShapePolySet>,
    /// `m_insulatedIslands`: the indices of the fill polygons that are islands.
    pub islands: BTreeMap<PcbLayerId, BTreeSet<usize>>,
    pub custom_properties: BTreeMap<String, String>,
    /// The stored fill no longer matches the zone's settings: an edit changed them and the
    /// fill was kept, as KiCad keeps it with automatic refill off. Never written to the file;
    /// a board read from one starts with it clear.
    pub fill_stale: bool,
}

impl Default for Zone {
    /// `ZONE( parent )` followed by the `ZONE_SETTINGS()` export it does: no layer, no net,
    /// the polygon fill, thermal pad connection and a diagonal-edge border.
    fn default() -> Self {
        let min_thickness = mm_to_iu(0.25);
        Zone {
            uuid: None,
            net: None,
            layers: LayerSet::new(),
            locked: false,
            name: String::new(),
            priority: 0,
            border_style: ZoneBorderDisplayStyle::DiagonalEdge,
            border_hatch_pitch: mm_to_iu(0.5),
            teardrop_type: TeardropType::None,
            pad_connection: ZoneConnection::Thermal,
            zone_clearance: mm_to_iu(0.5),
            min_thickness,
            is_rule_area: false,
            placement_area_enabled: false,
            placement_area_source_type: PlacementSource::Sheetname,
            placement_area_source: String::new(),
            link_set: None,
            repeat_options: RepeatLayoutOptions::default(),
            do_not_allow_zone_fills: false,
            do_not_allow_vias: true,
            do_not_allow_tracks: true,
            do_not_allow_pads: true,
            do_not_allow_footprints: false,
            is_filled: false,
            fill_mode: ZoneFillMode::Polygons,
            thermal_relief_gap: mm_to_iu(0.5),
            thermal_relief_spoke_width: mm_to_iu(0.5),
            corner_smoothing: CornerSmoothing::NoSmoothing,
            corner_radius: 0,
            island_removal_mode: IslandRemovalMode::Always,
            // `10 * IU_PER_MM * IU_PER_MM`.
            min_island_area: 10 * 1_000_000 * 1_000_000,
            hatch_thickness: (min_thickness * 4).max(mm_to_iu(1.0)),
            hatch_gap: (min_thickness * 6).max(mm_to_iu(1.5)),
            hatch_orientation: EdaAngle::ANGLE_0,
            hatch_smoothing_level: 0,
            hatch_smoothing_value: 0.1,
            hatch_border_algorithm: 1,
            hatch_hole_min_area: 0.15,
            thieving: ThievingSettings {
                pattern: ThievingPattern::Dots,
                element_size: mm_to_iu(0.5),
                gap: mm_to_iu(1.0),
                line_width: min_thickness.max(mm_to_iu(0.3)),
                stagger: false,
                orientation: EdaAngle::ANGLE_0,
            },
            layer_properties: BTreeMap::new(),
            outline: ShapePolySet::new(),
            filled: BTreeMap::new(),
            islands: BTreeMap::new(),
            custom_properties: BTreeMap::new(),
            fill_stale: false,
        }
    }
}

/// `LSET::UIOrder().front()`, or the first layer in the set when it holds none the
/// user interface orders (a rescue layer): the copper stack from the front to the back, then
/// the technical and fixed user layers, then the numbered user layers.
fn first_ui_layer(set: LayerSet) -> PcbLayerId {
    if set.count() == 0 {
        return PcbLayerId::UNDEFINED;
    }
    let mut order = vec![PcbLayerId::F_CU];
    order.extend((0..30).map(|n| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n)));
    order.push(PcbLayerId::B_CU);
    order.extend([
        PcbLayerId::F_ADHES,
        PcbLayerId::B_ADHES,
        PcbLayerId::F_PASTE,
        PcbLayerId::B_PASTE,
        PcbLayerId::F_SILKS,
        PcbLayerId::B_SILKS,
        PcbLayerId::F_MASK,
        PcbLayerId::B_MASK,
        PcbLayerId::DWGS_USER,
        PcbLayerId::CMTS_USER,
        PcbLayerId::ECO1_USER,
        PcbLayerId::ECO2_USER,
        PcbLayerId::EDGE_CUTS,
        PcbLayerId::MARGIN,
        PcbLayerId::F_CRTYD,
        PcbLayerId::B_CRTYD,
        PcbLayerId::F_FAB,
        PcbLayerId::B_FAB,
    ]);
    order.extend(
        (PcbLayerId::USER_1.0..PcbLayerId::COUNT)
            .step_by(2)
            .map(PcbLayerId),
    );
    order
        .into_iter()
        .find(|l| set.contains(*l))
        .unwrap_or_else(|| set.seq()[0])
}

impl Zone {
    /// `GetLayerSet`.
    pub fn layer_set(&self) -> LayerSet {
        self.layers
    }

    /// `GetFillMode`.
    pub fn fill_mode(&self) -> ZoneFillMode {
        self.fill_mode
    }

    /// `IsCopperThieving`.
    pub fn is_copper_thieving(&self) -> bool {
        self.fill_mode == ZoneFillMode::CopperThieving
    }

    /// `IsTeardropArea`.
    pub fn is_teardrop_area(&self) -> bool {
        self.teardrop_type != TeardropType::None
    }

    /// `GetFirstLayer`.
    pub fn first_layer(&self) -> PcbLayerId {
        first_ui_layer(self.layers)
    }

    /// `GetLayer`: the zone's layer when it has exactly one, else undefined.
    pub fn layer(&self) -> PcbLayerId {
        if self.layers.count() == 1 {
            first_ui_layer(self.layers)
        } else {
            PcbLayerId::UNDEFINED
        }
    }

    /// `IsOnCopperLayer`.
    pub fn is_on_copper_layer(&self) -> bool {
        self.layers.0 & LayerSet::all_cu_mask().0 != 0
    }

    /// `GetLocalClearance`: a rule area has none.
    pub fn local_clearance(&self) -> i32 {
        if self.is_rule_area {
            0
        } else {
            self.zone_clearance
        }
    }

    /// `SetNet`, with the net by name: a copper thieving zone takes none.
    pub fn set_net(&mut self, net: Option<String>) {
        self.net = if self.is_copper_thieving() { None } else { net };
    }

    /// `SetNetCode( UNCONNECTED )`.
    pub fn set_unconnected(&mut self) {
        self.net = None;
    }

    /// `SetFillMode`: a thieving zone has no net and one layer.
    pub fn set_fill_mode(&mut self, mode: ZoneFillMode) {
        if self.fill_mode == mode {
            return;
        }
        self.fill_mode = mode;
        if mode == ZoneFillMode::CopperThieving {
            self.net = None;
            let first = self.first_layer();
            self.set_layer(first);
        }
    }

    /// `SetLayer`.
    pub fn set_layer(&mut self, layer: PcbLayerId) {
        self.set_layer_set(LayerSet::from_layers(&[layer]));
    }

    /// `SetLayerSet`: a change empties the fills and drops the layer properties of layers
    /// the zone leaves. A thieving zone keeps one layer, the first in the interface order.
    pub fn set_layer_set(&mut self, layers: LayerSet) {
        if layers.count() == 0 {
            return;
        }
        let effective = if self.is_copper_thieving() && layers.count() > 1 {
            LayerSet::from_layers(&[first_ui_layer(layers)])
        } else {
            layers
        };
        if self.layers != effective {
            self.un_fill();
            self.filled = effective
                .seq()
                .into_iter()
                .map(|l| (l, ShapePolySet::new()))
                .collect();
            self.islands.clear();
            self.layer_properties.retain(|l, _| effective.contains(*l));
        }
        self.layers = effective;
    }

    /// `UnFill`: empties the fill of every layer and marks the zone unfilled.
    pub fn un_fill(&mut self) -> bool {
        let mut change = false;
        for (layer, fill) in &mut self.filled {
            change |= !fill.is_empty();
            self.islands.remove(layer);
            *fill = ShapePolySet::new();
        }
        self.is_filled = false;
        change
    }

    /// `SetFilledPolysList`.
    pub fn set_filled_polys_list(&mut self, layer: PcbLayerId, polys: ShapePolySet) {
        self.filled.insert(layer, polys);
    }

    /// `SetIsIsland`.
    pub fn set_is_island(&mut self, layer: PcbLayerId, poly_idx: usize) {
        self.islands.entry(layer).or_default().insert(poly_idx);
    }

    /// `IsIsland`: a zone with no net has only islands.
    pub fn is_island(&self, layer: PcbLayerId, poly_idx: usize) -> bool {
        if self.net.is_none() {
            return true;
        }
        self.islands
            .get(&layer)
            .is_some_and(|set| set.contains(&poly_idx))
    }

    /// `SetBorderDisplayStyle`, without the hatch lines KiCad rebuilds: the pitch is held
    /// between 0.1 and 2 mm.
    pub fn set_border_display_style(&mut self, style: ZoneBorderDisplayStyle, pitch: i32) {
        self.border_hatch_pitch = pitch
            .max(mm_to_iu(BORDER_HATCH_MIN_MM))
            .min(mm_to_iu(BORDER_HATCH_MAX_MM));
        self.border_style = style;
    }

    /// `AddPolygon`: the first chain is the outline, the rest are holes.
    pub fn add_polygon(&mut self, polygon: ShapeLineChain) {
        if self.outline.outline_count() == 0 {
            self.outline.add_outline(polygon);
        } else {
            self.outline.add_hole(polygon, 0);
        }
    }

    /// `GetNumCorners`: `TotalVertices` of the outline, holes included.
    pub fn num_corners(&self) -> usize {
        self.outline
            .polys
            .iter()
            .flatten()
            .map(ShapeLineChain::point_count)
            .sum()
    }

    /// Every vertex of the outline in `CVertex` order: each polygon's outline, then its holes.
    pub fn vertices(&self) -> impl Iterator<Item = Vector2I> + '_ {
        self.outline
            .polys
            .iter()
            .flatten()
            .flat_map(|chain| chain.points.iter().copied())
    }

    /// The points `ZONE::Move` shifts: the outline's, then every fill's.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        self.outline.for_each_point_mut(f);
        for fill in self.filled.values_mut() {
            fill.for_each_point_mut(f);
        }
    }

    /// `ZONE::Move` for a zone that isn't in a footprint: the outline and the fills move by
    /// the offset, so the zone stays filled. There are no hatch lines or bounding boxes to
    /// carry along.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.outline.move_by(offset);
        for fill in self.filled.values_mut() {
            fill.move_by(offset);
        }
    }

    /// `OnFootprintTransformed`: a footprint's zone loses its fill when the footprint moves,
    /// turns or flips.
    pub fn on_footprint_transformed(&mut self) {
        self.un_fill();
    }

    /// `ZONE::Rotate` for a zone that isn't in a footprint: the outline and the fills turn
    /// about `centre`, so the zone stays filled.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        self.outline.rotate(angle, centre);
        for fill in self.filled.values_mut() {
            fill.rotate(angle, centre);
        }
    }

    /// The hatch and thieving angles reflected over the axis `Mirror( const SEG& )` is given,
    /// whose angle is minus that of the axis vector.
    fn reflect_orientations(&mut self, direction: FlipDirection) {
        let axis_angle = -lf_geom::mirror_axis(direction);
        let reflect = |a: EdaAngle| EdaAngle(2.0 * axis_angle.0 - a.0).normalized();
        self.hatch_orientation = reflect(self.hatch_orientation);
        self.thieving.orientation = reflect(self.thieving.orientation);
    }

    /// `ZONE::Mirror( centre, direction )` for a zone that isn't in a footprint: the hatch and
    /// thieving angles reflect, and the outline and the fills mirror about `centre`. The
    /// layers stay.
    pub fn mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.reflect_orientations(direction);
        self.outline.mirror(centre, direction);
        for fill in self.filled.values_mut() {
            fill.mirror(centre, direction);
        }
    }

    /// The second half of `ZONE::Flip`: the zone moves to the flipped layers, with their
    /// properties and fills. `SetLayerSet` marks the zone unfilled when its layers change.
    fn flip_layers(&mut self, flip_layer: &dyn Fn(PcbLayerId) -> PcbLayerId) {
        let fills = std::mem::take(&mut self.filled);
        let properties = self.layer_properties.clone();
        let mut flipped = LayerSet::new();
        for layer in self.layers.seq() {
            flipped.set(flip_layer(layer));
        }
        self.set_layer_set(flipped);
        for (layer, props) in properties {
            self.layer_properties.insert(flip_layer(layer), props);
        }
        for (layer, fill) in fills {
            self.set_filled_polys_list(flip_layer(layer), fill);
        }
    }

    /// `ZONE::Flip` for a zone that isn't in a footprint: [`Zone::mirror`], then the flipped
    /// layers.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &dyn Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.mirror(centre, direction);
        self.flip_layers(flip_layer);
    }

    /// `Flip` of a zone in a footprint, as `FOOTPRINT::Flip` calls it (top to bottom about
    /// the footprint's anchor): the outline mirrors about `axis_start`, the footprint-relative
    /// start of the mirror axis; the hatch and thieving angles reflect; the zone moves to the
    /// flipped layers, with their properties and fills.
    pub fn flip_in_footprint(
        &mut self,
        axis_start: Vector2I,
        direction: FlipDirection,
        flip_layer: &dyn Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.reflect_orientations(direction);
        self.outline.mirror(axis_start, direction);
        self.flip_layers(flip_layer);
    }
}

/// `ZONE::cmp_zones` up to its last two keys: the layers, teardrop kind, priority, net name,
/// zone name, then the rule area or fill settings, border style, hatch gap and the outline.
/// KiCad ends on the UUID and the pointer; the caller supplies the UUID, and the string
/// comparison names and sources sort by (`StrNumCmpStrict`).
pub fn cmp_zones(a: &Zone, b: &Zone, str_num_cmp: &dyn Fn(&str, &str) -> Ordering) -> Ordering {
    let chain = |ord: Ordering| (ord != Ordering::Equal).then_some(ord);

    if a.layers != b.layers {
        return a.layers.seq().cmp(&b.layers.seq());
    }
    if a.is_teardrop_area() != b.is_teardrop_area() {
        // `return b->IsTeardropArea()`: a is less when b is the teardrop.
        return if b.is_teardrop_area() {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    if a.is_teardrop_area()
        && let Some(o) = chain(a.teardrop_type.cmp(&b.teardrop_type))
    {
        return o;
    }
    if let Some(o) = chain(a.priority.cmp(&b.priority)) {
        return o;
    }
    // Files name nets and a load numbers them in order of appearance, so codes don't survive
    // a save: compare the names.
    let (net_a, net_b) = (
        a.net.as_deref().unwrap_or(""),
        b.net.as_deref().unwrap_or(""),
    );
    if let Some(o) = chain(net_a.cmp(net_b)) {
        return o;
    }
    if let Some(o) = chain(str_num_cmp(&a.name, &b.name)) {
        return o;
    }
    if let Some(o) = chain(a.is_rule_area.cmp(&b.is_rule_area)) {
        return o;
    }
    if a.is_rule_area {
        if let Some(o) = chain(a.placement_area_enabled.cmp(&b.placement_area_enabled)) {
            return o;
        }
        if a.placement_area_enabled {
            if let Some(o) = chain(str_num_cmp(
                &a.placement_area_source,
                &b.placement_area_source,
            )) {
                return o;
            }
        } else {
            let keys = |z: &Zone| {
                [
                    z.do_not_allow_zone_fills,
                    z.do_not_allow_footprints,
                    z.do_not_allow_pads,
                    z.do_not_allow_tracks,
                    z.do_not_allow_vias,
                ]
            };
            if let Some(o) = chain(keys(a).cmp(&keys(b))) {
                return o;
            }
        }
    } else {
        let keys = |z: &Zone| {
            (
                z.pad_connection,
                z.corner_smoothing,
                z.corner_radius,
                z.island_removal_mode,
                z.min_island_area,
                z.thermal_relief_gap,
                z.thermal_relief_spoke_width,
                z.fill_mode,
                z.local_clearance(),
            )
        };
        if let Some(o) = chain(keys(a).cmp(&keys(b))) {
            return o;
        }
    }
    if let Some(o) = chain(a.border_style.cmp(&b.border_style)) {
        return o;
    }
    if let Some(o) = chain(a.hatch_gap.cmp(&b.hatch_gap)) {
        return o;
    }
    // `compareZoneOutlines`: the vertex count, then the vertices.
    let (na, nb) = (a.num_corners(), b.num_corners());
    if na != nb {
        return na.cmp(&nb);
    }
    for (p, q) in a.vertices().zip(b.vertices()) {
        // `LexicographicalCompare`: x, then y.
        if let Some(o) = chain((p.x, p.y).cmp(&(q.x, q.y))) {
            return o;
        }
    }
    Ordering::Equal
}

impl Zone {
    /// Raw sub-nodes this item still holds: none, as every token of a zone is typed.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    fn square() -> ShapeLineChain {
        ShapeLineChain::from_points(vec![v(0, 0), v(10, 0), v(10, 10), v(0, 10)], true)
    }

    #[test]
    fn defaults_are_those_of_a_default_zone_settings() {
        let z = Zone::default();
        assert_eq!(z.zone_clearance, 500_000);
        assert_eq!(z.min_thickness, 250_000);
        assert_eq!(z.hatch_thickness, 1_000_000);
        assert_eq!(z.hatch_gap, 1_500_000);
        assert_eq!(z.thieving.line_width, 300_000);
        assert_eq!(z.min_island_area, 10_000_000_000_000);
        assert_eq!(z.border_style, ZoneBorderDisplayStyle::DiagonalEdge);
        assert!(z.do_not_allow_vias && z.do_not_allow_tracks && z.do_not_allow_pads);
        assert!(!z.do_not_allow_footprints && !z.do_not_allow_zone_fills);
    }

    #[test]
    fn a_new_layer_set_empties_the_fills_and_drops_stray_properties() {
        let mut z = Zone::default();
        z.set_layer_set(LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]));
        z.layer_properties.insert(
            PcbLayerId::B_CU,
            ZoneLayerProperties {
                hatching_offset: Some((1, 2)),
            },
        );
        z.is_filled = true;
        let mut fill = ShapePolySet::new();
        fill.add_outline(square());
        z.set_filled_polys_list(PcbLayerId::F_CU, fill);
        z.set_layer_set(LayerSet::from_layers(&[PcbLayerId::F_CU]));
        assert!(!z.is_filled);
        assert!(z.filled[&PcbLayerId::F_CU].is_empty());
        assert!(z.layer_properties.is_empty());
        // The same set again changes nothing.
        let mut fill = ShapePolySet::new();
        fill.add_outline(square());
        z.set_filled_polys_list(PcbLayerId::F_CU, fill);
        z.set_layer_set(LayerSet::from_layers(&[PcbLayerId::F_CU]));
        assert!(!z.filled[&PcbLayerId::F_CU].is_empty());
    }

    #[test]
    fn a_thieving_zone_has_no_net_and_one_layer() {
        let mut z = Zone::default();
        z.set_layer_set(LayerSet::from_layers(&[PcbLayerId::B_CU, PcbLayerId::F_CU]));
        z.set_net(Some("GND".into()));
        z.set_fill_mode(ZoneFillMode::CopperThieving);
        assert_eq!(z.net, None);
        assert_eq!(z.layer_set(), LayerSet::from_layers(&[PcbLayerId::F_CU]));
        z.set_net(Some("GND".into()));
        assert_eq!(z.net, None);
    }

    #[test]
    fn the_first_layer_follows_the_interface_order() {
        let mut z = Zone::default();
        z.set_layer_set(LayerSet::from_layers(&[
            PcbLayerId::B_CU,
            PcbLayerId(6),
            PcbLayerId::F_SILKS,
        ]));
        assert_eq!(z.first_layer(), PcbLayerId(6));
        assert_eq!(z.layer(), PcbLayerId::UNDEFINED);
    }

    #[test]
    fn a_zone_without_a_net_has_only_islands() {
        let mut z = Zone::default();
        assert!(z.is_island(PcbLayerId::F_CU, 3));
        z.net = Some("GND".into());
        assert!(!z.is_island(PcbLayerId::F_CU, 3));
        z.set_is_island(PcbLayerId::F_CU, 3);
        assert!(z.is_island(PcbLayerId::F_CU, 3));
    }

    #[test]
    fn the_border_pitch_is_held_between_the_limits() {
        let mut z = Zone::default();
        z.set_border_display_style(ZoneBorderDisplayStyle::DiagonalFull, 10);
        assert_eq!(z.border_hatch_pitch, 100_000);
        z.set_border_display_style(ZoneBorderDisplayStyle::DiagonalFull, 5_000_000);
        assert_eq!(z.border_hatch_pitch, 2_000_000);
    }

    #[test]
    fn flipping_in_a_footprint_mirrors_moves_layers_and_unfills() {
        let mut z = Zone::default();
        z.set_layer(PcbLayerId::F_CU);
        z.add_polygon(square());
        z.hatch_orientation = EdaAngle(30.0);
        z.layer_properties.insert(
            PcbLayerId::F_CU,
            ZoneLayerProperties {
                hatching_offset: Some((5, 5)),
            },
        );
        let flip = |l: PcbLayerId| {
            if l == PcbLayerId::F_CU {
                PcbLayerId::B_CU
            } else {
                PcbLayerId::F_CU
            }
        };
        z.flip_in_footprint(v(0, 5), FlipDirection::TopBottom, &flip);
        z.on_footprint_transformed();
        assert_eq!(z.layer_set(), LayerSet::from_layers(&[PcbLayerId::B_CU]));
        assert_eq!(z.outline.outline(0).points[0], v(0, 10));
        assert_eq!(z.outline.outline(0).points[2], v(10, 0));
        assert_eq!(z.hatch_orientation, EdaAngle(330.0));
        assert!(z.layer_properties.contains_key(&PcbLayerId::B_CU));
        assert!(!z.layer_properties.contains_key(&PcbLayerId::F_CU));
    }

    #[test]
    fn zones_sort_by_layers_then_priority_then_outline() {
        let by = |a: &Zone, b: &Zone| cmp_zones(a, b, &|x: &str, y: &str| x.cmp(y));
        let mut a = Zone::default();
        a.set_layer(PcbLayerId::F_CU);
        a.add_polygon(square());
        let mut b = a.clone();
        assert_eq!(by(&a, &b), Ordering::Equal);
        b.priority = 1;
        assert_eq!(by(&a, &b), Ordering::Less);
        b.priority = 0;
        b.outline.polys[0][0].points[0] = v(-1, 0);
        assert_eq!(by(&a, &b), Ordering::Greater);
        let mut c = a.clone();
        c.set_layer(PcbLayerId::B_CU);
        assert_eq!(by(&a, &c), Ordering::Less);
        let mut d = a.clone();
        d.teardrop_type = TeardropType::ViaPad;
        assert_eq!(by(&a, &d), Ordering::Less);
    }
}
