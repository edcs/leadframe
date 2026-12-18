// Ported from KiCad: none (Leadframe's picture of a board, for agents and the render check)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pictures of a board drawn offscreen and read back as RGBA.
//!
//! One renderer serves the whole process: it is made the first time a picture is wanted and
//! kept. Pictures take turns on it, as it holds one frame buffer. Only a working renderer is
//! kept; a failed draw or readback drops it, so the next picture builds a new one, and a failure
//! to find an adapter is remembered for a minute rather than retried on every call.

use std::collections::BTreeMap;
use std::sync::Mutex;
#[cfg(feature = "fault-injection")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use lf_board::{Board, Flashing, ItemId, PcbLayerId};
use lf_geom::{IU_PER_MM, mm_to_iu};

use crate::{
    Camera, ColorTheme, Emphasis, LayerMask, Overlay, Ratsnest, RenderError, RenderLayer, Renderer,
    Scene, SceneOptions, ViewOptions,
};

/// The margin added around the items a view focuses on, on each side, in millimetres, before
/// the fit's own margin of a twentieth.
pub const FOCUS_MARGIN_MM: f64 = 1.0;

/// How long a failure to find an adapter is remembered before trying again.
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// What a picture shows. Left at its default, it fits the board.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    /// The centre, in page millimetres; when left out, the middle of what is fitted.
    pub center_mm: Option<(f64, f64)>,
    /// The width across, in millimetres; when left out, what is fitted.
    pub width_mm: Option<f64>,
    /// The items to fit, with [`FOCUS_MARGIN_MM`] round them; when empty, the board: its
    /// Edge.Cuts, or everything drawn when it has none.
    pub focus: Vec<ItemId>,
    /// The picture's height over its width; when left out, the fitted box's.
    pub aspect: Option<f64>,
}

/// How a picture is drawn.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub view: ViewOptions,
    pub emphasis: Emphasis,
    /// Shapes drawn over the board, in board units.
    pub overlay: Overlay,
    /// The ratsnest's lines, drawn as `view.ratsnest` asks: by default not at all.
    pub ratsnest: Ratsnest,
    /// The project's text variables, which `${NAME}` in a text resolves against.
    pub text_variables: BTreeMap<String, String>,
    /// The colours; KiCad's default theme when left at its default.
    pub theme: ColorTheme,
    /// Draw as KiCad's plotter does where it differs from the view: pad mask margins and text
    /// placement ([`SceneOptions::as_plotted`]). Only the render check against plots sets it.
    pub as_plotted: bool,
    /// The copper layers of the pads and vias whose copper depends on what connects to them
    /// ([`SceneOptions::flashing`]).
    pub flashing: Flashing,
}

/// The scene [`render`] draws `board` with for `opts`: [`render_scene`] takes one built so.
pub fn scene(board: &Board, opts: &Options) -> Scene {
    Scene::build_with_options(
        board,
        &opts.text_variables,
        SceneOptions {
            as_plotted: opts.as_plotted,
            flashing: opts.flashing.clone(),
            ..SceneOptions::default()
        },
    )
}

/// A picture: its RGBA pixels, row by row from the top, and the view it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// The centre, in page millimetres.
    pub center_mm: [f64; 2],
    /// The width and height across, in millimetres.
    pub width_mm: f64,
    pub height_mm: f64,
}

impl RgbaImage {
    /// The pixel column and row a page point (in board units) falls in, which may be off the
    /// picture.
    pub fn pixel_of(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let mm_per_px = self.width_mm / f64::from(self.width);
        let left = self.center_mm[0] - self.width_mm / 2.0;
        let top = self.center_mm[1] - f64::from(self.height) * mm_per_px / 2.0;
        (
            (x / IU_PER_MM - left) / mm_per_px,
            (y / IU_PER_MM - top) / mm_per_px,
        )
    }
}

/// Why a picture couldn't be drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OffscreenError {
    /// There is no graphics adapter, not even a software one.
    NoAdapter(String),
    /// The items the view focuses on draw nothing, so there is nothing to fit.
    NothingToFit,
    /// Drawing or reading the picture back failed; the next picture starts a new renderer.
    Draw(String),
}

impl std::fmt::Display for OffscreenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OffscreenError::NoAdapter(why) => write!(f, "no graphics adapter: {why}"),
            OffscreenError::NothingToFit => write!(f, "the items to fit draw nothing"),
            OffscreenError::Draw(why) => write!(f, "drawing the board failed: {why}"),
        }
    }
}

impl std::error::Error for OffscreenError {}

/// The shared renderer, and why the last attempt to make one failed, and when.
struct Slot {
    renderer: Option<Renderer>,
    failed: Option<(Instant, String)>,
}

static RENDERER: Mutex<Slot> = Mutex::new(Slot {
    renderer: None,
    failed: None,
});

