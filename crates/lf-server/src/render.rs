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

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use lf_api::{ApiError, RenderedPng};
use lf_board::{Board, LayerSet, PcbLayerId};
use lf_geom::mm_to_iu;
use lf_render::{Camera, LayerMask, RenderError, RenderLayer, Renderer, Scene};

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

/// What the caller asked for, as `render_png` carries it.
#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub center: Option<(f64, f64)>,
    pub width_mm: Option<f64>,
    pub layers: Option<Vec<String>>,
    pub px: Option<u32>,
}

/// The one renderer, or why there isn't one.
static RENDERER: Mutex<Option<Result<Renderer, String>>> = Mutex::new(None);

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
        && (!w.is_finite() || w <= 0.0)
    {
        return Err(ApiError::invalid(format!(
            "width_mm must be a positive number of millimetres, not {w}"
        )));
    }
    if let Some((x, y)) = request.center
        && !(x.is_finite() && y.is_finite() && x.abs() < 2000.0 && y.abs() < 2000.0)
    {
        return Err(ApiError::invalid(
            "center must be a point on the board, in millimetres",
        ));
    }
    Ok(())
}

/// Draws the board and encodes the picture. Blocks: call it from `spawn_blocking`.
pub fn render(input: RenderInput, request: &RenderRequest) -> Result<RenderedPng, ApiError> {
    check(request)?;
    let board = &input.board;
    let (mask, names) = layer_mask(board, request.layers.as_deref())?;
    let scene = Scene::build_with_variables(board, &input.text_variables);
    let width = request.px.unwrap_or(DEFAULT_PX);
    let bounds = fit_bounds(&scene);
    let aspect = bounds
        .map(|[x0, y0, x1, y1]| (y1 - y0).max(1.0) / (x1 - x0).max(1.0))
        .unwrap_or(1.0);
    let height = ((f64::from(width) * aspect).round() as u32).clamp(width.div_ceil(4), width);
    let (camera, center, width_mm) = view(request, bounds, (width, height));
    let height_mm = f64::from(height) * camera.iu_per_px / 1e6;

    let mut slot = RENDERER.lock().unwrap_or_else(|e| e.into_inner());
    let renderer = slot
        .get_or_insert_with(|| {
            pollster::block_on(Renderer::new_offscreen((width, height))).map_err(|e| match e {
                RenderError::NoAdapter(why)
                | RenderError::Device(why)
                | RenderError::Surface(why) => why,
            })
        })
        .as_mut()
        .map_err(|why| {
            ApiError::unsupported(format!(
                "no graphics adapter is available on this server, not even a software one: {why}"
            ))
        })?;
    renderer.resize((width, height));
    renderer
        .draw(&scene, &camera, &mask)
        .map_err(|e| ApiError::internal(format!("drawing the board failed: {e}")))?;
    let rgba = renderer
        .read_pixels()
        .ok_or_else(|| ApiError::internal("the picture couldn't be read back from the GPU"))?;
    drop(slot);

    let png = encode(&rgba, width, height)?;
    Ok(RenderedPng {
        png: STANDARD.encode(png),
        width,
        height,
        center,
        width_mm,
        height_mm,
        layers: names,
        revision: input.revision,
    })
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
                let id = board
                    .layers
                    .iter()
                    .find(|(_, def)| {
                        def.name == *name || (!def.user_name.is_empty() && def.user_name == *name)
                    })
                    .map(|(id, _)| id)
                    .ok_or_else(|| ApiError::invalid(format!("the board has no layer {name:?}")))?;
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
        scene
            .draw_order()
            .iter()
            .filter_map(|l| scene.mesh(*l).and_then(|m| m.bounds()))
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

/// The camera, the centre in millimetres and the width in millimetres.
fn view(
    request: &RenderRequest,
    bounds: Option<[f64; 4]>,
    size: (u32, u32),
) -> (Camera, [f64; 2], f64) {
    let viewport = (f64::from(size.0), f64::from(size.1));
    let fitted = match bounds {
        Some(b) => Camera::fit(b, viewport),
        None => Camera {
            center_iu: (0.0, 0.0),
            iu_per_px: f64::from(mm_to_iu(100.0)) / viewport.0,
        },
    };
    let center_iu = request.center.map_or(fitted.center_iu, |(x, y)| {
        (f64::from(mm_to_iu(x)), f64::from(mm_to_iu(y)))
    });
    let iu_per_px = request
        .width_mm
        .map_or(fitted.iu_per_px, |w| w * 1e6 / viewport.0);
    let camera = Camera {
        center_iu,
        iu_per_px,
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
