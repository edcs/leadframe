// Ported from KiCad: pcbnew/pcb_draw_panel_gal.cpp (GAL_LAYER_ORDER, ApplyPcbGalLayerOrder, PCB_DRAW_PANEL_GAL::SetTopLayer), common/view/view.cpp (VIEW::SetTopLayer, TOP_LAYER_MODIFIER), pcbnew/pad.cpp (PAD::ViewGetLayers, PAD::ViewGetLOD), pcbnew/pcb_track.cpp (PCB_VIA::ViewGetLOD), pcbnew/pcb_draw_panel_gal.cpp (ApplyPcbGalLayerDeps, the net-name layers' SetRequired), include/layer_ids.h (NETNAMES_LAYER_INDEX, LAYER_PAD_NETNAMES and its front and back twins, LAYER_VIA_NETNAMES, ZONE_LAYER_FOR, PAD_COPPER_LAYER_FOR, VIA_COPPER_LAYER_FOR, POINT_LAYER_FOR, DRILL_SYMBOL_LAYER_FOR, BITMAP_LAYER_FOR, the hole layers), pcbnew/pcb_reference_image.cpp (PCB_REFERENCE_IMAGE::ViewGetLayers), pcbnew/plot_brditems_plotter.cpp (images never plot) @ 2608f6001b
// Deliberate differences: a pad's shape on a technical layer is a view layer of its own, listed just under that layer's graphics, where KiCad draws both on the one layer and hides the pad by level of detail. Only the view layers this renderer draws are listed, in KiCad's relative order; the clearance, overlay and UI layers are left out, which doesn't change the order of the rest. Net-name layers show by a switch of their own for pads, vias and tracks, and where `PAD::ViewGetLOD` and `PCB_VIA::ViewGetLOD` hide an item's name unless it flashes on a shown layer, a pad or via name layer here shows while F.Cu, B.Cu or any copper layer (as fits the layer) does; `LAYER_TRACKS` and the footprint side switches aren't modelled. A point draws on two view layers at its point layer's place, the cross and then the ring, because a mesh has one colour and KiCad draws the two in different ones. A point layer `GAL_LAYER_ORDER` doesn't list (the front and back technical layers) keeps its GAL id as its order, as KiCad's view does; any number past the listed ones gives the same order, and 1000 plus the board layer is used. A drill symbol layer takes its board layer's order before the active layer is brought forward, as `ApplyPcbGalLayerOrder` sets it, and is drawn just in front of that layer where KiCad leaves the tie to `std::sort`. Points have no `LAYER_POINTS` switch: they show while their board layer does. LAYER_MARKER_SHADOWS stays in the list as a marker, because SetTopLayer places an active non-copper layer next to it. Zone outlines, rule-area outlines and teardrop fills are layers of their own that the order doesn't list: the renderer draws them with the board or zone layer the zone display mode puts them on. Via copper is drawn per copper layer, as KiCad 11 does, so LAYER_VIA_THROUGH and its blind, buried and micro siblings have nothing to draw and are left out.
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
    /// `LAYER_VIA_STITCHING`: the outlines `PCB_VIA_STITCH::ViewDraw` draws for via-stitching
    /// generators.
    ViaStitching,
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
    /// `LAYER_PAD_NETNAMES`: the numbers and net names of pads on several copper layers, or
    /// on one inner layer, and of plated pads on one outer layer.
    PadNetnames,
    /// `LAYER_PAD_FR_NETNAMES`: the numbers and net names of unplated pads on F.Cu alone.
    PadFrNetnames,
    /// `LAYER_PAD_BK_NETNAMES`: the numbers and net names of unplated pads on B.Cu alone.
    PadBkNetnames,
    /// `LAYER_VIA_NETNAMES`: the net names and layer spans written on vias.
    ViaNetnames,
    /// `NETNAMES_LAYER_INDEX( layer )`: the net names along the tracks and arcs on a copper
    /// layer.
    TrackNetnames(PcbLayerId),
    /// The outlines `draw( const ZONE* )` strokes for the zones on a board layer, other than
    /// rule areas. They aren't in [`draw_order`]: the renderer draws them with the board layer,
    /// or with the zone layer when fills are hidden, as `zoneOutlineOnly` moves them there.
    ZoneOutline(PcbLayerId),
    /// The outlines of the rule areas on a board layer, which KiCad always draws on the zone
    /// layer. Not in [`draw_order`]: the renderer draws them with the zone layer.
    RuleAreaOutline(PcbLayerId),
    /// The fills of the teardrops on a board layer, which KiCad fills whatever the zone display
    /// mode. Not in [`draw_order`]: the renderer draws them with the zone layer.
    TeardropFill(PcbLayerId),
    /// Text, text box text and dimension text on a board layer of neither side (User, Dwgs,
    /// Cmts, Eco, Edge.Cuts, Margin and the like). Not in [`draw_order`]: the renderer draws
    /// it with the board layer, and seen from the back reflects each text to read as `draw`
    /// strokes it on a flipped view (see [`crate::Scene`]'s flip axes).
    SidelessText(PcbLayerId),
    /// Outline-font text on a board layer of neither side, drawn from its cached glyphs, as
    /// the front view shows it. Not in [`draw_order`]: the renderer draws it with the board
    /// layer, seen from the front only, because `draw` strokes such a text again on a flipped
    /// view rather than reflect it ([`RenderLayer::BackViewText`]).
    FrontViewText(PcbLayerId),
    /// The texts of [`RenderLayer::FrontViewText`] as `draw` strokes them again on a flipped
    /// view: in the stroke font, mirrored at a moved anchor. Not in [`draw_order`]: the
    /// renderer draws it with the board layer, seen from the back only.
    BackViewText(PcbLayerId),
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
            | RenderLayer::Bitmap(l)
            | RenderLayer::TrackNetnames(l)
            | RenderLayer::ZoneOutline(l)
            | RenderLayer::RuleAreaOutline(l)
            | RenderLayer::TeardropFill(l)
            | RenderLayer::SidelessText(l)
            | RenderLayer::FrontViewText(l)
            | RenderLayer::BackViewText(l) => Some(l),
            _ => None,
        }
    }

    /// Whether this is one of the net-name layers, whose text shows only when zoomed in.
    pub fn is_netname(self) -> bool {
        matches!(
            self,
            RenderLayer::PadNetnames
                | RenderLayer::PadFrNetnames
                | RenderLayer::PadBkNetnames
                | RenderLayer::ViaNetnames
                | RenderLayer::TrackNetnames(_)
        )
    }

    /// Whether KiCad's plotter draws what is on this layer. `kicad-cli` doesn't plot
    /// `PCB_POINT`, so a render check against its output (`cargo xtask render-check`) must leave
    /// the point layers out; drill symbols are plotted on their map's layer. Reference images
    /// never plot (`PlotFootprintGraphicItems` and `PlotStandardLayer` skip them), and nor do
    /// net names and pad numbers, which only the canvas draws. Zone outlines are left out of
    /// plots (`m_isPrinting` in `draw( const ZONE* )`).
    pub fn plotted(self) -> bool {
        !self.is_netname()
            && !matches!(
                self,
                RenderLayer::Point(_)
                    | RenderLayer::PointRing(_)
                    | RenderLayer::Bitmap(_)
                    | RenderLayer::ZoneOutline(_)
                    | RenderLayer::RuleAreaOutline(_)
                    | RenderLayer::ViaStitching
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
    // LAYER_MARKER_SHADOWS, then LAYER_PAD_NETNAMES and LAYER_VIA_NETNAMES.
    let mut order = vec![MarkerShadows, Drawn(R::PadNetnames), Drawn(R::ViaNetnames)];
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
    // LAYER_POINTS and LAYER_VIA_STITCHING.
    order.push(Drawn(R::ViaStitching));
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
    order.push(Drawn(R::PadFrNetnames));
    order.push(Drawn(R::TrackNetnames(PcbLayerId::F_CU)));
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
        order.push(Drawn(R::TrackNetnames(l)));
        order.push(Drawn(R::PadCopper(l)));
        order.push(Drawn(R::ViaCopper(l)));
        order.extend(point_entries(l));
        order.push(Drawn(R::Board(l)));
        order.push(Drawn(R::Zone(l)));
    }
    // The back side.
    order.push(Drawn(R::PadBkNetnames));
    order.push(Drawn(R::TrackNetnames(PcbLayerId::B_CU)));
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
        R::PadNetnames,
        R::ViaNetnames,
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
        // LAYER_PAD_FR_NETNAMES and NETNAMES_LAYER_INDEX( F_Cu ), or their back twins.
        let side = if is_front_layer(active) {
            [R::PadFrNetnames, R::TrackNetnames(PcbLayerId::F_CU)]
        } else {
            [R::PadBkNetnames, R::TrackNetnames(PcbLayerId::B_CU)]
        };
        for l in side {
            set_top(Drawn(l), &mut top);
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
            // "Fix up pad and via netnames to be below."
            overrides.push((Drawn(R::PadNetnames), marker + 4));
            overrides.push((Drawn(R::ViaNetnames), marker + 5));
        }
    }
    if active.is_copper() {
        set_top(Drawn(R::Zone(active)), &mut top);
        set_top(Drawn(R::PadCopper(active)), &mut top);
        set_top(Drawn(R::ViaCopper(active)), &mut top);
        // Display labels for copper layers on the top.
        set_top(Drawn(R::TrackNetnames(active)), &mut top);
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
    /// Pad numbers and net names (`LAYER_PAD_NETNAMES` and its front and back twins).
    pub pad_netnames: bool,
    /// Via net names (`LAYER_VIA_NETNAMES`).
    pub via_netnames: bool,
    /// Track net names (the `NETNAMES_LAYER_INDEX` layers).
    pub track_netnames: bool,
    /// Draw only what KiCad's plotter puts on the shown board layers, plotting with no drill
    /// marks: the layers [`RenderLayer::plotted`] accepts that belong to a board layer. Holes,
    /// points, images, zone outlines and names are left out. The render check compares this
    /// with `kicad-cli pcb export svg --drill-shape-opt 0`.
    pub plotted_only: bool,
}

