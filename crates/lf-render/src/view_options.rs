// Ported from KiCad: include/project/board_project_settings.h (ZONE_DISPLAY_MODE, HIGH_CONTRAST_MODE), pcbnew/pcb_painter.cpp (PCB_RENDER_SETTINGS::GetColor's high-contrast path, PCB_RENDER_SETTINGS::GetLayerDim, PCB_PAINTER::draw( const ZONE* ) and zoneOutlineOnly), pcbnew/pcb_draw_panel_gal.cpp (PCB_DRAW_PANEL_GAL::applyHighContrastLayer's high-contrast layers), common/settings/common_settings.cpp (appearance.hicontrast_dimming_factor), pcbnew/widgets/appearance_controls.cpp (the built-in LAYER_PRESETs at appearance_controls.cpp:400-422, doApplyLayerPreset), common/lset.cpp (LSET::FrontMask, BackMask, FrontAssembly at 559-563, BackAssembly at 566-570, AllCuMask, InternalCuMask), common/view/view.cpp (VIEW::SetMirror) @ 2608f6001b
// Deliberate differences: `HIGH_CONTRAST_MODE` is `NORMAL`, `DIMMED` and `HIDDEN`; hidden draws an inactive layer not at all (its net names, drag preview copies and reference images included) except Edge.Cuts, which fades as in dimmed, and except selected, brightened and net-highlighted items, which `GetColor` exempts from high contrast. High contrast dims and hides whole layers, where `GetColor` also hides pads, vias and blind via targets one by one when they don't flash on the active layer, and keeps the points of the active layer bright, which KiCad maps to LAYER_POINTS first. The zone display modes are `SHOW_FILLED`, `SHOW_FRACTURE_BORDERS` (Outline: the fills' outlines as hairlines, found as the edges of the fill triangles that no other triangle shares, without KiCad's fracture cuts) and `SHOW_ZONE_OUTLINE` (Hidden); `SHOW_TRIANGULATION` isn't ported. In Hidden mode a teardrop's outline moves to the zone layer with the others. Zone hatch lines aren't drawn. A preset's mask shows every kind of object (`LayerMask::all()`). Every KiCad preset applies `GAL_SET::DefaultVisible()`, which agrees for pads, vias and zones and leaves off only objects the viewer doesn't draw (DRC exclusions, the board outline area); KiCad's presets don't touch the net-name layers, which `SyncLayersVisibility` keeps shown, while a preset here turns the mask's net-name switches back on. `LayerPreset::flips_board` says which presets KiCad flips the view for and `LayerPreset::active_layer` which layer the assembly views make active, for the caller to apply.
// SPDX-License-Identifier: GPL-3.0-or-later

//! How the board is shown: high contrast, the active layer, the zone display mode and the side
//! it is seen from, and KiCad's built-in layer presets.

use std::collections::HashMap;

use lf_board::{Board, LayerSet, PcbLayerId};

use crate::camera::Camera;
use crate::colors::Color;
use crate::layers::{LayerMask, RenderLayer};
use crate::ratsnest::RatsnestMode;
use crate::tessellate::{HAIRLINE_WIDTH, Mesh};

/// `ZONE_DISPLAY_MODE`: how zone fills draw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ZoneDisplay {
    /// `SHOW_FILLED`: the fills, and each zone's outline.
    #[default]
    Filled,
    /// `SHOW_FRACTURE_BORDERS`: the outlines of the fills as hairlines, with no fill, and each
    /// zone's outline.
    Outline,
    /// `SHOW_ZONE_OUTLINE`: no fills, only each zone's outline (drawn on the zone layer, above
    /// copper). Teardrops stay filled.
    Hidden,
}

