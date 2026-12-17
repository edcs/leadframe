// Ported from KiCad: pcbnew/pcb_draw_panel_gal.cpp (GAL_LAYER_ORDER, ApplyPcbGalLayerOrder, PCB_DRAW_PANEL_GAL::SetTopLayer), common/view/view.cpp (VIEW::SetTopLayer, TOP_LAYER_MODIFIER), pcbnew/pad.cpp (PAD::ViewGetLayers, PAD::ViewGetLOD), pcbnew/pcb_track.cpp (PCB_VIA::ViewGetLOD), include/layer_ids.h (ZONE_LAYER_FOR, PAD_COPPER_LAYER_FOR, VIA_COPPER_LAYER_FOR, POINT_LAYER_FOR, DRILL_SYMBOL_LAYER_FOR, BITMAP_LAYER_FOR, the hole layers), pcbnew/pcb_reference_image.cpp (PCB_REFERENCE_IMAGE::ViewGetLayers), pcbnew/plot_brditems_plotter.cpp (images never plot) @ 2608f6001b
// Deliberate differences: a pad's shape on a technical layer is a view layer of its own, listed just under that layer's graphics, where KiCad draws both on the one layer and hides the pad by level of detail. Only the view layers this renderer draws are listed, in KiCad's relative order; the net-name, clearance, overlay and UI layers are left out, which doesn't change the order of the rest. A point draws on two view layers at its point layer's place, the cross and then the ring, because a mesh has one colour and KiCad draws the two in different ones. A point layer `GAL_LAYER_ORDER` doesn't list (the front and back technical layers) keeps its GAL id as its order, as KiCad's view does; any number past the listed ones gives the same order, and 1000 plus the board layer is used. A drill symbol layer takes its board layer's order before the active layer is brought forward, as `ApplyPcbGalLayerOrder` sets it, and is drawn just in front of that layer where KiCad leaves the tie to `std::sort`. Points have no `LAYER_POINTS` switch: they show while their board layer does. LAYER_MARKER_SHADOWS stays in the list as a marker, because SetTopLayer places an active non-copper layer next to it. Via copper is drawn per copper layer, as KiCad 11 does, so LAYER_VIA_THROUGH and its blind, buried and micro siblings have nothing to draw and are left out.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The layers the renderer draws, and the order KiCad's GAL draws them in.

use lf_board::padstack::{is_back_layer, is_front_layer};
use lf_board::{Board, LayerSet, PcbLayerId};

/// A view layer: one mesh of the scene, drawn in one colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RenderLayer {
    /// A board layer: tracks, arcs, graphic shapes and text.
    Board(PcbLayerId),
    /// A pad's shape on one of its technical layers (mask, paste, silkscreen and the like).
    /// `PAD::ViewGetLOD` hides it with every other pad layer when `LAYER_PADS` is off.
    PadTech(PcbLayerId),
    /// `ZONE_LAYER_FOR( layer )`: the zones' stored fills.
    Zone(PcbLayerId),
    /// `PAD_COPPER_LAYER_FOR( layer )`: pad copper.
    PadCopper(PcbLayerId),
    /// `VIA_COPPER_LAYER_FOR( layer )`: via annular rings.
    ViaCopper(PcbLayerId),
    /// `LAYER_VIA_HOLES`.
    ViaHoles,
    /// `LAYER_VIA_HOLEWALLS`.
    ViaHoleWalls,
    /// `LAYER_PAD_PLATEDHOLES`.
    PadPlatedHoles,
    /// `LAYER_PAD_HOLEWALLS`.
    PadHoleWalls,
    /// `LAYER_NON_PLATEDHOLES`.
    NonPlatedHoles,
    /// `POINT_LAYER_FOR( layer )`: the crosses of the points on a board layer, in the
    /// `LAYER_POINTS` colour.
    Point(PcbLayerId),
    /// `POINT_LAYER_FOR( layer )` as well: the rings of those points, in the board layer's
    /// colour.
    PointRing(PcbLayerId),
    /// `DRILL_SYMBOL_LAYER_FOR( layer )`: the marks pads and vias draw for the drill maps on a
    /// board layer.
    DrillSymbol(PcbLayerId),
    /// `BITMAP_LAYER_FOR( layer )`: the reference images on a board layer, and the labelled
    /// outlines of those that can't be drawn.
    Bitmap(PcbLayerId),
}

