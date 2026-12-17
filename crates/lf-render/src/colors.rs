// Ported from KiCad: common/settings/builtin_color_themes.h (s_defaultTheme, the board entries), pcbnew/pcb_painter.cpp (PCB_RENDER_SETTINGS::LoadColors with the net-name colours, the normal path of PCB_RENDER_SETTINGS::GetColor), include/project/board_opacity_defaults.h (BOARD_OPACITY_DEFAULTS), include/gal/color4d.h (COLOR4D::FromCSSRGBA, GetBrightness, Inverted) @ 2608f6001b
// Deliberate differences: only the board-editor colours are kept, as named fields and a table of board-layer colours, so a future skinnable UI can override any of them. GetColor's selection, highlight and high-contrast paths are in the `emphasis` and `view_options` modules; its net-colour and group-edit paths aren't ported. A zone outline takes the zone colour at full alpha, as `draw( const ZONE* )` strokes it. Opacity overrides apply per render layer rather than per item type: pads, vias and zones have layers of their own, and the board layers that mix tracks and graphics take no override (both default to 1). Drill symbol layers take their board layer's colour without the pad or via opacity the hole drawing them would scale it by (both default to 1).
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's default board colours, and the colour each render layer draws in.

use std::collections::BTreeMap;

use lf_board::PcbLayerId;

use crate::layers::RenderLayer;

/// `COLOR4D`: red, green, blue and alpha, each from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color {
    /// `COLOR4D::WHITE`.
    pub const WHITE: Color = Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };

    /// `COLOR4D::FromCSSRGBA`: 8-bit channels and an alpha from 0 to 1.
    pub fn from_css_rgba(r: u8, g: u8, b: u8, a: f64) -> Color {
        Color {
            r: f64::from(r) / 255.0,
            g: f64::from(g) / 255.0,
            b: f64::from(b) / 255.0,
            a: a.clamp(0.0, 1.0),
        }
    }

    /// `COLOR4D::WithAlpha`.
    pub fn with_alpha(self, a: f64) -> Color {
        Color { a, ..self }
    }

    /// The colour as four `f32` channels, for the GPU.
    pub fn to_f32(self) -> [f32; 4] {
        [self.r as f32, self.g as f32, self.b as f32, self.a as f32]
    }
}

/// `BOARD_OPACITY_DEFAULTS`: the per-type opacities a project starts with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Opacity {
    pub tracks: f64,
    pub vias: f64,
    pub pads: f64,
    pub zones: f64,
    pub shapes: f64,
    /// `PCB_DISPLAY_OPTIONS::m_ImageOpacity`: reference images.
    pub images: f64,
}

impl Default for Opacity {
    fn default() -> Self {
        Opacity {
            tracks: 1.0,
            vias: 1.0,
            pads: 1.0,
            zones: 0.6,
            shapes: 1.0,
            images: 0.6,
        }
    }
}

/// The board editor's colours. Every field can be overridden; the defaults are KiCad's.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorTheme {
    /// Board-layer colours, by `PCB_LAYER_ID`.
    layers: BTreeMap<PcbLayerId, Color>,
    /// `LAYER_PCB_BACKGROUND`.
    pub background: Color,
    /// `LAYER_GRID`.
    pub grid: Color,
    /// `LAYER_GRID_AXES`.
    pub grid_axes: Color,
    /// `LAYER_CURSOR`.
    pub cursor: Color,
    /// `LAYER_AUX_ITEMS`.
    pub aux_items: Color,
    /// `LAYER_ANCHOR`.
    pub anchor: Color,
    /// `LAYER_POINTS`: the cross of a point.
    pub points: Color,
    /// `LAYER_VIA_STITCHING`: the outline and ticks of a via-stitching area.
    pub via_stitching: Color,
    /// `LAYER_SELECT_OVERLAY`: the selection outline.
    pub select_overlay: Color,
    /// `LAYER_LOCKED_ITEM_SHADOW`.
    pub locked_item_shadow: Color,
    /// `LAYER_RATSNEST`.
    pub ratsnest: Color,
    /// `LAYER_VIA_HOLES`.
    pub via_holes: Color,
    /// `LAYER_VIA_HOLEWALLS`.
    pub via_holewalls: Color,
    /// `LAYER_PAD_PLATEDHOLES` as the theme gives it. `LoadColors` draws plated holes in the
    /// background colour instead; see [`ColorTheme::render_color`].
    pub pad_plated_holes: Color,
    /// `LAYER_NON_PLATEDHOLES`.
    pub non_plated_holes: Color,
    /// `LAYER_DRC_ERROR`.
    pub drc_error: Color,
    /// `LAYER_DRC_WARNING`.
    pub drc_warning: Color,
    /// `LAYER_DRAWINGSHEET`.
    pub drawing_sheet: Color,
    /// `LAYER_PAGE_LIMITS`.
    pub page_limits: Color,
    /// `LAYER_BOARD_OUTLINE_AREA`.
    pub board_outline_area: Color,
    /// `NETNAMES_LAYER_ID_START`: net names on copper.
    pub netnames: Color,
    /// `LAYER_PAD_NETNAMES`.
    pub pad_netnames: Color,
    /// `LAYER_VIA_NETNAMES`, as the theme gives it. `LoadColors` never loads it, so via names
    /// draw in white; see [`ColorTheme::render_color`].
    pub via_netnames: Color,
    /// The per-type opacity overrides.
    pub opacity: Opacity,
}