/// `HIGH_CONTRAST_MODE`: how layers other than the active one draw. As JSON it is `"normal"`,
/// `"dimmed"` or `"hidden"`, and `true` (dimmed) or `false` (normal) from older callers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(from = "HighContrastInput")]
pub enum HighContrast {
    /// `NORMAL`: every layer in its own colour.
    #[default]
    Normal,
    /// `DIMMED`: inactive layers fade towards the background.
    Dimmed,
    /// `HIDDEN`: inactive layers don't draw at all.
    Hidden,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum HighContrastInput {
    Flag(bool),
    Mode(HighContrastMode),
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum HighContrastMode {
    Normal,
    Dimmed,
    Hidden,
}

impl From<HighContrastInput> for HighContrast {
    fn from(input: HighContrastInput) -> Self {
        match input {
            HighContrastInput::Flag(true) | HighContrastInput::Mode(HighContrastMode::Dimmed) => {
                HighContrast::Dimmed
            }
            HighContrastInput::Flag(false) | HighContrastInput::Mode(HighContrastMode::Normal) => {
                HighContrast::Normal
            }
            HighContrastInput::Mode(HighContrastMode::Hidden) => HighContrast::Hidden,
        }
    }
}

/// The view options a frame is drawn with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewOptions {
    /// `HIGH_CONTRAST_MODE`: layers other than the active one fade towards the background
    /// (`Dimmed`) or don't draw (`Hidden`).
    pub high_contrast: HighContrast,
    /// The layer being edited: it and its side come to the front (`SetTopLayer`), and high
    /// contrast keeps it bright. `None` is F.Cu, KiCad's default `m_activeLayer`.
    pub active_layer: Option<PcbLayerId>,
    pub zone_display: ZoneDisplay,
    /// The board seen from the back: X mirrored, as KiCad's flipped view does.
    pub from_back: bool,
    /// `m_RatsnestMode`, with `None` for the ratsnest hidden: none by default, so a picture
    /// draws no lines unless asked.
    pub ratsnest: RatsnestMode,
    /// `m_DisplayRatsnestLinesCurved`: the lines bow to one side.
    pub ratsnest_curved: bool,
}

impl ViewOptions {
    /// The active layer, F.Cu when none is set.
    pub fn active(&self) -> PcbLayerId {
        self.active_layer.unwrap_or(PcbLayerId::F_CU)
    }

    /// `camera` as these options see the board: mirrored when seen from the back. Picking and
    /// any other screen-to-board conversion for a frame drawn with these options goes through
    /// this camera.
    pub fn camera(&self, camera: &Camera) -> Camera {
        Camera {
            mirrored: self.from_back,
            ..*camera
        }
    }
}

/// KiCad's built-in layer presets (`APPEARANCE_CONTROLS::presetAllLayers` and the rest).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayerPreset {
    /// "All Layers": `LSET::AllLayersMask()`.
    All,
    /// "Front Layers": `LSET::FrontMask()` and Edge.Cuts.
    Front,
    /// "Back Layers": `LSET::BackMask()` and Edge.Cuts, seen from the back.
    Back,
    /// "All Copper Layers": `LSET::AllCuMask()` and Edge.Cuts.
    Copper,
    /// "Inner Copper Layers": `LSET::InternalCuMask()` and Edge.Cuts.
    InnerCopper,
    /// "No Layers": `LSET()`.
    NoLayers,
    /// "Front Assembly View": `LSET::FrontAssembly()` and Edge.Cuts, with F.Silkscreen active.
    FrontAssembly,
    /// "Back Assembly View": `LSET::BackAssembly()` and Edge.Cuts, with B.Silkscreen active,
    /// seen from the back.
    BackAssembly,
}

impl LayerPreset {
    /// The preset's `flipBoard`: whether applying it shows the board from the back.
    pub fn flips_board(self) -> bool {
        matches!(self, LayerPreset::Back | LayerPreset::BackAssembly)
    }

    /// The preset's `activeLayer`, when it names one (the assembly views): the layer applying
    /// it makes active.
    pub fn active_layer(self) -> Option<PcbLayerId> {
        match self {
            LayerPreset::FrontAssembly => Some(PcbLayerId::F_SILKS),
            LayerPreset::BackAssembly => Some(PcbLayerId::B_SILKS),
            _ => None,
        }
    }

