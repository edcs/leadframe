// Ported from KiCad: none (Leadframe's view: a centre and a zoom, where KiCad's VIEW keeps a centre, a scale and a world-to-screen matrix); the scale conversion from include/gal/graphics_abstraction_layer.h (GAL::computeWorldScale), include/base_units.h (PCB_WORLD_UNIT), common/advanced_config.cpp (m_ScreenDPI) and common/view/view.cpp (VIEW::GetViewport, VIEW::SetMirror) @ 2608f6001b
// Deliberate differences: a mirrored camera flips X about the viewport's centre, which is what `VIEW::SetMirror( true, false )` does with the view's centre kept. One Leadframe pixel counts as one of KiCad's screen pixels, whatever the display's pixel ratio, and the zoom correction factor is its default of 1.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The view onto the board.

use lf_geom::{Vector2I, ki_round};

/// What the viewport shows: the board point at its centre and how many board units one pixel
/// covers. Board and screen both have Y pointing down. A mirrored camera sees the board from
/// the back, as `VIEW::SetMirror( true, false )` flips KiCad's view: board X runs leftwards on
/// screen, about the viewport's centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub center_iu: (f64, f64),
    pub iu_per_px: f64,
    pub mirrored: bool,
}

/// `ADVANCED_CFG::m_ScreenDPI`: the dots per inch KiCad's GAL assumes.
const SCREEN_DPI: f64 = 91.0;

/// `PCB_WORLD_UNIT`: inches per board unit.
const PCB_WORLD_UNIT: f64 = 1.0 / 1_000_000.0 / 25.4;

impl Camera {
    /// `VIEW::GetScale` for this camera: KiCad's zoom factor, which `ViewGetLOD` thresholds
    /// compare with. `GAL::computeWorldScale` gives `pixels per board unit = m_screenDPI *
    /// m_worldUnitLength * zoom`, so the zoom is `1 / ( iu_per_px * 91 * PCB_WORLD_UNIT )`.
    pub fn view_scale(&self) -> f64 {
        1.0 / (self.iu_per_px.max(f64::MIN_POSITIVE) * SCREEN_DPI * PCB_WORLD_UNIT)
    }

    /// The `iu_per_px` at which the view's scale is `scale`: [`Camera::view_scale`] turned
    /// round.
    pub fn iu_per_px_at_scale(scale: f64) -> f64 {
        1.0 / (scale * SCREEN_DPI * PCB_WORLD_UNIT)
    }

    /// `VIEW::GetViewport` for a viewport of `size` pixels: the board box it shows,
    /// `[x_min, y_min, x_max, y_max]` in board units.
    pub fn viewport(&self, size: (f64, f64)) -> [f64; 4] {
        let (hw, hh) = (size.0 * self.iu_per_px / 2.0, size.1 * self.iu_per_px / 2.0);
        let (cx, cy) = self.center_iu;
        [cx - hw, cy - hh, cx + hw, cy + hh]
    }

    /// The sign screen X takes from board X: -1 when mirrored.
    fn x_sign(&self) -> f64 {
        if self.mirrored { -1.0 } else { 1.0 }
    }

    /// The board point at `px` pixels from the viewport centre (X right, Y down).
    pub fn screen_to_board(&self, px: (f64, f64)) -> Vector2I {
        Vector2I::new(
            ki_round(self.center_iu.0 + self.x_sign() * px.0 * self.iu_per_px),
            ki_round(self.center_iu.1 + px.1 * self.iu_per_px),
        )
    }

    /// Where a board point is, in pixels from the viewport centre.
    pub fn board_to_screen(&self, at: Vector2I) -> (f64, f64) {
        (
            self.x_sign() * (f64::from(at.x) - self.center_iu.0) / self.iu_per_px,
            (f64::from(at.y) - self.center_iu.1) / self.iu_per_px,
        )
    }

    /// The board point at `px` pixels from the top-left corner of a viewport of `viewport`
    /// pixels.
    pub fn viewport_to_board(&self, px: (f64, f64), viewport: (f64, f64)) -> Vector2I {
        self.screen_to_board((px.0 - viewport.0 / 2.0, px.1 - viewport.1 / 2.0))
    }

    /// A camera that fits `bounds` (`[x_min, y_min, x_max, y_max]` in board units) into a
    /// viewport of `viewport` pixels, with a margin of a twentieth on each side.
    pub fn fit(bounds: [f64; 4], viewport: (f64, f64)) -> Camera {
        let [x0, y0, x1, y1] = bounds;
        let w = (x1 - x0).max(1.0) * 1.1;
        let h = (y1 - y0).max(1.0) * 1.1;
        let iu_per_px = (w / viewport.0.max(1.0)).max(h / viewport.1.max(1.0));
        Camera {
            center_iu: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            iu_per_px,
            mirrored: false,
        }
    }
}

impl Default for Camera {
    /// The origin at 10 µm a pixel.
    fn default() -> Self {
        Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: 10_000.0,
            mirrored: false,
        }
    }
}