impl RenderLayer {
    /// The board layer whose visibility and colour this layer follows, if any.
    pub fn board_layer(self) -> Option<PcbLayerId> {
        match self {
            RenderLayer::Board(l)
            | RenderLayer::PadTech(l)
            | RenderLayer::Zone(l)
            | RenderLayer::PadCopper(l)
            | RenderLayer::ViaCopper(l)
            | RenderLayer::Point(l)
            | RenderLayer::PointRing(l)
            | RenderLayer::DrillSymbol(l)
            | RenderLayer::Bitmap(l) => Some(l),
            _ => None,
        }
    }

    /// Whether KiCad's plotter draws what is on this layer. `kicad-cli` doesn't plot
    /// `PCB_POINT`, so a render check against its output (Task 14's `render-check`) must leave
    /// the point layers out; drill symbols are plotted on their map's layer. Reference images
    /// never plot (`PlotFootprintGraphicItems` and `PlotStandardLayer` skip them).
    pub fn plotted(self) -> bool {
        !matches!(
            self,
            RenderLayer::Point(_) | RenderLayer::PointRing(_) | RenderLayer::Bitmap(_)
        )
    }
}

/// An entry of `GAL_LAYER_ORDER`: a layer this renderer draws, or the marker-shadow layer
/// that `SetTopLayer` measures from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GalEntry {
    Drawn(RenderLayer),
    MarkerShadows,
}

/// `In<n>_Cu`.
fn inner(n: i32) -> PcbLayerId {
    PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * (n - 1))
}

/// `User_<n>`.
fn user(n: i32) -> PcbLayerId {
    PcbLayerId(PcbLayerId::USER_1.0 + 2 * (n - 1))
}

/// The technical layers pads draw on, as `PAD::ViewGetLayers` lists them.
pub const PAD_TECH_LAYERS: [PcbLayerId; 11] = [
    PcbLayerId::F_MASK,
    PcbLayerId::B_MASK,
    PcbLayerId::F_PASTE,
    PcbLayerId::B_PASTE,
    PcbLayerId::F_ADHES,
    PcbLayerId::B_ADHES,
    PcbLayerId::F_SILKS,
    PcbLayerId::B_SILKS,
    PcbLayerId::DWGS_USER,
    PcbLayerId::ECO1_USER,
    PcbLayerId::ECO2_USER,
];

/// A board layer's view layers: its pads' technical shapes, when it has any, then the layer
/// itself.
fn board_entries(l: PcbLayerId) -> Vec<GalEntry> {
    let mut entries = Vec::new();
    if PAD_TECH_LAYERS.contains(&l) {
        entries.push(GalEntry::Drawn(RenderLayer::PadTech(l)));
    }
    entries.push(GalEntry::Drawn(RenderLayer::Board(l)));
    entries
}

/// `POINT_LAYER_FOR( l )`: the ring, then the cross. The list is front first, so the ring
/// draws over the cross, as `draw( const PCB_POINT* )` strokes the cross first.
fn point_entries(l: PcbLayerId) -> [GalEntry; 2] {
    [
        GalEntry::Drawn(RenderLayer::PointRing(l)),
        GalEntry::Drawn(RenderLayer::Point(l)),
    ]
}

/// The point layers `GAL_LAYER_ORDER` doesn't list.
const UNLISTED_POINT_LAYERS: [PcbLayerId; 12] = [
    PcbLayerId::F_MASK,
    PcbLayerId::F_SILKS,
    PcbLayerId::F_PASTE,
    PcbLayerId::F_ADHES,
    PcbLayerId::F_CRTYD,
    PcbLayerId::F_FAB,
    PcbLayerId::B_MASK,
    PcbLayerId::B_SILKS,
    PcbLayerId::B_PASTE,
    PcbLayerId::B_ADHES,
    PcbLayerId::B_CRTYD,
    PcbLayerId::B_FAB,
];

/// The order an unlisted layer keeps: its GAL id, past every listed index.
const UNLISTED_ORDER: i64 = 1000;

