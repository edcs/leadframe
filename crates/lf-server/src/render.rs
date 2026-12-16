// Ported from KiCad: none (Leadframe's picture of a board for agents)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `render_png`: the board drawn offscreen and sent as a PNG.
//!
//! The session thread only hands over what a picture needs (a copy of the board, the
//! project's text variables and its revision) and goes back to its commands. The drawing runs
//! in `spawn_blocking`, on one renderer for the whole process that is made the first time it is
//! wanted and kept. Renders take turns on it: it holds one frame buffer.

use std::collections::BTreeMap;
use std::sync::Mutex;
#[cfg(feature = "fault-injection")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use lf_api::{
    ApiError, Command, Frame, Highlight, MAX_OVERLAY_SHAPES, OverlayColor, OverlayShape, PointMm,
    RenderedPng, ResolvedFrame,
};
use lf_board::{Board, ItemId, LayerSet, PcbLayerId};
use lf_geom::{IU_PER_MM, mm_to_iu};
use lf_render::{
    Camera, Color, Emphasis, LayerMask, Overlay, OverlayGeometry, RenderError, RenderLayer,
    Renderer, Scene, ViewOptions, ZoneDisplay,
};

/// The widest picture, in pixels.
pub const MAX_PX: u32 = 4096;
/// The width when `px` is left out.
pub const DEFAULT_PX: u32 = 1024;

/// What a render needs from the board, taken on the session thread.
pub struct RenderInput {
    pub board: Board,
    pub text_variables: BTreeMap<String, String>,
    pub revision: u64,
}

/// What the caller asked for, as `render_png` carries it. `center` and the overlay are in
/// `frame`, the page when it is `None`.
#[derive(Debug, Clone, Default)]
pub struct RenderRequest {
    pub center: Option<(f64, f64)>,
    pub width_mm: Option<f64>,
    pub layers: Option<Vec<String>>,
    pub px: Option<u32>,
    pub focus: Option<Vec<String>>,
    pub highlight: Option<Highlight>,
    pub active_layer: Option<String>,
    pub high_contrast: Option<bool>,
    pub from_back: Option<bool>,
    pub zone_display: Option<lf_api::ZoneDisplay>,
    pub net_names: Option<bool>,
    pub overlay: Option<Vec<OverlayShape>>,
    pub frame: Option<Frame>,
}

impl RenderRequest {
    /// The request a `render_png` command makes, in `frame`; `None` for any other command.
    pub fn from_command(command: Command, frame: Option<Frame>) -> Option<RenderRequest> {
        let Command::RenderPng {
            center,
            width_mm,
            layers,
            px,
            focus,
            highlight,
            active_layer,
            high_contrast,
            from_back,
            zone_display,
            net_names,
            overlay,
        } = command
        else {
            return None;
        };
        Some(RenderRequest {
            center,
            width_mm,
            layers,
            px,
            focus,
            highlight,
            active_layer,
            high_contrast,
            from_back,
            zone_display,
            net_names,
            overlay,
            frame,
        })
    }
}

/// The most items `focus`, or `highlight`'s `ids`, may name.
pub const MAX_IDS: usize = 1000;
/// The most points an overlay's shapes hold between them.
pub const MAX_OVERLAY_POINTS: usize = 100_000;
/// The most characters an overlay label holds.
pub const MAX_LABEL_CHARS: usize = 200;
/// The margin added around the items `focus` names, on each side, in millimetres, before the
/// view's own margin of a twentieth.
const FOCUS_MARGIN_MM: f64 = 1.0;

