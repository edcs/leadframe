// Ported from KiCad: none (Leadframe's view: a centre and a zoom, where KiCad's VIEW keeps a centre, a scale and a world-to-screen matrix)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The view onto the board.

use lf_geom::{Vector2I, ki_round};

/// What the viewport shows: the board point at its centre and how many board units one pixel
/// covers. Board and screen both have Y pointing down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub center_iu: (f64, f64),
    pub iu_per_px: f64,
}

impl Camera {
    /// The board point at `px` pixels from the viewport centre (X right, Y down).
    pub fn screen_to_board(&self, px: (f64, f64)) -> Vector2I {
        Vector2I::new(
            ki_round(self.center_iu.0 + px.0 * self.iu_per_px),
            ki_round(self.center_iu.1 + px.1 * self.iu_per_px),
        )
    }

    /// Where a board point is, in pixels from the viewport centre.
    pub fn board_to_screen(&self, at: Vector2I) -> (f64, f64) {
        (
            (f64::from(at.x) - self.center_iu.0) / self.iu_per_px,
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
        }
    }
}

impl Default for Camera {
    /// The origin at 10 µm a pixel.
    fn default() -> Self {
        Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: 10_000.0,
        }
    }
}
