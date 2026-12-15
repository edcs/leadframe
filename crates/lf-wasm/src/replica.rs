// Ported from KiCad: none (Leadframe's browser replica of a board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board the browser holds and the view onto it, without any of the JavaScript glue, so
//! it can be tested on the host.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lf_board::{Board, BoardChild, BoardItem, Footprint, ItemId, Kiid, LayerSet, PcbLayerId};
use lf_geom::{Vector2I, ki_round};
use lf_pcb_io::{ItemTree, item_from_sexpr_in, read_board};
use lf_render::{Camera, ColorTheme, LayerMask, RenderLayer, Scene, pick_footprint};
use serde::{Deserialize, Serialize};

/// Millimetres in a board unit's reciprocal: 1 mm is a million units.
const IU_PER_MM: f64 = 1_000_000.0;

/// The most and fewest board units a pixel may cover: a tenth of a micrometre up to a metre.
const MIN_IU_PER_PX: f64 = 100.0;
const MAX_IU_PER_PX: f64 = 1_000_000_000.0;

/// What a change set looks like to the replica: the server's `ChangeSet`, minus the origin.
#[derive(Debug, Deserialize)]
pub struct ChangeSet {
    pub revision: u64,
    pub items: Vec<ChangedItem>,
}

/// One changed top-level item.
#[derive(Debug, Deserialize)]
pub struct ChangedItem {
    pub id: String,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub sexpr: Option<String>,
}

/// One footprint, in millimetres and degrees.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FootprintInfo {
    pub id: String,
    pub reference: String,
    pub value: String,
    pub x: f64,
    pub y: f64,
    pub angle: f64,
    pub layer: String,
    pub pad_count: usize,
}

/// One board layer for the layer list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LayerInfo {
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    pub visible: bool,
}

/// The board, its drawing, the camera and the previews.
pub struct Replica {
    board: Board,
    scene: Scene,
    revision: u64,
    text_variables: BTreeMap<String, String>,
    camera: Camera,
    viewport: (f64, f64),
    mask: LayerMask,
    /// Layers the user hid, by canonical name; they stay hidden when a snapshot replaces the
    /// board.
    hidden: BTreeSet<String>,
    theme: ColorTheme,
    /// Footprints being previewed, with the position the board has for each.
    previews: HashMap<ItemId, Vector2I>,
    loaded: bool,
}