impl LayerMask {
    /// Every layer shown.
    pub fn all() -> LayerMask {
        LayerMask {
            layers: LayerSet(u128::MAX),
            pads: true,
            vias: true,
            zones: true,
            pad_netnames: true,
            via_netnames: true,
            track_netnames: true,
            plotted_only: false,
        }
    }

    /// What a plot of one board layer with no drill marks shows (see
    /// [`LayerMask::plotted_only`]).
    pub fn plotted(layer: PcbLayerId) -> LayerMask {
        LayerMask {
            layers: LayerSet::from_layers(&[layer]),
            pad_netnames: false,
            via_netnames: false,
            track_netnames: false,
            plotted_only: true,
            ..LayerMask::all()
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
    ///
    /// Net names follow their own switch. A track's net names also need its copper layer
    /// (`SetRequired( GetNetnameLayer( layer ), layer )`); pad numbers need the pad switch
    /// (`SetRequired( LAYER_PAD_NETNAMES, LAYER_PADS )`) and via names the via switch. Where
    /// `PAD::ViewGetLOD` and `PCB_VIA::ViewGetLOD` ask each item whether it flashes on a shown
    /// layer, a whole layer is asked here: front and back pad names need F.Cu or B.Cu, and the
    /// others any copper layer.
    pub fn shows(&self, layer: RenderLayer) -> bool {
        if self.plotted_only && !(layer.plotted() && layer.board_layer().is_some()) {
            return false;
        }
        let on = |l: PcbLayerId| l.0 >= 0 && self.layers.contains(l);
        let any_copper = self.layers.0 & LayerSet::all_cu_mask().0 != 0;
        match layer {
            RenderLayer::Board(l)
            | RenderLayer::SidelessText(l)
            | RenderLayer::FrontViewText(l)
            | RenderLayer::BackViewText(l) => on(l),
            RenderLayer::PadTech(l) => self.pads && on(l),
            RenderLayer::Zone(l)
            | RenderLayer::ZoneOutline(l)
            | RenderLayer::RuleAreaOutline(l)
            | RenderLayer::TeardropFill(l) => self.zones && on(l),
            RenderLayer::PadCopper(l) => self.pads && on(l),
            RenderLayer::ViaCopper(l) => self.vias && on(l),
            RenderLayer::ViaHoles | RenderLayer::ViaHoleWalls => self.vias,
            // Its own switch in KiCad, on by default; there is none here.
            RenderLayer::ViaStitching => true,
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
            RenderLayer::PadNetnames => self.pads && self.pad_netnames && any_copper,
            RenderLayer::PadFrNetnames => self.pads && self.pad_netnames && on(PcbLayerId::F_CU),
            RenderLayer::PadBkNetnames => self.pads && self.pad_netnames && on(PcbLayerId::B_CU),
            RenderLayer::ViaNetnames => self.vias && self.via_netnames && any_copper,
            RenderLayer::TrackNetnames(l) => self.track_netnames && on(l),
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
        // layer, two point layers (cross and ring) and a bitmap layer for every board layer;
        // and four pad and via net-name layers and one for each copper layer's tracks; and the
        // via-stitching layer.
        let board_layers = 6 + 45 + 14 + 30;
        assert_eq!(
            order.len(),
            (6 + 45 + 14 + 30) * 2
                + 32 * 2
                + 5
                + PAD_TECH_LAYERS.len()
                + board_layers * 4
                + 4
                + 32
                + 1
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
        // Pad and via names are drawn last of all, then the active layer's points, then the
        // holes.
        let n = order.len();
        assert_eq!(order[n - 1], RenderLayer::PadNetnames);
        assert_eq!(order[n - 2], RenderLayer::ViaNetnames);
        assert_eq!(order[n - 3], RenderLayer::PointRing(PcbLayerId::F_CU));
        assert_eq!(order[n - 5], RenderLayer::ViaHoles);
        // F.Cu's track and pad names sit over its copper, under the holes.
        let names = at(&order, RenderLayer::TrackNetnames(PcbLayerId::F_CU));
        assert_eq!(at(&order, RenderLayer::PadFrNetnames), names + 1);
        assert!(names > at(&order, RenderLayer::PadCopper(PcbLayerId::F_CU)));
        assert!(names < at(&order, RenderLayer::ViaHoles));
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

    /// Each kind of net name has its own switch; track names also follow their copper layer
    /// and pad names the pad switch, and none of them plot.
    #[test]
    fn netnames_layer_toggle() {
        use RenderLayer as R;
        let all = LayerMask::all();
        let names = [
            R::PadNetnames,
            R::PadFrNetnames,
            R::PadBkNetnames,
            R::ViaNetnames,
            R::TrackNetnames(PcbLayerId::F_CU),
            R::TrackNetnames(inner(3)),
        ];
        for l in names {
            assert!(all.shows(l), "{l:?}");
            assert!(!l.plotted(), "{l:?}");
            assert!(l.is_netname());
        }
        let mut mask = all;
        mask.pad_netnames = false;
        assert!(!mask.shows(R::PadNetnames) && !mask.shows(R::PadFrNetnames));
        assert!(mask.shows(R::ViaNetnames) && mask.shows(R::TrackNetnames(PcbLayerId::F_CU)));
        let mut mask = all;
        mask.track_netnames = false;
        assert!(!mask.shows(R::TrackNetnames(PcbLayerId::B_CU)));
        assert!(mask.shows(R::PadBkNetnames));
        let mut mask = all;
        mask.via_netnames = false;
        assert!(!mask.shows(R::ViaNetnames) && mask.shows(R::PadNetnames));
        // Hiding F.Cu hides its track names and its own pads' names, not the back's.
        let mut mask = all;
        mask.layers = LayerSet(mask.layers.0 & !(1u128 << PcbLayerId::F_CU.0));
        assert!(!mask.shows(R::TrackNetnames(PcbLayerId::F_CU)));
        assert!(!mask.shows(R::PadFrNetnames));
        assert!(mask.shows(R::PadBkNetnames) && mask.shows(R::PadNetnames));
        // The pad switch takes the pad names with it.
        let mut mask = all;
        mask.pads = false;
        assert!(!mask.shows(R::PadNetnames) && !mask.shows(R::PadBkNetnames));
        // With no copper layer shown, no pad or via names.
        let mut mask = all;
        mask.layers = LayerSet(mask.layers.0 & !LayerSet::all_cu_mask().0);
        assert!(!mask.shows(R::PadNetnames) && !mask.shows(R::ViaNetnames));
    }
}