/// The widest view, in millimetres.
pub const MAX_WIDTH_MM: f64 = 2000.0;
/// How far from the origin `center` may be, in millimetres, on each axis.
pub const MAX_CENTER_MM: f64 = 2000.0;
/// How long a failure to find an adapter is remembered before trying again.
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// The shared renderer. Only a working renderer is kept; a failed draw or readback drops it,
/// so the next render builds a new one.
struct Slot {
    renderer: Option<Renderer>,
    /// Why the last attempt to make one failed, and when.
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

/// For tests: the next render's draw fails, as a lost device would make it.
#[doc(hidden)]
#[cfg(feature = "fault-injection")]
pub fn fail_next_render() {
    FAIL_NEXT.store(true, Ordering::SeqCst);
}

/// For tests: the next render panics mid-draw, as a bug in the drawing code would.
#[doc(hidden)]
#[cfg(feature = "fault-injection")]
pub fn panic_next_render() {
    PANIC_NEXT.store(true, Ordering::SeqCst);
}

/// Checks the arguments that don't need the board.
pub fn check(request: &RenderRequest) -> Result<(), ApiError> {
    if let Some(px) = request.px
        && !(1..=MAX_PX).contains(&px)
    {
        return Err(ApiError::invalid(format!(
            "px must be from 1 to {MAX_PX}, not {px}"
        )));
    }
    if let Some(w) = request.width_mm
        && !(w.is_finite() && w > 0.0 && w <= MAX_WIDTH_MM)
    {
        return Err(ApiError::invalid(format!(
            "width_mm must be above 0 and at most {MAX_WIDTH_MM} millimetres, not {w}"
        )));
    }
    if let Some((x, y)) = request.center
        && !(x.is_finite() && y.is_finite() && x.abs() <= MAX_CENTER_MM && y.abs() <= MAX_CENTER_MM)
    {
        return Err(ApiError::invalid(format!(
            "center must be within {MAX_CENTER_MM} millimetres of the origin on each axis"
        )));
    }
    if let Some(frame) = &request.frame {
        lf_api::dispatch::frame_check(frame)?;
    }
    if let Some(focus) = &request.focus {
        if focus.is_empty() {
            return Err(ApiError::invalid(
                "focus names no items; leave it out to fit the board",
            ));
        }
        if focus.len() > MAX_IDS {
            return Err(ApiError::invalid(format!(
                "focus names at most {MAX_IDS} items, not {}",
                focus.len()
            )));
        }
    }
    if let Some(Highlight::Ids { ids }) = &request.highlight
        && ids.len() > MAX_IDS
    {
        return Err(ApiError::invalid(format!(
            "highlight names at most {MAX_IDS} items, not {}",
            ids.len()
        )));
    }
    if let Some(shapes) = &request.overlay {
        check_overlay(shapes)?;
    }
    Ok(())
}

/// Checks an overlay's shapes for what doesn't need the board.
fn check_overlay(shapes: &[OverlayShape]) -> Result<(), ApiError> {
    if shapes.len() > MAX_OVERLAY_SHAPES {
        return Err(ApiError::invalid(format!(
            "an overlay holds at most {MAX_OVERLAY_SHAPES} shapes; this one has {}",
            shapes.len()
        )));
    }
    let mut points = 0usize;
    for (i, shape) in shapes.iter().enumerate() {
        let fail = |why: String| ApiError::invalid(format!("overlay shape {i}: {why}"));
        match shape {
            OverlayShape::Polyline { points: p, .. } if p.len() < 2 => {
                return Err(fail(format!(
                    "a polyline needs at least 2 points, not {}",
                    p.len()
                )));
            }
            OverlayShape::Polygon { points: p, .. } if p.len() < 3 => {
                return Err(fail(format!(
                    "a polygon needs at least 3 points, not {}",
                    p.len()
                )));
            }
            OverlayShape::Circle { radius, .. } if !(radius.is_finite() && *radius > 0.0) => {
                return Err(fail(format!(
                    "a circle's radius must be a length above 0, not {radius}"
                )));
            }
            OverlayShape::Polyline { points: p, .. } | OverlayShape::Polygon { points: p, .. } => {
                points += p.len();
            }
            OverlayShape::Circle { .. } | OverlayShape::Point { .. } => points += 1,
        }
        if let Some(label) = shape.label()
            && label.chars().count() > MAX_LABEL_CHARS
        {
            return Err(fail(format!(
                "a label holds at most {MAX_LABEL_CHARS} characters"
            )));
        }
    }
    if points > MAX_OVERLAY_POINTS {
        return Err(ApiError::invalid(format!(
            "an overlay's shapes hold at most {MAX_OVERLAY_POINTS} points between them, not {points}"
        )));
    }
    Ok(())
}

/// The colour each overlay colour name draws in.
pub fn overlay_color(color: OverlayColor) -> Color {
    let (r, g, b) = match color {
        OverlayColor::Red => (255, 48, 48),
        OverlayColor::Orange => (255, 150, 0),
        OverlayColor::Yellow => (255, 235, 0),
        OverlayColor::Green => (0, 220, 60),
        OverlayColor::Cyan => (0, 235, 235),
        OverlayColor::Blue => (60, 120, 255),
        OverlayColor::Magenta => (255, 0, 255),
        OverlayColor::White => (255, 255, 255),
    };
    Color::from_css_rgba(r, g, b, 1.0)
}

/// A frame point as a board point, in board units, or why it isn't on the board's range.
fn to_board(frame: &ResolvedFrame, [x, y]: [f64; 2], what: &str) -> Result<(f64, f64), ApiError> {
    let p = frame
        .from_frame(PointMm { x, y })
        .map_err(|e| ApiError::invalid(format!("{what}: ({x}, {y}) mm in the frame: {e}")))?;
    Ok((f64::from(p.x), f64::from(p.y)))
}

/// The overlay in board units: each point taken from the frame to the page.
fn board_overlay(shapes: &[OverlayShape], frame: &ResolvedFrame) -> Result<Overlay, ApiError> {
    let mut overlay = Overlay::default();
    for (i, shape) in shapes.iter().enumerate() {
        let what = format!("overlay shape {i}");
        let points = |p: &[[f64; 2]]| -> Result<Vec<(f64, f64)>, ApiError> {
            p.iter().map(|q| to_board(frame, *q, &what)).collect()
        };
        let geometry = match shape {
            OverlayShape::Polyline { points: p, .. } => OverlayGeometry::Polyline(points(p)?),
            OverlayShape::Polygon { points: p, .. } => OverlayGeometry::Polygon(points(p)?),
            OverlayShape::Circle { center, radius, .. } => OverlayGeometry::Circle {
                center: to_board(frame, *center, &what)?,
                radius: radius * IU_PER_MM,
            },
            OverlayShape::Point { at, .. } => OverlayGeometry::Point(to_board(frame, *at, &what)?),
        };
        overlay.shapes.push(lf_render::OverlayShape {
            geometry,
            color: overlay_color(shape.color()),
            label: shape.label().unwrap_or_default().to_string(),
        });
    }
    Ok(overlay)
}

/// What `highlight` emphasises.
fn emphasis(board: &Board, highlight: Option<&Highlight>) -> Result<Emphasis, ApiError> {
    let mut emphasis = Emphasis::default();
    match highlight {
        None => {}
        Some(Highlight::Ids { ids }) => {
            for id in ids {
                emphasis.selected.insert(lf_api::resolve(board, id)?);
            }
        }
        Some(Highlight::Net { net }) => {
            if net.is_empty() || board.find_net(net).is_none() {
                return Err(ApiError::invalid(format!("no net is called {net:?}")));
            }
            emphasis.highlight_net = Some(net.clone());
        }
    }
    Ok(emphasis)
}

/// A layer by its name or the user's name for it.
fn find_layer(board: &Board, name: &str) -> Result<PcbLayerId, ApiError> {
    board
        .layers
        .iter()
        .find(|(_, def)| def.name == *name || (!def.user_name.is_empty() && def.user_name == *name))
        .map(|(id, _)| id)
        .ok_or_else(|| ApiError::invalid(format!("the board has no layer {name:?}")))
}

/// Draws the board and encodes the picture. Blocks: call it from `spawn_blocking`.
pub fn render(input: RenderInput, request: &RenderRequest) -> Result<RenderedPng, ApiError> {
    check(request)?;
    let board = &input.board;
    let frame = request.frame.unwrap_or_default().resolve(board);
    // `center` and the overlay come in the frame; the drawing works on the page.
    let center = match request.center {
        Some((x, y)) => {
            let (x, y) = to_board(&frame, [x, y], "center")?;
            let (x, y) = (x / IU_PER_MM, y / IU_PER_MM);
            if x.abs() > MAX_CENTER_MM || y.abs() > MAX_CENTER_MM {
                return Err(ApiError::invalid(format!(
                    "center must be within {MAX_CENTER_MM} millimetres of the page's corner on each axis"
                )));
            }
            Some((x, y))
        }
        None => None,
    };
    let (mut mask, names) = layer_mask(board, request.layers.as_deref())?;
    if request.net_names == Some(false) {
        mask.pad_netnames = false;
        mask.via_netnames = false;
        mask.track_netnames = false;
    }
    let opts = ViewOptions {
        high_contrast: request.high_contrast.unwrap_or(false),
        active_layer: request
            .active_layer
            .as_deref()
            .map(|name| find_layer(board, name))
            .transpose()?,
        zone_display: match request.zone_display {
            None | Some(lf_api::ZoneDisplay::Filled) => ZoneDisplay::Filled,
            Some(lf_api::ZoneDisplay::Outline) => ZoneDisplay::Outline,
            Some(lf_api::ZoneDisplay::Hidden) => ZoneDisplay::Hidden,
        },
        from_back: request.from_back.unwrap_or(false),
    };
    let emphasis = emphasis(board, request.highlight.as_ref())?;
    let overlay = board_overlay(request.overlay.as_deref().unwrap_or_default(), &frame)?;
    let focus = request
        .focus
        .iter()
        .flatten()
        .map(|id| lf_api::resolve(board, id))
        .collect::<Result<Vec<ItemId>, ApiError>>()?;

    let mut scene = Scene::build_with_variables(board, &input.text_variables);
    let bounds = if focus.is_empty() {
        fit_bounds(&scene)
    } else {
        let margin = FOCUS_MARGIN_MM * IU_PER_MM;
        let [x0, y0, x1, y1] = scene.items_bounds(&focus).ok_or_else(|| {
            ApiError::invalid("the items focus names draw nothing, so there is nothing to fit")
        })?;
        Some([x0 - margin, y0 - margin, x1 + margin, y1 + margin])
    };
    let aspect = bounds
        .map(|[x0, y0, x1, y1]| (y1 - y0).max(1.0) / (x1 - x0).max(1.0))
        .unwrap_or(1.0);
    let (width, height) = picture_size(aspect, request.px.unwrap_or(DEFAULT_PX));
    let (camera, center, width_mm) = view(center, request.width_mm, bounds, (width, height));
    let height_mm = f64::from(height) * camera.iu_per_px / 1e6;
    // Pad numbers and net names for this one view, as the picture's scale shows them.
    let size = (f64::from(width), f64::from(height));
    scene.set_view(board, camera.viewport(size), camera.view_scale());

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
            return Err(no_adapter(why));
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
                return Err(no_adapter(&why));
            }
        }
    }
    let renderer = slot.renderer.as_mut().expect("a renderer was just made");
    renderer.resize((width, height));
    renderer.set_overlay(overlay);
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
            .draw(&scene, &camera, &mask, &opts, &emphasis)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                renderer
                    .read_pixels()
                    .ok_or_else(|| "the picture couldn't be read back from the GPU".to_string())
            })
    };
    let rgba = match drawn {
        Ok(rgba) => rgba,
        Err(why) => {
            // The device may be lost or hung: the next render starts a new renderer.
            slot.renderer = None;
            return Err(ApiError::internal(format!(
                "drawing the board failed: {why}"
            )));
        }
    };
    drop(slot);

    let png = encode(&rgba, width, height)?;
    // `center` goes back in the frame, which the result echoes when the request gave one.
    let center = match request.frame {
        Some(_) => {
            let c = frame.to_frame_f64(center[0] * IU_PER_MM, center[1] * IU_PER_MM);
            [c.x, c.y]
        }
        None => center,
    };
    Ok(RenderedPng {
        png: STANDARD.encode(png),
        width,
        height,
        center,
        width_mm,
        height_mm,
        layers: names,
        revision: input.revision,
        frame: request.frame,
    })
}

