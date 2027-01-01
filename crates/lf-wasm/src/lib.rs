// Ported from KiCad: none (Leadframe's browser bindings)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! WebAssembly bindings: a board replica plus the renderer, for the browser.
//!
//! [`Viewer`] holds the board the server sent, keeps it current from change sets, draws it
//! on a canvas, and answers the questions a viewer asks (what is under the cursor, what are
//! the footprints). Lengths are millimetres and angles degrees; pixels are canvas pixels
//! from the top-left corner.

pub mod drag_origin;
pub mod ghost;
pub mod inspect;
pub mod preview;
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
    /// The replica's generations of the static and dynamic lines the renderer last took.
    ratsnest_drawn: Option<(u64, u64)>,
    /// How long the last frame spent on the drag's lines, in milliseconds.
    lines_ms: f64,
}

#[wasm_bindgen]
impl Viewer {
    /// A viewer with no canvas, `width` by `height` pixels. Everything but `render` works;
    /// `render` does nothing.
    pub fn headless(width: f64, height: f64) -> Viewer {
        Viewer {
            replica: Replica::new((width, height)),
            renderer: None,
            ratsnest_drawn: None,
            lines_ms: 0.0,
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
            ratsnest_drawn: None,
            lines_ms: 0.0,
        })
    }

    /// Replaces the board with the server's snapshot: its `.kicad_pcb` text, its revision,
    /// its `text_variables` as a JSON object of strings (`"{}"` when it has none), its
    /// `net_settings` as the `.kicad_pro` object (`"{}"` when it has none) and its `nets`, the
    /// net names in the server's order, as a JSON array. Empty or left out, as from an older
    /// server, the nets keep the order of the text. `project_classes` says whether the board
    /// reads its nets' classes from `net_settings`; left out, it does unless its own file
    /// holds classes. The first snapshot fits the view to the board. The board's connectivity
    /// is built here, to match the server's.
    pub fn load_snapshot(
        &mut self,
        text: &str,
        revision: f64,
        text_variables_json: &str,
        net_settings_json: &str,
        nets_json: Option<String>,
        project_classes: Option<bool>,
    ) -> Result<(), JsValue> {
        let revision = revision_of(revision)?;
        self.replica
            .load_snapshot_with_classes(
                text,
                revision,
                text_variables_json,
                net_settings_json,
                nets_json.as_deref().unwrap_or(""),
                project_classes,
            )
            .map_err(js_error)
    }

    /// Takes a snapshot's `stale_fills` (a JSON array of zone UUIDs), which `describe`'s
    /// `fill_stale` reads. Each snapshot and change set replaces the list.
    pub fn set_stale_fills(&mut self, ids_json: &str) -> Result<(), JsValue> {
        self.replica
            .set_stale_fills(ids_json)
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Sets the project's text variables (a JSON object of strings) without a new snapshot.
    pub fn set_text_variables(&mut self, json: &str) -> Result<(), JsValue> {
        self.replica.set_text_variables(json).map_err(js_error)
    }

    /// The revision of the board the viewer holds.
    pub fn revision(&self) -> f64 {
        self.replica.revision() as f64
    }

    /// Applies the server's `change_set` (`{revision, origin, items, ...}`, as JSON text, a
    /// change to Board Setup's `setup` included) and gives whether it was applied. A set whose revision is not above the viewer's is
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

    /// `[{name, canonical, color: "#rrggbb", visible}]`: the board's layers, copper first.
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

    /// Fits the view to the box from `(x1, y1)` to `(x2, y2)`, in page mm, with a margin. A box
    /// under 5 mm either way is widened to 5 mm about its middle. Throws for a corner that isn't
    /// a finite point on the board.
    pub fn show_box(&mut self, x1: f64, y1: f64, x2: f64, y2: f64) -> Result<(), JsValue> {
        self.replica.show_box(x1, y1, x2, y2).map_err(js_error)
    }

    /// Hides the ratsnest lines of the nets named in a JSON array, and shows every other
    /// net's; `"[]"` shows them all. A name the board lacks does nothing. The nets' missing
    /// connections still count. Throws for anything but an array of names.
    pub fn set_hidden_nets(&mut self, names_json: &str) -> Result<(), JsValue> {
        let names: std::collections::BTreeSet<String> = serde_json::from_str(names_json)
            .map_err(|e| JsValue::from_str(&format!("the nets must be an array of names: {e}")))?;
        self.replica.set_hidden_nets(names);
        Ok(())
    }

    /// Tells the viewer the canvas is now this many pixels across.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.replica.resize((f64::from(width), f64::from(height)));
        if let Some(renderer) = &mut self.renderer {
            renderer.resize((width.max(1), height.max(1)));
        }
    }

    /// Tells the viewer how many canvas pixels make a CSS pixel (`devicePixelRatio`), so the
    /// hit test reaches 5 CSS pixels from an item whatever the screen.
    pub fn set_pixel_ratio(&mut self, ratio: f64) {
        self.replica.set_pixel_ratio(ratio);
    }

    /// `[px_x, px_y]`: where a board point, in mm, is on the canvas now.
    pub fn to_screen(&self, x_mm: f64, y_mm: f64) -> Result<Vec<f64>, JsValue> {
        self.replica
            .to_screen(x_mm, y_mm)
            .map(|p| p.to_vec())
            .map_err(js_error)
    }

    /// Draws the footprint at this anchor position (mm) without changing the board or its
    /// revision: the board stays put and the footprint is drawn moved over it. A change set
    /// for the footprint ends the preview. Throws for an item that isn't a footprint here, or
    /// a move the board would refuse.
    pub fn preview_move(&mut self, id: &str, x_mm: f64, y_mm: f64) -> Result<(), JsValue> {
        self.replica.preview_move(id, x_mm, y_mm).map_err(js_error)
    }

    /// Draws the items (a JSON array of UUIDs or footprint references) moved by this offset
    /// (mm), as a group drag shows them, without changing the board or its revision. A zero
    /// offset ends the preview; a change set for any of the items ends it too. Throws for an
    /// item the board doesn't have, or a move the board would refuse.
    pub fn preview_items(&mut self, ids_json: &str, dx_mm: f64, dy_mm: f64) -> Result<(), JsValue> {
        self.replica
            .preview_items(ids_json, dx_mm, dy_mm)
            .map_err(js_error)
    }

    /// Draws the items turned and flipped by `turns_json`, then moved by the offset (mm), as a
    /// move shows them after R or F. `turns_json` is the turns and flips in order, such as
    /// `[{"rotate": {"degrees": 90, "about": [10, 20]}}, {"flip": {"about": [10, 20]}}]`: a
    /// turn in degrees counter-clockwise, a flip left to right, each about a point in mm.
    /// Throws as `preview_items` does.
    pub fn preview_turned(
        &mut self,
        ids_json: &str,
        turns_json: &str,
        dx_mm: f64,
        dy_mm: f64,
    ) -> Result<(), JsValue> {
        self.replica
            .preview_turned(ids_json, turns_json, dx_mm, dy_mm)
            .map_err(js_error)
    }

    /// `[x, y]` in mm: the point F flips the items about during a move that has made
    /// `turns_json` so far and picked them up at `(grab_x_mm, grab_y_mm)`, before the move's
    /// offset, as KiCad's Flip chooses it.
    pub fn flip_pivot(
        &self,
        ids_json: &str,
        turns_json: &str,
        grab_x_mm: f64,
        grab_y_mm: f64,
    ) -> Result<Vec<f64>, JsValue> {
        self.replica
            .flip_pivot(ids_json, turns_json, (grab_x_mm, grab_y_mm))
            .map(|p| p.to_vec())
            .map_err(js_error)
    }

    /// `[x, y]` in mm: the anchor of the items (a JSON array of IDs) that a move of them picks
    /// up, KiCad's `BestDragOrigin` for the pointer at a canvas pixel; the point under the pixel
    /// when they have no anchor.
    pub fn drag_origin(&self, ids_json: &str, px_x: f64, px_y: f64) -> Result<Vec<f64>, JsValue> {
        drag_origin::drag_origin(&self.replica, ids_json, px_x, px_y)
            .map(|p| p.to_vec())
            .map_err(js_error)
    }

    /// Whether a move of the items (a JSON array of IDs) is refused because one is locked, is in
    /// a locked group or holds a locked item, as KiCad's move leaves a locked selection alone.
    pub fn holds_locked(&self, ids_json: &str) -> Result<bool, JsValue> {
        drag_origin::holds_locked(&self.replica, ids_json).map_err(js_error)
    }

    /// The items of the footprints among `ids_json` (a JSON array of IDs) that are locked
    /// themselves, as IDs: what Unlock clears along with the footprint.
    pub fn locked_children(&self, ids_json: &str) -> Result<Vec<String>, JsValue> {
        inspect::locked_children(&self.replica, ids_json).map_err(js_error)
    }

    /// The IDs a group or generator holds itself; none for any other item.
    pub fn group_members(&self, id: &str) -> Result<Vec<String>, JsValue> {
        inspect::group_members(&self.replica, id).map_err(js_error)
    }

    /// Reads clipboard or footprint text into a scratch board outside the replica, and draws
    /// its items over the board with their origin at `(0, 0)`: the ghost a paste follows the
    /// pointer with. Gives the ghost's box, `[x_min, y_min, x_max, y_max]` in mm. Throws,
    /// drawing nothing, for text it can't read.
    pub fn show_ghost(&mut self, text: &str) -> Result<JsValue, JsValue> {
        let bounds = self.replica.show_ghost(text).map_err(js_error)?;
        to_js(&bounds)
    }

    /// Puts the ghost's origin at `(x, y)` mm, its items turned `angle` degrees
    /// counter-clockwise about it and then, with `flip_left_right`, flipped left to right.
    pub fn move_ghost(
        &mut self,
        x: f64,
        y: f64,
        angle: f64,
        flip_left_right: bool,
    ) -> Result<(), JsValue> {
        self.replica
            .move_ghost(x, y, angle, flip_left_right)
            .map_err(js_error)
    }

    /// As `show_ghost`, for a library footprint's file text: drawn as `place_footprint` would
    /// put it, on the front at angle 0 with its anchor at `(0, 0)`.
    pub fn show_footprint_ghost(&mut self, sexpr: &str) -> Result<JsValue, JsValue> {
        let bounds = self.replica.show_footprint_ghost(sexpr).map_err(js_error)?;
        to_js(&bounds)
    }

    /// `[x, y]` in mm: the middle of the ghost as it is placed, which KiCad's Flip turns
    /// several items about; empty when it flips about the point they are held by.
    pub fn ghost_flip_pivot(&self) -> Result<Vec<f64>, JsValue> {
        let pivot = self.replica.ghost_flip_pivot().map_err(js_error)?;
        Ok(pivot.map_or_else(Vec::new, |p| p.to_vec()))
    }

    /// Removes the ghost.
    pub fn end_ghost(&mut self) {
        self.replica.end_ghost();
    }

    /// Ends the preview: the board is drawn as it is.
    pub fn end_preview(&mut self) {
        self.replica.end_preview();
    }

    /// `[{id, kind, label}]`: the items under a canvas pixel, those on the active layer first,
    /// as the viewer is showing the board now (layers, active layer, side). `label` is a
    /// footprint's reference, a pad as `REF.PAD`, a text's string, or an item's net or kind.
    /// `tolerance_px`, in CSS pixels, replaces KiCad's 5 pixel reach when given (0 for none).
    pub fn hits(
        &self,
        px_x: f64,
        px_y: f64,
        tolerance_px: Option<f64>,
    ) -> Result<JsValue, JsValue> {
        inspect::hits(&self.replica, px_x, px_y, tolerance_px)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// `{items, more}`: what a click at a canvas pixel selects, narrowed as KiCad's selection
    /// tool narrows the hits. One item is selected outright; several are a choice to offer the
    /// user, as KiCad's menu does. `more` lists the items the narrowing set aside. Entries are
    /// `{id, kind, label}`, as `hits` gives them; a group's also has `from`, the item under the
    /// click it was promoted from.
    pub fn selection_candidates(&self, px_x: f64, px_y: f64) -> Result<JsValue, JsValue> {
        inspect::selection_candidates(&self.replica, px_x, px_y)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// `selection_candidates` for what M takes with nothing selected, as KiCad's Move picks
    /// what is under the pointer: pads stand for their footprints and locked items are left
    /// out before the narrowing.
    pub fn move_candidates(&self, px_x: f64, px_y: f64) -> Result<JsValue, JsValue> {
        inspect::move_candidates(&self.replica, px_x, px_y)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// The ids of the items a box selection takes, as a JSON array, the box between two
    /// corners in page mm: KiCad's window selection, or with `crossing` its crossing one.
    /// Items on hidden layers are left; a group stands for its members and a footprint for
    /// its pads and texts. Throws for a corner that isn't finite.
    pub fn items_in_box(
        &self,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        crossing: bool,
    ) -> Result<JsValue, JsValue> {
        inspect::items_in_box(&self.replica, x1, y1, x2, y2, crossing)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// What the server's `get_item` carries for an item (a UUID, or a footprint's reference):
    /// `{id, kind, owner, net, net_classes, properties, geometry, approximate}`, a footprint's
    /// `models`, with
    /// coordinates in the frame (`""` for the page frame, else the interface's frame JSON
    /// `{"origin": "page" | "aux" | "grid" | [x, y], "y_up": false}`). Throws for an unknown
    /// item or an invalid frame.
    pub fn describe(&self, id: &str, frame_json: &str) -> Result<JsValue, JsValue> {
        inspect::describe(&self.replica, id, frame_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// The `PropertyList` the server's `describe_properties` gives for an item: each
    /// property's type, choices, and whether it shows and can be written. Throws for an unknown
    /// item or an invalid frame.
    pub fn describe_properties(&self, id: &str, frame_json: &str) -> Result<JsValue, JsValue> {
        inspect::describe_properties(&self.replica, id, frame_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// A pad's copper shapes as a `PadStack` (JSON) would give them: `{position, layers:
    /// [{layer, polygons}]}` in mm on the page. Throws for a padstack that can't be read.
    pub fn preview_pad(&self, id: &str, stack_json: &str) -> Result<JsValue, JsValue> {
        inspect::preview_pad(&self.replica, id, stack_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// The server's `find_items`: `query_json` is its filters (`kinds`, `layers`, `nets`,
    /// `footprint`, `text`, `area`, `limit`); the result is `{revision, frame, items,
    /// truncated}`. Throws for a query that can't run.
    pub fn find(&self, query_json: &str, frame_json: &str) -> Result<JsValue, JsValue> {
        inspect::find(&self.replica, query_json, frame_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// The server's `list_nets`: `{nets: [{name, classes, pads, tracks, vias, unconnected}]}`,
    /// with the missing connections the replica's connectivity counts, or with a `filter` that
    /// one net, with its `pad_refs`. Throws for a net the board doesn't have.
    pub fn nets(&self, filter: Option<String>) -> Result<JsValue, JsValue> {
        inspect::nets(&self.replica, filter.as_deref())
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// The server's `list_nets` with `name_contains`: the nets whose names contain the text,
    /// ignoring case, as `{nets: [...]}`; an empty list when none does.
    pub fn nets_matching(&self, contains: &str) -> Result<JsValue, JsValue> {
        inspect::nets_matching(&self.replica, contains)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// The names of the nets a net class pattern matches, sorted, as a JSON array.
    pub fn nets_matching_pattern(&self, pattern: &str) -> Result<JsValue, JsValue> {
        to_js(&inspect::nets_matching_pattern(&self.replica, pattern))
    }

    /// `{fields, sheets}`: the names of the footprints' fields and of their sheets, each sorted.
    pub fn component_class_choices(&self) -> Result<JsValue, JsValue> {
        to_js(&inspect::component_class_choices(&self.replica))
    }

    /// The server's `list_unconnected` entries, all of them, in page millimetres: `[{net, from,
    /// to, length_mm}]`, each end `{id, kind, ref, position_mm, layers}`, for the board or for
    /// the net `net`, from the replica's connectivity. Throws for a net the board doesn't have.
    pub fn unconnected(&self, net: Option<String>) -> Result<JsValue, JsValue> {
        inspect::unconnected(&self.replica, net.as_deref())
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// `{total, nets}`: the board's count of missing connections, and by name the count of
    /// each net whose missing connections changed since the last call or the last snapshot (0
    /// for a net with none left). Each change is given once. Cheap enough for every change set,
    /// where `nets` lists every net.
    pub fn unconnected_changes(&mut self) -> Result<JsValue, JsValue> {
        to_js(&self.replica.take_unconnected_changes())
    }

    /// The server's `measure`, between two ends, each a JSON point `[x, y]` (mm in the frame)
    /// or a JSON string naming an item (UUID or footprint reference): `{revision, frame,
    /// anchors, bbox_centers, gap_mm}`.
    pub fn measure(
        &self,
        from_json: &str,
        to_json: &str,
        frame_json: &str,
    ) -> Result<JsValue, JsValue> {
        inspect::measure(&self.replica, from_json, to_json, frame_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// `{x, y}`: the board point under a canvas pixel, in mm in the frame, as the board is
    /// shown now (mirrored when seen from the back).
    pub fn cursor(&self, px_x: f64, px_y: f64, frame_json: &str) -> Result<JsValue, JsValue> {
        inspect::cursor(&self.replica, px_x, px_y, frame_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// `{x, y}`: a point in page mm (as `snap` gives it) in the frame, so a snapped point can
    /// be measured in the frame the user chose.
    pub fn to_frame(&self, x_mm: f64, y_mm: f64, frame_json: &str) -> Result<JsValue, JsValue> {
        inspect::to_frame(&self.replica, x_mm, y_mm, frame_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// `{x, y, id}` in page mm, or `undefined`: the anchor (pad centre, via centre, track end,
    /// footprint origin, ...) of an item nearest the pixel, within `radius_px` pixels of it.
    pub fn snap(&self, px_x: f64, px_y: f64, radius_px: f64) -> Result<JsValue, JsValue> {
        match inspect::snap(&self.replica, px_x, px_y, radius_px).map_err(js_error)? {
            Some(v) => to_js(&v),
            None => Ok(JsValue::UNDEFINED),
        }
    }

    /// KiCad's Select Connection (`U`) on the selected items, a JSON array of UUIDs or footprint
    /// references: `{items, length_mm}`, the items selected after the press, those given first
    /// and then what it adds, and the summed length of their tracks and arcs. Each press goes to
    /// the next junctions, else to the pads, else over everything connected. A graphic shape off
    /// copper gives the items back as they are. No items when none is a footprint, a connected
    /// item or such a shape; then `select_connection` takes the item under the pointer. Throws
    /// for an item the board doesn't have.
    pub fn expand_connection(&self, ids_json: &str) -> Result<JsValue, JsValue> {
        inspect::expand_connection(&self.replica, ids_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// What giving the tracks and vias of a JSON array of UUIDs the net `net` would touch:
    /// `{connected, shorting, pads}`, the tracks and vias joined to them, the other nets their
    /// copper touches, and the pads of their old nets that it touches. Throws for an item the
    /// board doesn't have.
    pub fn net_change(&self, ids_json: &str, net: &str) -> Result<JsValue, JsValue> {
        inspect::net_change(&self.replica, ids_json, net)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// Board Setup's Physical Stackup fields as they are once the board's layers go from
    /// `old_json` to `new_json` (JSON arrays of layer names), spreading the thickness of the
    /// dialog's `rows_json` again. Throws for JSON that can't be read.
    pub fn stackup_for_layers(
        &self,
        old_json: &str,
        new_json: &str,
        rows_json: &str,
    ) -> Result<JsValue, JsValue> {
        inspect::stackup_for_layers(&self.replica, old_json, new_json, rows_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// KiCad's Select Connection (`U`) with nothing connected selected: `{items, length_mm}`,
    /// the first copper item under a canvas pixel, zones aside, and what the press adds to it,
    /// that item first. No items when there is none.
    pub fn select_connection(&self, px_x: f64, px_y: f64) -> Result<JsValue, JsValue> {
        inspect::select_connection(&self.replica, px_x, px_y)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// `{items, length_mm}` for the items of a JSON array of IDs that the board still has: what
    /// a connection keeps after a change set.
    pub fn connection_summary(&self, ids_json: &str) -> Result<JsValue, JsValue> {
        inspect::connection_summary(&self.replica, ids_json)
            .map_err(js_error)
            .and_then(|v| to_js(&v))
    }

    /// Selects items, drawn as KiCad draws a selection: a JSON array of UUIDs or footprint
    /// references. `"[]"` clears it. Throws for an item the board doesn't have.
    pub fn set_selection(&mut self, ids_json: &str) -> Result<(), JsValue> {
        inspect::set_selection(&mut self.replica, ids_json).map_err(js_error)
    }

    /// Highlights items (`{"ids": [...]}`), a net (`{"net": "GND"}`) or both; `"null"` clears
    /// it. A highlighted net brightens its copper and dims the rest.
    pub fn set_highlight(&mut self, json: &str) -> Result<(), JsValue> {
        inspect::set_highlight(&mut self.replica, json).map_err(js_error)
    }

    /// Changes how the board is shown: `{high_contrast: "normal" | "dimmed" | "hidden" (true and
    /// false mean dimmed and normal), active_layer, zone_display: "filled" | "outline" |
    /// "hidden", from_back, ratsnest: "all" | "visible" | "none", ratsnest_curved}`.
    /// `view_options` reports `high_contrast` as the string. A field left out keeps its value
    /// (`"{}"` changes nothing); `"active_layer": null` goes back to F.Cu. Throws for a layer the
    /// board doesn't have.
    pub fn set_view_options(&mut self, json: &str) -> Result<(), JsValue> {
        inspect::set_view_options(&mut self.replica, json).map_err(js_error)
    }

    /// KiCad's Local Ratsnest tool, for the item a click found (a UUID or a footprint's
    /// reference): a pad switches its own ratsnest lines, and a footprint switches all its pads
    /// to the opposite of its first pad. `null` puts every pad back. With the ratsnest on, a
    /// switched pad hides its lines; with it off (`"none"`), it shows them. The switches belong
    /// to this viewer: they last through change sets for the pads still there, and a new
    /// ratsnest mode puts them back. Throws for an item that isn't a pad or a footprint.
    pub fn toggle_local_ratsnest(&mut self, id: Option<String>) -> Result<(), JsValue> {
        self.replica
            .toggle_local_ratsnest(id.as_deref())
            .map_err(js_error)
    }

    /// The view options now, as `set_view_options` takes them; `active_layer` is the layer's
    /// name in the layer list, or `null` when none is set.
    pub fn view_options(&self) -> Result<JsValue, JsValue> {
        to_js(&inspect::view_options(&self.replica))
    }

    /// Shows KiCad's layer preset `all`, `front`, `back`, `copper`, `inner_copper`, `no_layers`,
    /// `front_assembly` or `back_assembly`. `back` and `back_assembly` also show the board from
    /// the back, as KiCad's do, the assembly views make F.Silkscreen or B.Silkscreen active, and
    /// another preset without the active layer makes its first layer the active one.
    pub fn apply_preset(&mut self, name: &str) -> Result<(), JsValue> {
        inspect::apply_preset(&mut self.replica, name).map_err(js_error)
    }

    /// Works on the net-name layout the last view change left pending for about `budget_ms`
    /// milliseconds. Returns 0 when nothing is pending, 1 when more work remains and 2 when
    /// finished names were swapped in, so the next frame shows them.
    pub fn step(&mut self, budget_ms: f64) -> u8 {
        // A NaN budget would panic in `from_secs_f64`: treat anything not finite as none.
        let ms = if budget_ms.is_finite() {
            budget_ms.clamp(0.0, 1000.0)
        } else {
            0.0
        };
        let budget = std::time::Duration::from_secs_f64(ms / 1000.0);
        match self.replica.step(budget) {
            lf_render::StepResult::Idle => 0,
            lf_render::StepResult::Working => 1,
            lf_render::StepResult::Swapped => 2,
        }
    }

    /// Draws a frame.
    pub fn render(&mut self) -> Result<(), JsValue> {
        let Some(renderer) = &mut self.renderer else {
            return Ok(());
        };
        // The lines go to the renderer only when they changed: during a drag, the dynamic
        // ones alone.
        let start = lf_render::now_ms();
        let generations = (
            self.replica.ratsnest_generation(),
            self.replica.dynamic_generation(),
        );
        match self.ratsnest_drawn {
            Some(drawn) if drawn == generations => {}
            Some((lines, _)) if lines == generations.0 => {
                renderer.set_dynamic_ratsnest(self.replica.ratsnest().dynamic.clone());
            }
            _ => renderer.set_ratsnest(self.replica.ratsnest().clone()),
        }
        self.ratsnest_drawn = Some(generations);
        let handed = lf_render::now_ms() - start;
        let (view, emphasis) = inspect::frame_state(&self.replica);
        let drawn = renderer
            .draw(
                self.replica.scene(),
                self.replica.camera(),
                self.replica.mask(),
                &view,
                emphasis,
            )
            .map_err(|e| JsValue::from_str(&format!("can't draw: {e}")));
        self.lines_ms = self.replica.take_lines_ms() + handed + renderer.ratsnest_ms();
        drawn
    }

    /// How long the last frame spent on the ratsnest's lines, in milliseconds: working out
    /// the drag's lines at the latest move since the frame before, handing the lines to the
    /// renderer, and building and uploading them. For measuring.
    pub fn ratsnest_ms(&self) -> f64 {
        self.lines_ms
    }
}

/// A library footprint drawn on a canvas of its own, for the footprint chooser.
#[wasm_bindgen]
pub struct FootprintPreview {
    renderer: Renderer,
    /// The canvas's size in pixels.
    size: (u32, u32),
}

#[wasm_bindgen]
impl FootprintPreview {
    /// A preview that draws on `canvas`, as large as the canvas is now, with WebGL2.
    #[cfg(target_arch = "wasm32")]
    #[wasm_bindgen(js_name = "new")]
    pub async fn create(canvas: web_sys::HtmlCanvasElement) -> Result<FootprintPreview, JsValue> {
        let size = (canvas.width().max(1), canvas.height().max(1));
        let renderer = Renderer::new(wgpu::SurfaceTarget::Canvas(canvas), size, false)
            .await
            .map_err(|e| JsValue::from_str(&format!("can't start the renderer: {e}")))?;
        Ok(FootprintPreview { renderer, size })
    }

    /// Draws the footprint of a `.kicad_mod` file's text, fitted to the canvas. Throws for
    /// text that can't be read, leaving the canvas as it was.
    pub fn show(&mut self, sexpr: &str) -> Result<(), JsValue> {
        let picture = preview::Picture::of(sexpr, self.size).map_err(js_error)?;
        self.draw(&picture)
    }

    /// Draws the background alone.
    pub fn clear(&mut self) -> Result<(), JsValue> {
        self.draw(&preview::Picture::empty(self.size))
    }

    fn draw(&mut self, picture: &preview::Picture) -> Result<(), JsValue> {
        picture
            .draw(&mut self.renderer)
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