    /// The preset's `layers`.
    fn layers(self) -> LayerSet {
        let front_tech = [
            PcbLayerId::F_SILKS,
            PcbLayerId::F_MASK,
            PcbLayerId::F_ADHES,
            PcbLayerId::F_PASTE,
            PcbLayerId::F_CRTYD,
            PcbLayerId::F_FAB,
        ];
        let back_tech = [
            PcbLayerId::B_SILKS,
            PcbLayerId::B_MASK,
            PcbLayerId::B_ADHES,
            PcbLayerId::B_PASTE,
            PcbLayerId::B_CRTYD,
            PcbLayerId::B_FAB,
        ];
        let with_edge = |mut set: LayerSet| {
            set.set(PcbLayerId::EDGE_CUTS);
            set
        };
        match self {
            LayerPreset::All => LayerSet(u128::MAX),
            LayerPreset::NoLayers => LayerSet(0),
            LayerPreset::FrontAssembly => with_edge(LayerSet::from_layers(&[
                PcbLayerId::F_SILKS,
                PcbLayerId::F_MASK,
                PcbLayerId::F_FAB,
                PcbLayerId::F_CRTYD,
            ])),
            LayerPreset::BackAssembly => with_edge(LayerSet::from_layers(&[
                PcbLayerId::B_SILKS,
                PcbLayerId::B_MASK,
                PcbLayerId::B_FAB,
                PcbLayerId::B_CRTYD,
            ])),
            LayerPreset::Front => {
                let mut set = LayerSet::from_layers(&front_tech);
                set.set(PcbLayerId::F_CU);
                with_edge(set)
            }
            LayerPreset::Back => {
                let mut set = LayerSet::from_layers(&back_tech);
                set.set(PcbLayerId::B_CU);
                with_edge(set)
            }
            LayerPreset::Copper => with_edge(LayerSet::all_cu_mask()),
            LayerPreset::InnerCopper => {
                let mut set = LayerSet::all_cu_mask();
                set.0 &= !(1u128 << PcbLayerId::F_CU.0 | 1u128 << PcbLayerId::B_CU.0);
                with_edge(set)
            }
        }
    }
}

/// The layers a built-in preset shows on `board`: the preset's layers that the board has
/// enabled, with every kind of object shown.
pub fn preset_layers(board: &Board, preset: LayerPreset) -> LayerMask {
    let enabled = LayerMask::enabled(board).layers;
    LayerMask {
        layers: LayerSet(enabled.0 & preset.layers().0),
        ..LayerMask::all()
    }
}

/// `appearance.hicontrast_dimming_factor`'s default: high contrast keeps `1 - 0.8` of an
/// inactive layer's colour (`m_hiContrastFactor`).
const HI_CONTRAST_FACTOR: f64 = 1.0 - 0.8;

/// `std::max( m_hiContrastFactor, 0.3f )`: Edge.Cuts stays clearer.
const EDGE_CUTS_CONTRAST: f64 = 0.3;

/// `m_highlightFactor`: a net highlight keeps half of every other item's colour.
pub(crate) const HIGHLIGHT_FACTOR: f64 = 0.5;

/// Whether `layer` stays bright under high contrast with `active` the active layer: the
/// layers `applyHighContrastLayer` lists, as `GetColor` looks them up (zone, pad and via
/// copper by their board layer; front and back pad names by their copper layer's name layer).
pub(crate) fn is_high_contrast(layer: RenderLayer, active: PcbLayerId) -> bool {
    use RenderLayer as R;
    let copper = active.is_copper();
    match layer {
        R::Board(l)
        | R::PadTech(l)
        | R::Zone(l)
        | R::PadCopper(l)
        | R::ViaCopper(l)
        | R::ZoneOutline(l)
        | R::RuleAreaOutline(l)
        | R::TeardropFill(l)
        | R::SidelessText(l)
        | R::Point(l)
        | R::PointRing(l) => l == active,
        R::TrackNetnames(l) | R::Bitmap(l) => copper && l == active,
        R::PadFrNetnames => active == PcbLayerId::F_CU,
        R::PadBkNetnames => active == PcbLayerId::B_CU,
        R::PadNetnames | R::ViaNetnames => copper,
        // Holes are bright when any physical layer is active, but only copper layers list them.
        R::ViaHoles | R::ViaHoleWalls | R::PadPlatedHoles | R::PadHoleWalls | R::NonPlatedHoles => {
            copper
        }
        R::DrillSymbol(_) | R::ViaStitching => false,
    }
}