fn css(r: u8, g: u8, b: u8, a: f64) -> Color {
    Color::from_css_rgba(r, g, b, a)
}

/// `In<n>_Cu`.
fn inner(n: i32) -> PcbLayerId {
    PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * (n - 1))
}

/// `User_<n>`.
fn user(n: i32) -> PcbLayerId {
    PcbLayerId(PcbLayerId::USER_1.0 + 2 * (n - 1))
}

impl ColorTheme {
    /// `s_defaultTheme`: KiCad's default board colours.
    pub fn kicad_default() -> ColorTheme {
        let mut layers = BTreeMap::new();
        layers.insert(PcbLayerId::F_CU, css(200, 52, 52, 1.0));
        let inner_colors = [
            (127, 200, 127),
            (206, 125, 44),
            (79, 203, 203),
            (219, 98, 139),
            (167, 165, 198),
            (40, 204, 217),
            (232, 178, 167),
            (242, 237, 161),
            (141, 203, 129),
            (237, 124, 51),
            (91, 195, 235),
            (247, 111, 142),
            (167, 165, 198),
            (40, 204, 217),
            (232, 178, 167),
            (242, 237, 161),
            (237, 124, 51),
            (91, 195, 235),
            (247, 111, 142),
            (167, 165, 198),
            (40, 204, 217),
            (232, 178, 167),
            (242, 237, 161),
            (237, 124, 51),
            (91, 195, 235),
            (247, 111, 142),
            (167, 165, 198),
            (40, 204, 217),
            (232, 178, 167),
            (242, 237, 161),
        ];
        for (n, (r, g, b)) in (1..).zip(inner_colors) {
            layers.insert(inner(n), css(r, g, b, 1.0));
        }
        layers.insert(PcbLayerId::B_CU, css(77, 127, 196, 1.0));

        layers.insert(PcbLayerId::B_ADHES, css(0, 0, 132, 1.0));
        layers.insert(PcbLayerId::F_ADHES, css(132, 0, 132, 1.0));
        layers.insert(PcbLayerId::B_PASTE, css(0, 194, 194, 0.9));
        layers.insert(PcbLayerId::F_PASTE, css(180, 160, 154, 0.9));
        layers.insert(PcbLayerId::B_SILKS, css(232, 178, 167, 1.0));
        layers.insert(PcbLayerId::F_SILKS, css(242, 237, 161, 1.0));
        layers.insert(PcbLayerId::B_MASK, css(2, 255, 238, 0.4));
        layers.insert(PcbLayerId::F_MASK, css(216, 100, 255, 0.4));
        layers.insert(PcbLayerId::DWGS_USER, css(194, 194, 194, 1.0));
        layers.insert(PcbLayerId::CMTS_USER, css(89, 148, 220, 1.0));
        layers.insert(PcbLayerId::ECO1_USER, css(180, 219, 210, 1.0));
        layers.insert(PcbLayerId::ECO2_USER, css(216, 200, 82, 1.0));
        layers.insert(PcbLayerId::EDGE_CUTS, css(208, 210, 205, 1.0));
        layers.insert(PcbLayerId::MARGIN, css(255, 38, 226, 1.0));
        layers.insert(PcbLayerId::B_CRTYD, css(38, 233, 255, 1.0));
        layers.insert(PcbLayerId::F_CRTYD, css(255, 38, 226, 1.0));
        layers.insert(PcbLayerId::B_FAB, css(88, 93, 132, 1.0));
        layers.insert(PcbLayerId::F_FAB, css(175, 175, 175, 1.0));
        // User_1 to User_45 cycle through four colours, except User_9.
        let user_cycle = [
            (194, 194, 194),
            (89, 148, 220),
            (180, 219, 210),
            (216, 200, 82),
        ];
        for n in 1..=45 {
            let (r, g, b) = if n == 9 {
                (232, 178, 167)
            } else {
                user_cycle[((n - 1) % 4) as usize]
            };
            layers.insert(user(n), css(r, g, b, 1.0));
        }

        ColorTheme {
            layers,
            background: css(0, 16, 35, 1.0),
            grid: css(132, 132, 132, 1.0),
            grid_axes: css(194, 194, 194, 1.0),
            cursor: css(255, 255, 255, 1.0),
            aux_items: css(255, 255, 255, 1.0),
            anchor: css(255, 38, 226, 1.0),
            points: css(255, 38, 226, 1.0),
            via_stitching: css(77, 204, 178, 1.0),
            select_overlay: css(4, 255, 67, 1.0),
            locked_item_shadow: css(255, 38, 226, 0.5),
            ratsnest: css(0, 248, 255, 0.35),
            via_holes: css(227, 183, 46, 1.0),
            via_holewalls: css(236, 236, 236, 1.0),
            pad_plated_holes: css(194, 194, 0, 1.0),
            non_plated_holes: css(26, 196, 210, 1.0),
            drc_error: css(215, 91, 107, 0.8),
            drc_warning: css(255, 208, 66, 0.8),
            drawing_sheet: css(200, 114, 171, 1.0),
            page_limits: css(132, 132, 132, 1.0),
            board_outline_area: css(100, 100, 100, 0.35),
            netnames: css(255, 255, 255, 0.7),
            pad_netnames: css(255, 255, 255, 0.9),
            via_netnames: css(50, 50, 50, 0.9),
            opacity: Opacity::default(),
        }
    }

