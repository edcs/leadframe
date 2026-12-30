// Ported from KiCad: pcbnew/footprint_preview_panel.cpp (FOOTPRINT_PREVIEW_PANEL::DisplayFootprint, renderFootprint and fitToCurrentFootprint) @ 97647cd
// Deliberate differences: no grid is drawn, and every layer shows, where KiCad's preview takes the layer visibility of the frame it was opened from. The picture doesn't pan or zoom.
// SPDX-License-Identifier: GPL-3.0-or-later

//! A lone library footprint drawn fitted to a canvas of its own, as the chooser's preview.

use lf_board::item_box::footprint_box;
use lf_board::{Board, BoardItem, Header, ItemId};
use lf_geom::mm_to_iu;
use lf_pcb_io::{SEXPR_BOARD_FILE_VERSION, read_footprint};
use lf_render::{Camera, Emphasis, LayerMask, RenderError, Renderer, Scene, ViewOptions};

/// `m_DRCEpsilon * 100`, which KiCad grows the box by, in millimetres.
const BOX_MARGIN_MM: f64 = 0.05;

/// The share of the canvas the box takes along its longer side.
const FILL: f64 = 0.7;

/// A footprint ready to draw: its board, its scene and the camera that fits it.
pub struct Picture {
    board: Board,
    scene: Scene,
    camera: Camera,
}

impl Picture {
    /// The footprint of a `.kicad_mod` file's text, for a canvas of `size` pixels.
    pub fn of(sexpr: &str, size: (u32, u32)) -> Result<Picture, String> {
        let board =
            read_footprint(sexpr).map_err(|e| format!("the footprint can't be read: {e}"))?;
        let mut picture = Picture::new(board, size);
        if let Some([x0, y0, x1, y1]) = picture.bounds() {
            let margin = f64::from(mm_to_iu(BOX_MARGIN_MM));
            let (w, h) = (x1 - x0 + 2.0 * margin, y1 - y0 + 2.0 * margin);
            let (vw, vh) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
            picture.camera = Camera {
                center_iu: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
                iu_per_px: (w / vw).max(h / vh) / FILL,
                mirrored: false,
            };
        }
        // Pad numbers as this scale shows them.
        let viewport = picture
            .camera
            .viewport((f64::from(size.0), f64::from(size.1)));
        picture
            .scene
            .lay_out_now(&picture.board, viewport, picture.camera.view_scale());
        Ok(picture)
    }

    /// Nothing but the background.
    pub fn empty(size: (u32, u32)) -> Picture {
        let header = Header {
            version: SEXPR_BOARD_FILE_VERSION,
            generator: "leadframe".into(),
            generator_version: None,
        };
        Picture::new(Board::new(header), size)
    }

    fn new(board: Board, size: (u32, u32)) -> Picture {
        let scene = Scene::build(&board);
        let camera = Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: f64::from(mm_to_iu(10.0)) / f64::from(size.0.max(1)),
            mirrored: false,
        };
        Picture {
            board,
            scene,
            camera,
        }
    }

    /// The box KiCad fits: the footprint without its texts, or with them when it has nothing
    /// else.
    fn bounds(&self) -> Option<[f64; 4]> {
        let (id, fp): (&ItemId, _) = self.board.footprints().next()?;
        let text_only = fp.pads.is_empty()
            && fp.zones.is_empty()
            && fp
                .drawings
                .iter()
                .all(|d| matches!(self.board.item(d), Some(BoardItem::Text(_))));
        if text_only {
            return self.scene.items_bounds(&[*id]);
        }
        let b = footprint_box(&self.board, fp, false, &|_| None)?;
        let (p, s) = (b.origin, b.size);
        let (x, y) = (f64::from(p.x), f64::from(p.y));
        Some([x, y, x + f64::from(s.x), y + f64::from(s.y)])
    }

    /// Draws a frame in the board's colours.
    pub fn draw(&self, renderer: &mut Renderer) -> Result<(), RenderError> {
        renderer.draw(
            &self.scene,
            &self.camera,
            &LayerMask::enabled(&self.board),
            &ViewOptions::default(),
            &Emphasis::default(),
        )
    }
}