/// `GAL_LAYER_ORDER`, front first, restricted to the layers drawn here.
fn gal_layer_order() -> Vec<GalEntry> {
    use GalEntry::{Drawn, MarkerShadows};
    use RenderLayer as R;
    let mut order = vec![MarkerShadows];
    // Dwgs_User, Cmts_User, Eco1_User, Eco2_User, Edge_Cuts, Margin, then User_1 to User_45,
    // each with its zone layer.
    for l in [
        PcbLayerId::DWGS_USER,
        PcbLayerId::CMTS_USER,
        PcbLayerId::ECO1_USER,
        PcbLayerId::ECO2_USER,
        PcbLayerId::EDGE_CUTS,
        PcbLayerId::MARGIN,
    ]
    .into_iter()
    .chain((1..=45).map(user))
    {
        order.extend(board_entries(l));
        order.push(Drawn(R::Zone(l)));
        order.extend(point_entries(l));
    }
    // POINT_LAYER_FOR( F_Cu ).
    order.extend(point_entries(PcbLayerId::F_CU));
    // LAYER_VIA_HOLES, LAYER_VIA_HOLEWALLS, LAYER_PAD_PLATEDHOLES, LAYER_PAD_HOLEWALLS,
    // LAYER_NON_PLATEDHOLES.
    order.extend(
        [
            R::ViaHoles,
            R::ViaHoleWalls,
            R::PadPlatedHoles,
            R::PadHoleWalls,
            R::NonPlatedHoles,
        ]
        .map(Drawn),
    );
    // The front side.
    order.push(Drawn(R::PadCopper(PcbLayerId::F_CU)));
    order.push(Drawn(R::ViaCopper(PcbLayerId::F_CU)));
    for l in [
        PcbLayerId::F_CU,
        PcbLayerId::F_MASK,
        PcbLayerId::F_SILKS,
        PcbLayerId::F_PASTE,
        PcbLayerId::F_ADHES,
        PcbLayerId::F_CRTYD,
        PcbLayerId::F_FAB,
    ] {
        order.extend(board_entries(l));
        order.push(Drawn(R::Zone(l)));
    }
    // The inner layers, front to back.
    for l in (1..=30).map(inner) {
        order.push(Drawn(R::PadCopper(l)));
        order.push(Drawn(R::ViaCopper(l)));
        order.extend(point_entries(l));
        order.push(Drawn(R::Board(l)));
        order.push(Drawn(R::Zone(l)));
    }
    // The back side.
    order.push(Drawn(R::PadCopper(PcbLayerId::B_CU)));
    order.push(Drawn(R::ViaCopper(PcbLayerId::B_CU)));
    order.extend(point_entries(PcbLayerId::B_CU));
    for l in [
        PcbLayerId::B_CU,
        PcbLayerId::B_MASK,
        PcbLayerId::B_SILKS,
        PcbLayerId::B_PASTE,
        PcbLayerId::B_ADHES,
        PcbLayerId::B_CRTYD,
        PcbLayerId::B_FAB,
    ] {
        order.extend(board_entries(l));
        order.push(Drawn(R::Zone(l)));
    }
    // The bitmap layers, behind everything: the user layers, then front, inner and back.
    order.extend(
        [
            PcbLayerId::DWGS_USER,
            PcbLayerId::CMTS_USER,
            PcbLayerId::ECO1_USER,
            PcbLayerId::ECO2_USER,
            PcbLayerId::EDGE_CUTS,
            PcbLayerId::MARGIN,
        ]
        .into_iter()
        .chain((1..=45).map(user))
        .chain([
            PcbLayerId::F_CU,
            PcbLayerId::F_MASK,
            PcbLayerId::F_SILKS,
            PcbLayerId::F_PASTE,
            PcbLayerId::F_ADHES,
            PcbLayerId::F_CRTYD,
            PcbLayerId::F_FAB,
        ])
        .chain((1..=30).map(inner))
        .chain([
            PcbLayerId::B_CU,
            PcbLayerId::B_MASK,
            PcbLayerId::B_SILKS,
            PcbLayerId::B_PASTE,
            PcbLayerId::B_ADHES,
            PcbLayerId::B_CRTYD,
            PcbLayerId::B_FAB,
        ])
        .map(|l| Drawn(R::Bitmap(l))),
    );
    order
}