/// For tests: how many renderers have been built.
static BUILDS: AtomicUsize = AtomicUsize::new(0);
/// For tests: make the next draw fail.
#[cfg(feature = "fault-injection")]
static FAIL_NEXT: AtomicBool = AtomicBool::new(false);
/// For tests: make the next draw panic, with the renderer's lock held.
#[cfg(feature = "fault-injection")]
static PANIC_NEXT: AtomicBool = AtomicBool::new(false);

/// For tests: the number of renderers built so far.
#[doc(hidden)]
pub fn renderer_builds() -> usize {
    BUILDS.load(Ordering::SeqCst)
}

/// For tests: the next picture's draw fails, as a lost device would make it.
#[doc(hidden)]
#[cfg(feature = "fault-injection")]
pub fn fail_next_render() {
    FAIL_NEXT.store(true, Ordering::SeqCst);
}

/// For tests: the next picture panics mid-draw, as a bug in the drawing code would.
#[doc(hidden)]
#[cfg(feature = "fault-injection")]
pub fn panic_next_render() {
    PANIC_NEXT.store(true, Ordering::SeqCst);
}

/// Draws the board as `view` shows it, the layers `layers` shows, `px` pixels along the
/// picture's longer side. Blocks until the picture is read back.
pub fn render(
    board: &Board,
    view: &View,
    layers: &LayerMask,
    px: u32,
    opts: &Options,
) -> Result<RgbaImage, OffscreenError> {
    let mut scene = scene(board, opts);
    render_scene(board, &mut scene, view, layers, px, opts)
}

/// [`render`] with a scene already built from `board` by [`scene`], so many
/// pictures of one board tessellate it once. The scene's pad numbers and net names are drawn
/// again for this picture's view.
pub fn render_scene(
    board: &Board,
    scene: &mut Scene,
    view: &View,
    layers: &LayerMask,
    px: u32,
    opts: &Options,
) -> Result<RgbaImage, OffscreenError> {
    let bounds = if view.focus.is_empty() {
        fit_bounds(scene)
    } else {
        let margin = FOCUS_MARGIN_MM * IU_PER_MM;
        let [x0, y0, x1, y1] = scene
            .items_bounds(&view.focus)
            .ok_or(OffscreenError::NothingToFit)?;
        Some([x0 - margin, y0 - margin, x1 + margin, y1 + margin])
    };
    let aspect = view.aspect.unwrap_or_else(|| {
        bounds
            .map(|[x0, y0, x1, y1]| (y1 - y0).max(1.0) / (x1 - x0).max(1.0))
            .unwrap_or(1.0)
    });
    let (width, height) = picture_size(aspect, px);
    let (camera, center_mm, width_mm) =
        camera_for(view.center_mm, view.width_mm, bounds, (width, height));
    let height_mm = f64::from(height) * camera.iu_per_px / 1e6;
    // Pad numbers and net names for this one view, as the picture's scale shows them.
    let size = (f64::from(width), f64::from(height));
    scene.lay_out_now(board, camera.viewport(size), camera.view_scale());

    let mut slot = RENDERER.lock().unwrap_or_else(|poisoned| {
        // A draw panicked with the lock held, so the renderer may be half way through a frame
        // or have a lost device. Don't trust it: the next step builds a new one.
        let mut slot = poisoned.into_inner();
        slot.renderer = None;
        RENDERER.clear_poison();
        slot
    });
    if slot.renderer.is_none() {
        if let Some((when, why)) = &slot.failed
            && when.elapsed() < RETRY_AFTER
        {
            return Err(OffscreenError::NoAdapter(why.clone()));
        }
        match pollster::block_on(Renderer::new_offscreen((width, height))) {
            Ok(renderer) => {
                BUILDS.fetch_add(1, Ordering::SeqCst);
                slot.renderer = Some(renderer);
                slot.failed = None;
            }
            Err(e) => {
                let why = match e {
                    RenderError::NoAdapter(w)
                    | RenderError::Device(w)
                    | RenderError::Surface(w) => w,
                };
                slot.failed = Some((Instant::now(), why.clone()));
                return Err(OffscreenError::NoAdapter(why));
            }
        }
    }
    let renderer = slot.renderer.as_mut().expect("a renderer was just made");
    renderer.resize((width, height));
    renderer.set_overlay(opts.overlay.clone());
    renderer.set_ratsnest(opts.ratsnest.clone());
    if renderer.theme != opts.theme {
        renderer.theme = opts.theme.clone();
    }
    #[cfg(feature = "fault-injection")]
    if PANIC_NEXT.swap(false, Ordering::SeqCst) {
        panic!("a panic was injected");
    }
    #[cfg(feature = "fault-injection")]
    let injected = FAIL_NEXT.swap(false, Ordering::SeqCst);
    #[cfg(not(feature = "fault-injection"))]
    let injected = false;
    let drawn = if injected {
        Err("a fault was injected".to_string())
    } else {
        renderer
            .draw(scene, &camera, layers, &opts.view, &opts.emphasis)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                renderer
                    .read_pixels()
                    .ok_or_else(|| "the picture couldn't be read back from the GPU".to_string())
            })
    };
    let pixels = match drawn {
        Ok(pixels) => pixels,
        Err(why) => {
            // The device may be lost or hung: the next picture starts a new renderer.
            slot.renderer = None;
            return Err(OffscreenError::Draw(why));
        }
    };
    drop(slot);
    Ok(RgbaImage {
        width,
        height,
        pixels,
        center_mm,
        width_mm,
        height_mm,
    })
}

