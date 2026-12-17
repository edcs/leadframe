// Ported from KiCad: none (Leadframe's browser bindings)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! WebAssembly bindings: a board replica plus the renderer, for the browser.
//!
//! [`Viewer`] holds the board the server sent, keeps it current from change sets, draws it
//! on a canvas, and answers the questions a viewer asks (what is under the cursor, what are
//! the footprints). Lengths are millimetres and angles degrees; pixels are canvas pixels
//! from the top-left corner.

pub mod replica;

use lf_render::Renderer;
use replica::Replica;
use serde::Serialize;
use wasm_bindgen::prelude::*;

/// Makes a panic show its message in the browser's console, where it would otherwise be a bare
/// `unreachable`.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// The browser's board replica and the view onto it.
#[wasm_bindgen]
pub struct Viewer {
    replica: Replica,
    /// `None` for a viewer made with [`Viewer::headless`].
    renderer: Option<Renderer>,
}

#[wasm_bindgen]
impl Viewer {
    /// A viewer with no canvas, `width` by `height` pixels. Everything but `render` works;
    /// `render` does nothing.
    pub fn headless(width: f64, height: f64) -> Viewer {
        Viewer {
            replica: Replica::new((width, height)),
            renderer: None,
        }
    }

    /// A viewer that draws on `canvas`, as large as the canvas is now. It uses WebGL2, or
    /// WebGPU when `webgpu` is true and the browser has it. WebGPU is opt-in until it has been
    /// checked on real desktop GPUs.
    #[cfg(target_arch = "wasm32")]
    pub async fn create(
        canvas: web_sys::HtmlCanvasElement,
        webgpu: Option<bool>,
    ) -> Result<Viewer, JsValue> {
        let size = (canvas.width().max(1), canvas.height().max(1));
        let renderer = Renderer::new(
            wgpu::SurfaceTarget::Canvas(canvas),
            size,
            webgpu.unwrap_or(false),
        )
        .await
        .map_err(|e| JsValue::from_str(&format!("can't start the renderer: {e}")))?;
        Ok(Viewer {
            replica: Replica::new((f64::from(size.0), f64::from(size.1))),
            renderer: Some(renderer),
        })
    }

    /// Replaces the board with the server's snapshot: its `.kicad_pcb` text, its revision,
    /// its `text_variables` as a JSON object of strings (`"{}"` when it has none) and its
    /// `net_settings` as the `.kicad_pro` object (`"{}"` when it has none). The first snapshot
    /// fits the view to the board.
    pub fn load_snapshot(
        &mut self,
        text: &str,
        revision: f64,
        text_variables_json: &str,
        net_settings_json: &str,
    ) -> Result<(), JsValue> {
        let revision = revision_of(revision)?;
        self.replica
            .load_snapshot(text, revision, text_variables_json, net_settings_json)
            .map_err(js_error)
    }

    /// Sets the project's text variables (a JSON object of strings) without a new snapshot.
    pub fn set_text_variables(&mut self, json: &str) -> Result<(), JsValue> {
        self.replica.set_text_variables(json).map_err(js_error)
    }

    /// The revision of the board the viewer holds.
    pub fn revision(&self) -> f64 {
        self.replica.revision() as f64
    }

    /// Applies the server's `change_set` (`{revision, origin, items}`, as JSON text) and
    /// gives whether it was applied. A set whose revision is not above the viewer's is
    /// ignored and gives `false`. Throws on malformed input.
    pub fn apply_change_set(&mut self, json: &str) -> Result<bool, JsValue> {
        self.replica.apply_change_set(json).map_err(js_error)
    }

    /// Whether a change set failed to apply, so the viewer no longer matches the server. It
    /// refuses change sets (they throw) until `load_snapshot` succeeds: ask the server for a
    /// new snapshot when this is true.
    pub fn is_stale(&self) -> bool {
        self.replica.is_stale()
    }

    /// Shows or hides a layer by name. Throws for a layer the board doesn't have.
    pub fn set_layer_visible(&mut self, name: &str, visible: bool) -> Result<(), JsValue> {
        self.replica
            .set_layer_visible(name, visible)
            .map_err(js_error)
    }

    /// `[{name, color: "#rrggbb", visible}]`: the board's layers, copper first.
    pub fn layers(&self) -> Result<JsValue, JsValue> {
        to_js(&self.replica.layers())
    }

    /// `[{id, reference, value, x, y, angle, layer, pad_count}]`: every footprint, `x` and
    /// `y` in mm and `angle` in degrees.
    pub fn footprints(&self) -> Result<JsValue, JsValue> {
        to_js(&self.replica.footprints())
    }

    /// Moves the view by this many pixels, as a drag does.
    pub fn pan(&mut self, dx_px: f64, dy_px: f64) -> Result<(), JsValue> {
        self.replica.pan(dx_px, dy_px).map_err(js_error)
    }

    /// Zooms in by `factor` (below 1 zooms out), keeping the board point under the pixel.
    pub fn zoom_at(&mut self, px_x: f64, px_y: f64, factor: f64) -> Result<(), JsValue> {
        self.replica.zoom_at(px_x, px_y, factor).map_err(js_error)
    }

    /// Fits the whole board into the viewport.
    pub fn fit(&mut self) {
        self.replica.fit();
    }

    /// Tells the viewer the canvas is now this many pixels across.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.replica.resize((f64::from(width), f64::from(height)));
        if let Some(renderer) = &mut self.renderer {
            renderer.resize((width.max(1), height.max(1)));
        }
    }

    /// The ID of the footprint under the pixel, or `undefined`.
    pub fn pick(&self, px_x: f64, px_y: f64) -> Option<String> {
        self.replica.pick(px_x, px_y)
    }

    /// `[px_x, px_y]`: where a board point, in mm, is on the canvas now.
    pub fn to_screen(&self, x_mm: f64, y_mm: f64) -> Result<Vec<f64>, JsValue> {
        self.replica
            .to_screen(x_mm, y_mm)
            .map(|p| p.to_vec())
            .map_err(js_error)
    }

    /// Draws the footprint at this anchor position (mm) without changing the board or its
    /// revision. A change set for the footprint ends the preview.
    pub fn preview_move(&mut self, id: &str, x_mm: f64, y_mm: f64) -> Result<(), JsValue> {
        self.replica.preview_move(id, x_mm, y_mm).map_err(js_error)
    }

    /// Puts previewed footprints back where the board has them.
    pub fn end_preview(&mut self) {
        self.replica.end_preview();
    }

    /// Draws a frame.
    pub fn render(&mut self) -> Result<(), JsValue> {
        let Some(renderer) = &mut self.renderer else {
            return Ok(());
        };
        renderer
            .draw(
                self.replica.scene(),
                self.replica.camera(),
                self.replica.mask(),
                &lf_render::ViewOptions::default(),
                &lf_render::Emphasis::default(),
            )
            .map_err(|e| JsValue::from_str(&format!("can't draw: {e}")))
    }
}

fn js_error(message: String) -> JsValue {
    JsValue::from_str(&message)
}

/// A revision from JavaScript's number: a whole, non-negative one.
fn revision_of(revision: f64) -> Result<u64, JsValue> {
    if revision.is_finite() && revision >= 0.0 && revision.fract() == 0.0 {
        Ok(revision as u64)
    } else {
        Err(JsValue::from_str("the revision must be a whole number"))
    }
}

fn to_js<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    let text = serde_json::to_string(value).map_err(|e| JsValue::from_str(&e.to_string()))?;
    js_sys::JSON::parse(&text)
}