fn no_adapter(why: &str) -> ApiError {
    ApiError::unsupported(format!(
        "no graphics adapter is available on this server, not even a software one: {why}"
    ))
}

/// The picture's size: `px` along the longer side of the board's shape (`aspect` is height
/// over width), the other side following it but at least a quarter of `px`.
fn picture_size(aspect: f64, px: u32) -> (u32, u32) {
    let short = |ratio: f64| ((f64::from(px) * ratio).round() as u32).clamp(px.div_ceil(4), px);
    if aspect <= 1.0 {
        (px, short(aspect))
    } else {
        (short(1.0 / aspect), px)
    }
}

/// The layers to draw and their names: the ones asked for, or those the board shows.
fn layer_mask(
    board: &Board,
    asked: Option<&[String]>,
) -> Result<(LayerMask, Vec<String>), ApiError> {
    let mut ids: Vec<PcbLayerId> = Vec::new();
    match asked {
        Some(names) => {
            for name in names {
                let id = find_layer(board, name)?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        None => ids.extend(
            board
                .layers
                .iter()
                .filter(|(_, d)| d.visible)
                .map(|(id, _)| id),
        ),
    }
    let names = ids
        .iter()
        .map(|id| {
            board
                .layers
                .get(*id)
                .map_or_else(|| id.standard_name(), |d| d.name.clone())
        })
        .collect();
    let mask = LayerMask {
        layers: LayerSet::from_layers(&ids),
        ..LayerMask::all()
    };
    Ok((mask, names))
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
fn view(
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

/// RGB PNG bytes of an RGBA frame (the picture is opaque, so alpha is dropped).
fn encode(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, ApiError> {
    let (pixels, _) = rgba.as_chunks::<4>();
    let rgb: Vec<u8> = pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    let fail = |e: png::EncodingError| ApiError::internal(format!("encoding the PNG failed: {e}"));
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(fail)?;
    writer.write_image_data(&rgb).map_err(fail)?;
    writer.finish().map_err(fail)?;
    Ok(out)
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
}