impl Replica {
    /// An empty replica with a viewport of `size` pixels.
    pub fn new(size: (f64, f64)) -> Replica {
        let board = Board::new(lf_board::Header {
            version: lf_pcb_io::SEXPR_BOARD_FILE_VERSION,
            generator: String::new(),
            generator_version: None,
        });
        let scene = Scene::build(&board);
        let mask = LayerMask::enabled(&board);
        Replica {
            board,
            scene,
            revision: 0,
            text_variables: BTreeMap::new(),
            camera: Camera::default(),
            viewport: (size.0.max(1.0), size.1.max(1.0)),
            mask,
            hidden: BTreeSet::new(),
            theme: ColorTheme::default(),
            previews: HashMap::new(),
            loaded: false,
        }
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    pub fn mask(&self) -> &LayerMask {
        &self.mask
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn resize(&mut self, size: (f64, f64)) {
        self.viewport = (size.0.max(1.0), size.1.max(1.0));
    }

    /// Replaces the whole board with the server's snapshot. The first snapshot also fits the
    /// view to the board; later ones keep the camera and the layers the user hid.
    pub fn load_snapshot(
        &mut self,
        text: &str,
        revision: u64,
        text_variables: &str,
    ) -> Result<(), String> {
        let variables = parse_variables(text_variables)?;
        let board = read_board(text).map_err(|e| format!("the board can't be read: {e}"))?;
        self.scene = Scene::build_with_variables(&board, &variables);
        self.board = board;
        self.text_variables = variables;
        self.revision = revision;
        self.previews.clear();
        self.refresh_mask();
        if !self.loaded {
            self.loaded = true;
            self.fit();
        }
        Ok(())
    }

    /// Sets the project's text variables and redraws the text that uses them.
    pub fn set_text_variables(&mut self, text_variables: &str) -> Result<(), String> {
        let variables = parse_variables(text_variables)?;
        self.scene.set_text_variables(&self.board, &variables);
        self.text_variables = variables;
        Ok(())
    }

    /// Applies a change set: every item it lists is replaced, whole, by the text it carries,
    /// or removed. Gives `false`, and changes nothing, when the set isn't newer than the
    /// board. Any preview of a listed item ends.
    ///
    /// Every item's text is read before the board is touched, so text that doesn't read
    /// leaves the board as it was. A text that reads but can't be placed (it uses a key
    /// another item holds) stops the set part-way, and the caller should ask for a snapshot.
    pub fn apply_change_set(&mut self, json: &str) -> Result<bool, String> {
        let change_set: ChangeSet =
            serde_json::from_str(json).map_err(|e| format!("not a change set: {e}"))?;
        if change_set.revision <= self.revision {
            return Ok(false);
        }
        let mut work: Vec<(ItemId, Option<ItemTree>)> = Vec::with_capacity(change_set.items.len());
        for item in &change_set.items {
            let old =
                Kiid::parse(&item.id).ok_or_else(|| format!("`{}` is not an item ID", item.id))?;
            let tree = match (&item.sexpr, item.deleted) {
                (Some(text), false) if !text.trim().is_empty() => Some(
                    item_from_sexpr_in(&self.board, text)
                        .map_err(|e| format!("item {}: {e}", item.id))?,
                ),
                _ => None,
            };
            work.push((old, tree));
        }
        let mut touched: Vec<ItemId> = Vec::new();
        for (old, tree) in work {
            // A change set wins over a preview of the same item.
            self.previews.remove(&old);
            touched.push(old);
            if let Some(BoardItem::Footprint(fp)) = self.board.item(&old) {
                touched.extend(fp.pads.iter().copied());
            }
            match tree {
                Some(tree) => {
                    let id = tree
                        .insert_into(&mut self.board, Some(&old))
                        .map_err(|e| format!("item {old} can't be placed: {e}"))?;
                    self.previews.remove(&id);
                    touched.push(id);
                }
                None => remove_with_children(&mut self.board, &old),
            }
        }
        self.revision = change_set.revision;
        self.scene.update_items(&self.board, &touched);
        Ok(true)
    }

    /// Every footprint of the board, in board order. A footprint being previewed is listed
    /// where the board has it, not where the preview shows it.
    pub fn footprints(&self) -> Vec<FootprintInfo> {
        let mut out = Vec::new();
        for child in &self.board.children {
            let BoardChild::Item(id) = child else {
                continue;
            };
            let Some(BoardItem::Footprint(fp)) = self.board.item(id) else {
                continue;
            };
            let at = self.previews.get(id).copied().unwrap_or(fp.position());
            out.push(FootprintInfo {
                id: id.to_string(),
                reference: field_text(&self.board, fp, "Reference"),
                value: field_text(&self.board, fp, "Value"),
                x: f64::from(at.x) / IU_PER_MM,
                y: f64::from(at.y) / IU_PER_MM,
                angle: fp.orientation().as_degrees(),
                layer: self.canonical_name(fp.layer),
                pad_count: fp.pads.len(),
            });
        }
        out
    }

    /// Draws the footprint at `(x_mm, y_mm)` without touching the board or its revision.
    pub fn preview_move(&mut self, id: &str, x_mm: f64, y_mm: f64) -> Result<(), String> {
        let id = Kiid::parse(id).ok_or_else(|| format!("`{id}` is not an item ID"))?;
        let Some(BoardItem::Footprint(fp)) = self.board.item(&id) else {
            return Err(format!("`{id}` is not a footprint on this board"));
        };
        let original = fp.position();
        let at = Vector2I::new(to_iu(x_mm)?, to_iu(y_mm)?);
        self.board
            .set_footprint_position(&id, at)
            .map_err(|e| format!("can't preview the move: {e}"))?;
        self.previews.entry(id).or_insert(original);
        self.scene.update_items(&self.board, &[id]);
        Ok(())
    }

    /// Puts every previewed footprint back where the board has it.
    pub fn end_preview(&mut self) {
        let previews: Vec<(ItemId, Vector2I)> = self.previews.drain().collect();
        let mut touched = Vec::with_capacity(previews.len());
        for (id, original) in previews {
            if self.board.set_footprint_position(&id, original).is_ok() {
                touched.push(id);
            }
        }
        self.scene.update_items(&self.board, &touched);
    }

    /// The layers of the board, copper first, then the technical and user layers.
    pub fn layers(&self) -> Vec<LayerInfo> {
        let table = &self.board.layers;
        let mut ids = table.cu_stack();
        ids.extend(table.tech_and_user_order());
        ids.into_iter()
            .map(|id| {
                let c = self.theme.render_color(RenderLayer::Board(id));
                let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                LayerInfo {
                    name: self.canonical_name(id),
                    color: format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b)),
                    visible: self.mask.layers.contains(id),
                }
            })
            .collect()
    }

    /// Shows or hides a layer, by its name or the user's name for it.
    pub fn set_layer_visible(&mut self, name: &str, visible: bool) -> Result<(), String> {
        let id = self
            .board
            .layers
            .iter()
            .find(|(_, def)| {
                def.name == name || (!def.user_name.is_empty() && def.user_name == name)
            })
            .map(|(id, _)| id)
            .ok_or_else(|| format!("the board has no layer `{name}`"))?;
        let canonical = self.canonical_name(id);
        if visible {
            self.hidden.remove(&canonical);
        } else {
            self.hidden.insert(canonical);
        }
        self.refresh_mask();
        Ok(())
    }