    /// The theme's colour for a board layer. A layer the theme doesn't name is white, as
    /// `GetColor` falls back to `COLOR4D::WHITE`.
    pub fn layer(&self, layer: PcbLayerId) -> Color {
        self.layers.get(&layer).copied().unwrap_or(Color::WHITE)
    }

    /// Overrides a board layer's colour.
    pub fn set_layer(&mut self, layer: PcbLayerId, color: Color) {
        self.layers.insert(layer, color);
    }

    /// `LoadColors` for a board layer: an alpha under 0.2 would hide the layer, so it is raised
    /// to 0.2.
    fn board_layer(&self, layer: PcbLayerId) -> Color {
        let mut color = self.layer(layer);
        if color.a < 0.2 {
            color.a = 0.2;
        }
        color
    }

    /// The colour a render layer draws in: `GetColor` without selection, highlighting or high
    /// contrast. Zone fills, pad copper and via copper take their copper layer's colour; pad
    /// hole walls take the via hole colour; plated holes take the background.
    pub fn render_color(&self, layer: RenderLayer) -> Color {
        let o = &self.opacity;
        let scaled = |c: Color, k: f64| c.with_alpha(c.a * k);
        match layer {
            RenderLayer::Board(l)
            | RenderLayer::SidelessText(l)
            | RenderLayer::FrontViewText(l)
            | RenderLayer::BackViewText(l) => self.board_layer(l),
            // `GetColor` scales a pad's alpha by the pad opacity on every layer it draws on.
            RenderLayer::PadTech(l) => scaled(self.board_layer(l), o.pads),
            RenderLayer::Zone(l) | RenderLayer::TeardropFill(l) => {
                scaled(self.board_layer(l), o.zones)
            }
            // `draw( const ZONE* )` strokes the outline in the zone's colour at full alpha.
            RenderLayer::ZoneOutline(l) | RenderLayer::RuleAreaOutline(l) => {
                let c = scaled(self.board_layer(l), o.zones);
                if c.a > 0.0 { c.with_alpha(1.0) } else { c }
            }
            RenderLayer::PadCopper(l) => scaled(self.board_layer(l), o.pads),
            RenderLayer::ViaCopper(l) => scaled(self.board_layer(l), o.vias),
            RenderLayer::ViaHoles => scaled(self.via_holes, o.vias),
            RenderLayer::ViaHoleWalls => scaled(self.via_holewalls, o.vias),
            RenderLayer::PadPlatedHoles => scaled(self.background, o.pads),
            RenderLayer::PadHoleWalls => scaled(self.via_holes, o.pads),
            RenderLayer::NonPlatedHoles => scaled(self.non_plated_holes, o.pads),
            // `GetColor` maps every point layer to `LAYER_POINTS`; the ring takes the point's
            // board layer colour.
            RenderLayer::Point(_) => self.points,
            RenderLayer::ViaStitching => self.via_stitching,
            RenderLayer::PointRing(l) => self.board_layer(l),
            // `LoadColors` gives each drill symbol layer its board layer's colour.
            RenderLayer::DrillSymbol(l) => self.board_layer(l),
            // `draw( const PCB_REFERENCE_IMAGE* )` scales an image's alpha by its board layer's
            // colour, which `GetColor` scales by the image opacity.
            RenderLayer::Bitmap(l) => scaled(self.board_layer(l), o.images),
            // `LoadColors` gives LAYER_PAD_NETNAMES the track net-name colour.
            RenderLayer::PadNetnames => scaled(self.netnames, o.pads),
            // `GetColor` draws front and back pad names in their copper layer's name colour.
            RenderLayer::PadFrNetnames => scaled(self.copper_label(PcbLayerId::F_CU), o.pads),
            RenderLayer::PadBkNetnames => scaled(self.copper_label(PcbLayerId::B_CU), o.pads),
            // `LoadColors` never loads LAYER_VIA_NETNAMES, so `GetColor` falls back to white
            // and the theme's via name colour goes unused.
            RenderLayer::ViaNetnames => scaled(Color::WHITE, o.vias),
            RenderLayer::TrackNetnames(l) => scaled(self.copper_label(l), o.tracks),
        }
    }