/// `VIEW::TOP_LAYER_MODIFIER`: `-MAX_LAYERS_FOR_VIEW`. Any value larger than the list works.
const TOP_LAYER_MODIFIER: i64 = -100_000;

/// The order KiCad draws the render layers in with `active` as the active layer, back to
/// front: `ApplyPcbGalLayerOrder` followed by `PCB_DRAW_PANEL_GAL::SetTopLayer( active )`.
///
/// A layer's rendering order is its index in `GAL_LAYER_ORDER`; a layer brought to the top
/// gains `TOP_LAYER_MODIFIER`. The lowest order is drawn last, in front.
pub fn draw_order(active: PcbLayerId) -> Vec<RenderLayer> {
    let entries = gal_layer_order();
    use GalEntry::Drawn;
    use RenderLayer as R;
    let mut order: Vec<(i64, GalEntry)> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        order.push((i as i64, *e));
        // Each drill symbol layer takes its board layer's order.
        if let Drawn(R::Board(l)) = e {
            order.push((i as i64, Drawn(R::DrillSymbol(*l))));
        }
    }
    for l in UNLISTED_POINT_LAYERS {
        let rank = UNLISTED_ORDER + i64::from(l.0);
        order.push((rank, Drawn(R::Point(l))));
        order.push((rank, Drawn(R::PointRing(l))));
    }
    let index_of = |e: GalEntry| entries.iter().position(|x| *x == e);
    let mut top: Vec<GalEntry> = Vec::new();
    let set_top = |e: GalEntry, top: &mut Vec<GalEntry>| {
        if !top.contains(&e) {
            top.push(e);
        }
    };
    set_top(Drawn(R::Board(active)), &mut top);
    set_top(Drawn(R::PadTech(active)), &mut top);
    // Layers that always have the on-top attribute.
    for l in [
        R::ViaHoles,
        R::ViaHoleWalls,
        R::PadPlatedHoles,
        R::PadHoleWalls,
        R::NonPlatedHoles,
    ] {
        set_top(Drawn(l), &mut top);
    }
    set_top(GalEntry::MarkerShadows, &mut top);

    let front = [
        PcbLayerId::F_CU,
        PcbLayerId::F_ADHES,
        PcbLayerId::F_PASTE,
        PcbLayerId::F_SILKS,
        PcbLayerId::F_MASK,
        PcbLayerId::F_FAB,
        PcbLayerId::F_CRTYD,
    ];
    let back = [
        PcbLayerId::B_CU,
        PcbLayerId::B_ADHES,
        PcbLayerId::B_PASTE,
        PcbLayerId::B_SILKS,
        PcbLayerId::B_MASK,
        PcbLayerId::B_FAB,
        PcbLayerId::B_CRTYD,
    ];
    let extra: Option<&[PcbLayerId]> = if is_front_layer(active) {
        Some(&front)
    } else if is_back_layer(active) {
        Some(&back)
    } else {
        None
    };
    let mut overrides: Vec<(GalEntry, i64)> = Vec::new();
    if let Some(extra) = extra {
        for &l in extra {
            set_top(Drawn(R::Board(l)), &mut top);
            set_top(Drawn(R::PadTech(l)), &mut top);
            set_top(Drawn(R::Zone(l)), &mut top);
            set_top(Drawn(R::PadCopper(l)), &mut top);
            set_top(Drawn(R::ViaCopper(l)), &mut top);
            set_top(Drawn(R::Point(l)), &mut top);
            set_top(Drawn(R::PointRing(l)), &mut top);
        }
        // Move the active layer to the top of the stack but below all the overlay layers.
        if !active.is_copper()
            && let Some(marker) = index_of(GalEntry::MarkerShadows)
        {
            let marker = marker as i64 + TOP_LAYER_MODIFIER;
            overrides.push((Drawn(R::PadTech(active)), marker + 1));
            overrides.push((Drawn(R::Board(active)), marker + 1));
            overrides.push((Drawn(R::Zone(active)), marker + 2));
            overrides.push((Drawn(R::Point(active)), marker + 3));
            overrides.push((Drawn(R::PointRing(active)), marker + 3));
        }
    }
    if active.is_copper() {
        set_top(Drawn(R::Zone(active)), &mut top);
        set_top(Drawn(R::PadCopper(active)), &mut top);
        set_top(Drawn(R::ViaCopper(active)), &mut top);
    }
    set_top(Drawn(R::Point(active)), &mut top);
    set_top(Drawn(R::PointRing(active)), &mut top);
    set_top(Drawn(R::Bitmap(active)), &mut top);

    for (rank, entry) in order.iter_mut() {
        if top.contains(entry) {
            *rank += TOP_LAYER_MODIFIER;
        }
        if let Some((_, value)) = overrides.iter().find(|(e, _)| e == entry) {
            *rank = *value;
        }
    }
    // Highest order first: back to front. The sort is stable, so equal orders keep their
    // places in the list.
    order.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    order
        .into_iter()
        .filter_map(|(_, e)| match e {
            GalEntry::Drawn(l) => Some(l),
            GalEntry::MarkerShadows => None,
        })
        .collect()
}