    /// Moves the view so that the board point under the cursor follows it.
    pub fn pan(&mut self, dx_px: f64, dy_px: f64) -> Result<(), String> {
        finite(&[dx_px, dy_px])?;
        self.camera.center_iu.0 -= dx_px * self.camera.iu_per_px;
        self.camera.center_iu.1 -= dy_px * self.camera.iu_per_px;
        Ok(())
    }

    /// Zooms by `factor` (above 1 zooms in) keeping the board point under `(px_x, px_y)`,
    /// canvas pixels from the top-left corner, where it is.
    pub fn zoom_at(&mut self, px_x: f64, px_y: f64, factor: f64) -> Result<(), String> {
        finite(&[px_x, px_y, factor])?;
        if factor <= 0.0 {
            return Err("the zoom factor must be above zero".into());
        }
        let old = self.camera.iu_per_px;
        let new = (old / factor).clamp(MIN_IU_PER_PX, MAX_IU_PER_PX);
        let cx = px_x - self.viewport.0 / 2.0;
        let cy = px_y - self.viewport.1 / 2.0;
        self.camera.center_iu.0 += cx * (old - new);
        self.camera.center_iu.1 += cy * (old - new);
        self.camera.iu_per_px = new;
        Ok(())
    }

    /// Fits everything the scene drew into the viewport.
    pub fn fit(&mut self) {
        let mut bounds: Option<[f64; 4]> = None;
        for layer in self.scene.draw_order() {
            let Some(b) = self.scene.mesh(*layer).and_then(|m| m.bounds()) else {
                continue;
            };
            bounds = Some(match bounds {
                None => b,
                Some(a) => [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ],
            });
        }
        if let Some(bounds) = bounds {
            let mut camera = Camera::fit(bounds, self.viewport);
            camera.iu_per_px = camera.iu_per_px.clamp(MIN_IU_PER_PX, MAX_IU_PER_PX);
            self.camera = camera;
        }
    }

    /// The footprint under a canvas pixel.
    pub fn pick(&self, px_x: f64, px_y: f64) -> Option<String> {
        if !px_x.is_finite() || !px_y.is_finite() {
            return None;
        }
        let at = self.camera.viewport_to_board((px_x, px_y), self.viewport);
        pick_footprint(&self.scene, &self.board, at).map(|id| id.to_string())
    }

    /// The canvas pixel a board point (millimetres) is at.
    pub fn to_screen(&self, x_mm: f64, y_mm: f64) -> Result<[f64; 2], String> {
        let at = Vector2I::new(to_iu(x_mm)?, to_iu(y_mm)?);
        let (x, y) = self.camera.board_to_screen(at);
        Ok([x + self.viewport.0 / 2.0, y + self.viewport.1 / 2.0])
    }

    fn canonical_name(&self, id: PcbLayerId) -> String {
        self.board
            .layers
            .get(id)
            .map_or_else(|| id.standard_name(), |def| def.name.clone())
    }

    /// The board's enabled layers, less the ones the user hid and the file hides.
    fn refresh_mask(&mut self) {
        let mut mask = LayerMask::enabled(&self.board);
        for (id, def) in self.board.layers.iter() {
            if !def.visible || self.hidden.contains(&def.name) {
                mask.layers = LayerSet(mask.layers.0 & !(1u128 << id.0));
            }
        }
        self.mask = mask;
    }
}

/// A millimetre value in board units, with `KiROUND`.
fn to_iu(mm: f64) -> Result<i32, String> {
    let iu = mm * IU_PER_MM;
    if !iu.is_finite() || iu.abs() > f64::from(i32::MAX) / 2.0 {
        return Err(format!("{mm} mm is off the board"));
    }
    Ok(ki_round(iu))
}

fn finite(values: &[f64]) -> Result<(), String> {
    if values.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err("a number was not finite".into())
    }
}

fn parse_variables(json: &str) -> Result<BTreeMap<String, String>, String> {
    if json.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    serde_json::from_str(json)
        .map_err(|e| format!("text variables must be an object of strings: {e}"))
}

/// Removes an item and what it owns.
fn remove_with_children(board: &mut Board, id: &ItemId) {
    if let Some(item) = board.remove_item(id) {
        for child in Board::referenced_ids(&item) {
            board.remove_item(&child);
        }
    }
}

/// The text of the footprint's field with this name, or an empty string.
fn field_text(board: &Board, fp: &Footprint, name: &str) -> String {
    fp.fields
        .iter()
        .find_map(|key| match board.item(key) {
            Some(BoardItem::Field(field)) if field.name() == name => {
                Some(field.text.text.text.clone())
            }
            _ => None,
        })
        .unwrap_or_default()
}