/// The colour a layer's plain items draw in: `color` faded as `GetLayerDim` and `GetColor`
/// fade it for a net highlight and for high contrast, or `None` when high contrast hides the
/// layer (an inactive net-name layer, or any inactive layer but Edge.Cuts in `Hidden` mode).
pub(crate) fn layer_color(
    layer: RenderLayer,
    color: Color,
    opts: &ViewOptions,
    net_highlight: bool,
    background: Color,
) -> Option<Color> {
    let inactive =
        opts.high_contrast != HighContrast::Normal && !is_high_contrast(layer, opts.active());
    // `pcb_painter.cpp` clears every inactive layer in `HIDDEN` but Edge.Cuts, which mixes with
    // the background as in `DIMMED`.
    if inactive
        && opts.high_contrast == HighContrast::Hidden
        && layer != RenderLayer::Board(PcbLayerId::EDGE_CUTS)
    {
        return None;
    }
    if let RenderLayer::Bitmap(_) = layer {
        // A reference image's colour can't be mixed, so high contrast lowers its alpha; the net
        // highlight leaves images be.
        return Some(if inactive {
            color.with_alpha(color.a * HI_CONTRAST_FACTOR)
        } else {
            color
        });
    }
    if inactive && layer.is_netname() {
        return None;
    }
    let keep = if net_highlight { HIGHLIGHT_FACTOR } else { 1.0 };
    if !inactive {
        return Some(Color {
            r: color.r * keep,
            g: color.g * keep,
            b: color.b * keep,
            a: color.a,
        });
    }
    let contrast = if layer == RenderLayer::Board(PcbLayerId::EDGE_CUTS) {
        HI_CONTRAST_FACTOR.max(EDGE_CUTS_CONTRAST)
    } else {
        HI_CONTRAST_FACTOR
    };
    // `color.Mix( background, contrast )` after the highlight's darkening.
    let mix = |c: f64, b: f64| c * keep * contrast + b * (1.0 - contrast);
    Some(Color {
        r: mix(color.r, background.r),
        g: mix(color.g, background.g),
        b: mix(color.b, background.b),
        a: color.a,
    })
}