/// Which layers to draw: the board layers shown, and the pad, via and zone switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerMask {
    /// The board layers shown.
    pub layers: LayerSet,
    /// `LAYER_PADS`: pad copper, pad holes and pads on technical layers (`PAD::ViewGetLOD`).
    pub pads: bool,
    /// `LAYER_VIAS`: via copper and via holes.
    pub vias: bool,
    /// `LAYER_ZONES`: zone fills.
    pub zones: bool,
}

impl LayerMask {
    /// Every layer shown.
    pub fn all() -> LayerMask {
        LayerMask {
            layers: LayerSet(u128::MAX),
            pads: true,
            vias: true,
            zones: true,
        }
    }

    /// The board's enabled layers shown.
    pub fn enabled(board: &Board) -> LayerMask {
        let layers: Vec<PcbLayerId> = board.layers.iter().map(|(id, _)| id).collect();
        LayerMask {
            layers: LayerSet::from_layers(&layers),
            ..LayerMask::all()
        }
    }

    /// Whether a render layer is drawn. Hole layers follow the pad or via switch; pad holes
    /// stay visible while any layer is. Points and drill symbols follow their board layer.
    pub fn shows(&self, layer: RenderLayer) -> bool {
        let on = |l: PcbLayerId| l.0 >= 0 && self.layers.contains(l);
        match layer {
            RenderLayer::Board(l) => on(l),
            RenderLayer::PadTech(l) => self.pads && on(l),
            RenderLayer::Zone(l) => self.zones && on(l),
            RenderLayer::PadCopper(l) => self.pads && on(l),
            RenderLayer::ViaCopper(l) => self.vias && on(l),
            RenderLayer::ViaHoles | RenderLayer::ViaHoleWalls => self.vias,
            RenderLayer::PadPlatedHoles
            | RenderLayer::PadHoleWalls
            | RenderLayer::NonPlatedHoles => self.pads,
            // `PAD::ViewGetLOD` and `PCB_VIA::ViewGetLOD` show drill symbols with their map's
            // layer, whatever the pad and via switches say.
            // `SetRequired( BITMAP_LAYER_FOR( layer ), layer )`: images show with their layer.
            RenderLayer::Point(l)
            | RenderLayer::PointRing(l)
            | RenderLayer::DrillSymbol(l)
            | RenderLayer::Bitmap(l) => on(l),
        }
    }
}