/// A theme for telling what a layer covers: a black background, and every layer white at full
/// opacity, so a pixel is covered as far as it is bright.
pub fn coverage_theme() -> ColorTheme {
    let mut theme = ColorTheme::kicad_default();
    theme.background = crate::Color::from_css_rgba(0, 0, 0, 1.0);
    for layer in (0..PcbLayerId::COUNT).map(PcbLayerId) {
        theme.set_layer(layer, crate::Color::WHITE);
    }
    theme.opacity = crate::Opacity {
        tracks: 1.0,
        vias: 1.0,
        pads: 1.0,
        zones: 1.0,
        shapes: 1.0,
        images: 1.0,
    };
    theme
}

/// The picture's size: `px` along the longer side of the view's shape (`aspect` is height
/// over width), the other side following it but at least a quarter of `px`.
pub fn picture_size(aspect: f64, px: u32) -> (u32, u32) {
    let short = |ratio: f64| ((f64::from(px) * ratio).round() as u32).clamp(px.div_ceil(4), px);
    if aspect <= 1.0 {
        (px, short(aspect))
    } else {
        (short(1.0 / aspect), px)
    }
}

/// The box a default view fits, in board units: Edge.Cuts, or everything drawn.
fn fit_bounds(scene: &Scene) -> Option<[f64; 4]> {
    let edge = scene
        .mesh(RenderLayer::Board(PcbLayerId::EDGE_CUTS))
        .and_then(|m| m.bounds());
    edge.or_else(|| {
        // Every layer drawn, the text placed on layers of its own included.
        scene
            .mesh_layers()
            .filter(|l| !l.is_netname())
            .filter_map(|l| scene.mesh(l).and_then(|m| m.bounds()))
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
    })
}

/// The camera, the centre in millimetres and the width in millimetres, for a view at
/// `center` (page millimetres) `width_mm` across, each fitting `bounds` when left out.
fn camera_for(
    center: Option<(f64, f64)>,
    width_mm: Option<f64>,
    bounds: Option<[f64; 4]>,
    size: (u32, u32),
) -> (Camera, [f64; 2], f64) {
    let viewport = (f64::from(size.0), f64::from(size.1));
    let fitted = match bounds {
        Some(b) => Camera::fit(b, viewport),
        None => Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: f64::from(mm_to_iu(100.0)) / viewport.0,
            mirrored: false,
        },
    };
    let center_iu = center.map_or(fitted.center_iu, |(x, y)| {
        (f64::from(mm_to_iu(x)), f64::from(mm_to_iu(y)))
    });
    let iu_per_px = width_mm.map_or(fitted.iu_per_px, |w| w * 1e6 / viewport.0);
    // Seen from the back, the renderer mirrors it (`ViewOptions::camera`).
    let camera = Camera {
        center_iu,
        iu_per_px,
        mirrored: false,
    };
    (
        camera,
        [center_iu.0 / 1e6, center_iu.1 / 1e6],
        viewport.0 * iu_per_px / 1e6,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn px_is_the_longer_side() {
        assert_eq!(picture_size(0.5, 1000), (1000, 500));
        assert_eq!(picture_size(2.0, 1000), (500, 1000));
        assert_eq!(picture_size(1.0, 1000), (1000, 1000));
        assert_eq!(picture_size(0.01, 1000), (1000, 250));
        assert_eq!(picture_size(100.0, 1000), (250, 1000));
        assert_eq!(picture_size(0.5, 1), (1, 1));
    }

    #[test]
    fn a_page_point_maps_to_its_pixel() {
        let image = RgbaImage {
            width: 200,
            height: 100,
            pixels: Vec::new(),
            center_mm: [10.0, 5.0],
            width_mm: 20.0,
            height_mm: 10.0,
        };
        assert_eq!(image.pixel_of((0.0, 0.0)), (0.0, 0.0));
        assert_eq!(image.pixel_of((20e6, 10e6)), (200.0, 100.0));
        assert_eq!(image.pixel_of((10e6, 5e6)), (100.0, 50.0));
    }
}
