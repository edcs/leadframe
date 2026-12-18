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

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use lf_api::{
    ApiError, Command, Frame, Highlight, MAX_OVERLAY_SHAPES, OverlayColor, OverlayShape, PointMm,
    RenderedPng, ResolvedFrame,
};
use lf_board::{Board, Flashing, ItemId, LayerSet, PcbLayerId};
use lf_geom::IU_PER_MM;
use lf_render::offscreen::{self, OffscreenError};
use lf_render::{
    Color, Emphasis, LayerMask, Overlay, OverlayGeometry, Ratsnest, RatsnestMode, ViewOptions,
    ZoneDisplay,
};

pub use lf_render::offscreen::renderer_builds;
#[cfg(feature = "fault-injection")]
pub use lf_render::offscreen::{fail_next_render, panic_next_render};

/// The widest picture, in pixels.
pub const MAX_PX: u32 = 4096;
/// The width when `px` is left out.
pub const DEFAULT_PX: u32 = 1024;

/// What a render needs from the board, taken on the session thread.
pub struct RenderInput {
    pub board: Board,
    pub text_variables: BTreeMap<String, String>,
    /// The connectivity engine's copper layers of the pads and vias.
    pub flashing: Flashing,
    /// The ratsnest's lines, from the engine, when the request asks for them; else none.
    pub ratsnest: Ratsnest,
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
    pub high_contrast: Option<lf_api::HighContrast>,
    pub from_back: Option<bool>,
    pub zone_display: Option<lf_api::ZoneDisplay>,
    pub net_names: Option<bool>,
    pub overlay: Option<Vec<OverlayShape>>,
    pub ratsnest: Option<bool>,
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
            ratsnest,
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
            ratsnest,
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
/// The most label characters an overlay's shapes hold between them.
pub const MAX_OVERLAY_LABEL_CHARS: usize = 20_000;
/// The widest view, in millimetres.
pub const MAX_WIDTH_MM: f64 = 2000.0;
/// How far from the origin `center` may be, in millimetres, on each axis.
pub const MAX_CENTER_MM: f64 = 2000.0;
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
    let mut label_chars = 0usize;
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
        if let Some(label) = shape.label() {
            let chars = label.chars().count();
            if chars > MAX_LABEL_CHARS {
                return Err(fail(format!(
                    "a label holds at most {MAX_LABEL_CHARS} characters"
                )));
            }
            label_chars += chars;
        }
    }
    if label_chars > MAX_OVERLAY_LABEL_CHARS {
        return Err(ApiError::invalid(format!(
            "an overlay's labels hold at most {MAX_OVERLAY_LABEL_CHARS} characters between them, not {label_chars}"
        )));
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
        high_contrast: high_contrast(request.high_contrast),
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
        ratsnest: if request.ratsnest == Some(true) {
            RatsnestMode::All
        } else {
            RatsnestMode::None
        },
        ratsnest_curved: false,
    };
    let emphasis = emphasis(board, request.highlight.as_ref())?;
    let overlay = board_overlay(request.overlay.as_deref().unwrap_or_default(), &frame)?;
    let focus = request
        .focus
        .iter()
        .flatten()
        .map(|id| lf_api::resolve(board, id))
        .collect::<Result<Vec<ItemId>, ApiError>>()?;

    let view = offscreen::View {
        center_mm: center,
        width_mm: request.width_mm,
        focus,
        aspect: None,
    };
    let opts = offscreen::Options {
        view: opts,
        emphasis,
        overlay,
        text_variables: input.text_variables,
        flashing: input.flashing,
        ratsnest: input.ratsnest,
        ..offscreen::Options::default()
    };
    let px = request.px.unwrap_or(DEFAULT_PX);
    let image = offscreen::render(board, &view, &mask, px, &opts).map_err(|e| match e {
        OffscreenError::NoAdapter(why) => no_adapter(&why),
        OffscreenError::NothingToFit => {
            ApiError::invalid("the items focus names draw nothing, so there is nothing to fit")
        }
        OffscreenError::Draw(why) => ApiError::internal(format!("drawing the board failed: {why}")),
    })?;
    let (width, height) = (image.width, image.height);
    let (center, width_mm, height_mm) = (image.center_mm, image.width_mm, image.height_mm);

    let png = encode(&image.pixels, width, height)?;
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

/// The mode a request asks for; `normal` when it gives none.
fn high_contrast(mode: Option<lf_api::HighContrast>) -> lf_render::HighContrast {
    match mode {
        None | Some(lf_api::HighContrast::Normal) => lf_render::HighContrast::Normal,
        Some(lf_api::HighContrast::Dimmed) => lf_render::HighContrast::Dimmed,
        Some(lf_api::HighContrast::Hidden) => lf_render::HighContrast::Hidden,
    }
}