/// The outlines of the fill triangles of a mesh, as hairlines: each edge no other triangle
/// shares, found by its end points. `SHOW_FRACTURE_BORDERS` strokes the fill polygons' outlines
/// with a line of no width.
pub(crate) fn fill_borders(vertices: &[[f32; 2]], indices: &[u32]) -> Mesh {
    type Key = ([u32; 2], [u32; 2]);
    let key = |a: [f32; 2], b: [f32; 2]| -> Key {
        let (a, b) = (a.map(f32::to_bits), b.map(f32::to_bits));
        if a <= b { (a, b) } else { (b, a) }
    };
    let mut edges: Vec<([f32; 2], [f32; 2])> = Vec::new();
    let mut count: HashMap<Key, u32> = HashMap::new();
    for t in indices.as_chunks::<3>().0 {
        if t[0] == t[1] && t[1] == t[2] {
            continue;
        }
        let Some(p) = t
            .iter()
            .map(|i| vertices.get(*i as usize).copied())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
            if a == b {
                continue;
            }
            let n = count.entry(key(a, b)).or_insert(0);
            *n += 1;
            if *n == 1 {
                edges.push((a, b));
            }
        }
    }
    let mut mesh = Mesh::default();
    let point = |v: [f32; 2]| (f64::from(v[0]), f64::from(v[1]));
    for (a, b) in edges {
        if count[&key(a, b)] == 1 {
            mesh.add_line(point(a), point(b), HAIRLINE_WIDTH);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_borders_leave_out_shared_edges() {
        // A square as two triangles: four border edges, the diagonal shared.
        let v = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let m = fill_borders(&v, &[0, 1, 2, 0, 2, 3]);
        assert_eq!(m.indices.len(), 4 * 6);
        assert_eq!(m.bounds(), Some([-0.5, -0.5, 10.5, 10.5]));
    }

    #[test]
    fn high_contrast_fades_inactive_layers_and_hides_their_names() {
        let opts = ViewOptions {
            high_contrast: HighContrast::Dimmed,
            active_layer: Some(PcbLayerId::B_CU),
            ..ViewOptions::default()
        };
        let c = Color::WHITE;
        let bg = Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        let at = |l| layer_color(l, c, &opts, false, bg);
        assert_eq!(at(RenderLayer::Board(PcbLayerId::B_CU)), Some(c));
        assert_eq!(at(RenderLayer::PadCopper(PcbLayerId::B_CU)), Some(c));
        assert_eq!(at(RenderLayer::ViaHoles), Some(c));
        assert!((at(RenderLayer::Board(PcbLayerId::F_CU)).unwrap().r - 0.2).abs() < 1e-9);
        assert!((at(RenderLayer::Board(PcbLayerId::EDGE_CUTS)).unwrap().r - 0.3).abs() < 1e-9);
        assert_eq!(at(RenderLayer::TrackNetnames(PcbLayerId::F_CU)), None);
        assert_eq!(at(RenderLayer::PadFrNetnames), None);
        assert!(at(RenderLayer::PadBkNetnames).is_some());
        // With a non-copper layer active, copper and holes fade.
        let silk = ViewOptions {
            active_layer: Some(PcbLayerId::F_SILKS),
            ..opts
        };
        assert!(
            layer_color(RenderLayer::ViaHoles, c, &silk, false, bg)
                .unwrap()
                .r
                < 0.5
        );
        assert_eq!(
            layer_color(
                RenderLayer::PadTech(PcbLayerId::F_SILKS),
                c,
                &silk,
                false,
                bg
            ),
            Some(c)
        );
        // A net highlight on top keeps half of that.
        let both = layer_color(RenderLayer::Board(PcbLayerId::F_CU), c, &opts, true, bg).unwrap();
        assert!((both.r - 0.1).abs() < 1e-9);
    }

    #[test]
    fn hidden_high_contrast_draws_only_active_layers() {
        let opts = ViewOptions {
            high_contrast: HighContrast::Hidden,
            active_layer: Some(PcbLayerId::B_CU),
            ..ViewOptions::default()
        };
        let c = Color::WHITE;
        let bg = Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        let at = |l| layer_color(l, c, &opts, false, bg);
        assert_eq!(at(RenderLayer::Board(PcbLayerId::B_CU)), Some(c));
        assert_eq!(at(RenderLayer::PadCopper(PcbLayerId::B_CU)), Some(c));
        assert_eq!(at(RenderLayer::PadBkNetnames), Some(c));
        // Everything else draws not at all, reference images included.
        for hidden in [
            RenderLayer::Board(PcbLayerId::F_CU),
            RenderLayer::Zone(PcbLayerId::F_CU),
            RenderLayer::TrackNetnames(PcbLayerId::F_CU),
            RenderLayer::Bitmap(PcbLayerId::F_CU),
        ] {
            assert_eq!(at(hidden), None, "{hidden:?}");
        }
        // Except Edge.Cuts, which mixes with the background at max(factor, 0.3) (pcb_painter.cpp).
        let edge = at(RenderLayer::Board(PcbLayerId::EDGE_CUTS)).unwrap();
        assert!((edge.r - 0.3).abs() < 1e-9);
    }
}