    /// `LoadColors` for `GetNetnameLayer( layer )`: the net-name colour on a dark copper
    /// layer, and its inverse on a bright one, so names stay readable.
    fn copper_label(&self, layer: PcbLayerId) -> Color {
        let light = self.netnames;
        let c = self.board_layer(layer);
        // `COLOR4D::GetBrightness`: the weighted W3C formula.
        if c.r * 0.299 + c.g * 0.587 + c.b * 0.117 > 0.5 {
            // `COLOR4D::Inverted`.
            Color {
                r: 1.0 - light.r,
                g: 1.0 - light.g,
                b: 1.0 - light.b,
                a: light.a,
            }
        } else {
            light
        }
    }
}

impl Default for ColorTheme {
    fn default() -> Self {
        ColorTheme::kicad_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_layers_cycle_like_the_theme() {
        let t = ColorTheme::kicad_default();
        assert_eq!(t.layer(user(1)), css(194, 194, 194, 1.0));
        assert_eq!(t.layer(user(8)), css(216, 200, 82, 1.0));
        assert_eq!(t.layer(user(9)), css(232, 178, 167, 1.0));
        assert_eq!(t.layer(user(10)), css(89, 148, 220, 1.0));
        assert_eq!(t.layer(user(45)), css(194, 194, 194, 1.0));
        assert_eq!(t.layer(inner(30)), css(242, 237, 161, 1.0));
    }

    #[test]
    fn zone_fills_take_the_zone_opacity() {
        let t = ColorTheme::kicad_default();
        let fill = t.render_color(RenderLayer::Zone(PcbLayerId::B_CU));
        assert_eq!(fill, css(77, 127, 196, 0.6));
        assert_eq!(
            t.render_color(RenderLayer::PadHoleWalls),
            t.via_holes,
            "pad hole walls use the via hole colour"
        );
    }

    #[test]
    fn overrides_replace_a_layer() {
        let mut t = ColorTheme::kicad_default();
        t.set_layer(PcbLayerId::F_CU, Color::WHITE);
        assert_eq!(
            t.render_color(RenderLayer::Board(PcbLayerId::F_CU)),
            Color::WHITE
        );
        // An alpha below 0.2 is raised, as LoadColors does.
        t.set_layer(PcbLayerId::F_CU, Color::WHITE.with_alpha(0.0));
        assert_eq!(t.render_color(RenderLayer::Board(PcbLayerId::F_CU)).a, 0.2);
    }

    /// Net names take the label colour, inverted on a bright copper layer; via names are
    /// white, as `GetColor` falls back to.
    #[test]
    fn net_names_take_the_label_colour() {
        let t = ColorTheme::kicad_default();
        let label = css(255, 255, 255, 0.7);
        assert_eq!(t.render_color(RenderLayer::PadNetnames), label);
        assert_eq!(t.render_color(RenderLayer::PadFrNetnames), label);
        assert_eq!(
            t.render_color(RenderLayer::TrackNetnames(PcbLayerId::B_CU)),
            label
        );
        // In8.Cu (242, 237, 161) is bright: its names are dark.
        let dark = t.render_color(RenderLayer::TrackNetnames(inner(8)));
        assert_eq!((dark.r, dark.g, dark.b, dark.a), (0.0, 0.0, 0.0, 0.7));
        assert_eq!(t.render_color(RenderLayer::ViaNetnames), Color::WHITE);
    }
}