impl Default for LayerMask {
    fn default() -> Self {
        LayerMask::all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(order: &[RenderLayer], l: RenderLayer) -> usize {
        order.iter().position(|o| *o == l).unwrap()
    }

    #[test]
    fn every_drawn_layer_appears_once() {
        let order = draw_order(PcbLayerId::F_CU);
        let mut sorted = order.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), order.len());
        // 6 user-defined, 45 user, 14 front/back technical and copper, 30 inner layers, each
        // with a zone layer; pad and via copper on 32 copper layers; five hole layers; and a
        // pad layer for each of the eleven technical layers pads draw on; and a drill symbol
        // layer, two point layers (cross and ring) and a bitmap layer for every board layer.
        let board_layers = 6 + 45 + 14 + 30;
        assert_eq!(
            order.len(),
            (6 + 45 + 14 + 30) * 2 + 32 * 2 + 5 + PAD_TECH_LAYERS.len() + board_layers * 4
        );
    }

    #[test]
    fn front_layers_come_forward_when_front_is_active() {
        let order = draw_order(PcbLayerId::F_CU);
        // Edge cuts sit above the inner and back copper but under the front side.
        let edge = at(&order, RenderLayer::Board(PcbLayerId::EDGE_CUTS));
        assert!(at(&order, RenderLayer::Board(inner(1))) < edge);
        assert!(at(&order, RenderLayer::Board(PcbLayerId::B_CU)) < edge);
        assert!(edge < at(&order, RenderLayer::Board(PcbLayerId::F_FAB)));
        // Holes are drawn last of all but the active layer's points.
        let n = order.len();
        assert_eq!(order[n - 3], RenderLayer::ViaHoles);
        assert_eq!(order[n - 1], RenderLayer::PointRing(PcbLayerId::F_CU));
    }

    #[test]
    fn drill_symbols_and_points_sit_with_their_layers() {
        use RenderLayer as R;
        let order = draw_order(PcbLayerId::F_CU);
        let dwgs = at(&order, R::Board(PcbLayerId::DWGS_USER));
        assert_eq!(at(&order, R::DrillSymbol(PcbLayerId::DWGS_USER)), dwgs + 1);
        // F.Cu's points are in front of every board layer, the ring over the cross.
        let cross = at(&order, R::Point(PcbLayerId::F_CU));
        assert_eq!(at(&order, R::PointRing(PcbLayerId::F_CU)), cross + 1);
        assert!(cross > at(&order, R::Board(PcbLayerId::F_FAB)));
        // A point layer the GAL order doesn't list keeps its id as its order: behind it all.
        assert!(
            at(&order, R::PointRing(PcbLayerId::B_SILKS)) < at(&order, R::Board(PcbLayerId::B_FAB))
        );
    }

    /// `GAL_LAYER_ORDER` lists the bitmap layers last, behind everything, and `SetTopLayer`
    /// brings the active layer's forward with the other top layers.
    #[test]
    fn images_sit_behind_all_but_the_active_layers() {
        use RenderLayer as R;
        let order = draw_order(PcbLayerId::F_CU);
        // Back to front: B.Fab's images first, the user layers' last of the bitmap layers.
        let back = at(&order, R::Bitmap(PcbLayerId::B_FAB));
        assert!(back < at(&order, R::Bitmap(PcbLayerId::IN1_CU)));
        assert!(back < at(&order, R::Board(PcbLayerId::B_FAB)));
        let active = at(&order, R::Bitmap(PcbLayerId::F_CU));
        let dwgs = at(&order, R::Bitmap(PcbLayerId::DWGS_USER));
        assert!(dwgs < at(&order, R::Board(PcbLayerId::B_CU)));
        assert!(active > at(&order, R::Board(PcbLayerId::DWGS_USER)));
        assert!(active < at(&order, R::Board(PcbLayerId::F_FAB)));
    }

    #[test]
    fn back_layers_come_forward_when_back_is_active() {
        let order = draw_order(PcbLayerId::B_CU);
        assert!(
            at(&order, RenderLayer::Board(PcbLayerId::F_CU))
                < at(&order, RenderLayer::Board(PcbLayerId::B_CU))
        );
        assert!(
            at(&order, RenderLayer::PadCopper(PcbLayerId::B_CU))
                > at(&order, RenderLayer::Board(PcbLayerId::B_CU))
        );
    }

    #[test]
    fn an_active_technical_layer_goes_in_front_of_the_holes() {
        let order = draw_order(PcbLayerId::F_SILKS);
        let n = order.len();
        assert_eq!(order[n - 1], RenderLayer::Board(PcbLayerId::F_SILKS));
        // Its pads' shapes sit just under it, and its zones under those.
        assert_eq!(order[n - 2], RenderLayer::PadTech(PcbLayerId::F_SILKS));
        assert_eq!(order[n - 3], RenderLayer::Zone(PcbLayerId::F_SILKS));
    }
}
