// Ported from KiCad: pcbnew/tools/board_inspection_tool.cpp (LocalRatsnestTool: the switch of a pad's and a footprint's lines), pcbnew/board.cpp (SetElementVisibility: LAYER_RATSNEST puts every switch back) @ 97647cd
// Deliberate differences: the local ratsnest's switches are kept as the pads switched from the ratsnest's own setting, which KiCad's flags come to as it sets every flag whenever that setting changes. A change of the ratsnest mode puts them back, `All` to `Visible` too, as KiCad's appearance panel does. They are kept through every change set, undo and redo too, for the pads the board still has, where KiCad's undo puts the undone items' flags back; tracks and zones are never switched, as KiCad's tool switches only pads. A drag's lines leave none out: KiCad leaves out a switched pad only with "Show ratsnest of selection" off, and that is on by default and not offered here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board the browser holds and the view onto it, without any of the JavaScript glue, so
//! it can be tested on the host. Leadframe's own, but for the local ratsnest's switches, which
//! are ported.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use lf_board::net_settings::NetSettings;
use lf_board::{
    Board, BoardChild, BoardItem, Footprint, ItemId, ItemTransform, Kiid, LayerSet, NetInfo,
    PcbLayerId,
};
use lf_connectivity::{Connectivity, LocalRatsnest, NetCode, Unconnected};
use lf_geom::{Box2I, EdaAngle, FlipDirection, Vector2I, ki_round};
use lf_pcb_io::{ItemTree, item_from_sexpr_in, read_board};
use lf_render::{
    Camera, ColorTheme, Emphasis, LayerMask, LayerPreset, Ratsnest, RatsnestLine, RenderLayer,
    Scene, SceneOptions, StepResult, ViewOptions, now_ms, preset_layers,
};
use serde::{Deserialize, Serialize};

/// Millimetres in a board unit's reciprocal: 1 mm is a million units.
pub(crate) const IU_PER_MM: f64 = 1_000_000.0;

/// The most and fewest board units a pixel may cover: a tenth of a micrometre up to a metre.
const MIN_IU_PER_PX: f64 = 100.0;
const MAX_IU_PER_PX: f64 = 1_000_000_000.0;

/// The narrowest box [`Replica::show_box`] shows, in millimetres.
pub const MIN_BOX_MM: f64 = 5.0;

/// The items of a change set: each listed key, with the item that replaces it, if any.
type Work = Vec<(ItemId, Option<ItemTree>)>;

const OFF_BOARD: &str = "the move takes the footprint off the board";

const STALE: &str =
    "the replica missed a change and is stale; load a new snapshot before applying more";

/// What a change set looks like to the replica: the server's `ChangeSet`, minus the origin.
#[derive(Debug, Deserialize)]
pub struct ChangeSet {
    pub revision: u64,
    pub items: Vec<ChangedItem>,
    /// The nets the server's board gained, in its order. Empty from an older server.
    #[serde(default)]
    pub nets: Vec<String>,
    /// The nets the server renamed, each from its old name to its new one, in order. Empty
    /// from an older server.
    #[serde(default)]
    pub nets_renamed: Vec<(String, String)>,
    /// The nets the server's board lost, as an undo of a command that made them takes them
    /// off. Empty from an older server.
    #[serde(default)]
    pub nets_removed: Vec<String>,
    /// The change to Board Setup, if the step made one. Absent from an older server.
    #[serde(default)]
    pub setup: Option<SetupChanged>,
    /// Every zone whose fill is out of date after the change. Empty from an older server.
    #[serde(default)]
    pub stale_fills: Vec<String>,
}

/// What a change set says of a change to Board Setup: the board's header sections as replica
/// text, its embedded files the same way, and the project's whole settings tree with the text
/// variables and net settings the board reads from it, each when it changed.
#[derive(Debug, Deserialize)]
pub struct SetupChanged {
    #[serde(default)]
    pub board: Option<String>,
    #[serde(default)]
    pub embedded: Option<String>,
    #[serde(default)]
    pub project: Option<serde_json::Value>,
    #[serde(default)]
    pub text_variables: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub net_settings: Option<serde_json::Value>,
    /// Whether the board reads its nets' classes from `net_settings`. Left out, as by an older
    /// server, the board does unless its own file holds classes.
    #[serde(default)]
    pub project_classes: Option<bool>,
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
    /// The user's name for the layer, or else its canonical one.
    pub name: String,
    /// The name a board file and the interface use, such as `F.SilkS`.
    pub canonical: String,
    /// `#rrggbb`.
    pub color: String,
    pub visible: bool,
}

/// The net-name layers the layer list shows after the board's layers, by KiCad's names for
/// them (`LayerName`), and the layer each takes its swatch colour from.
const NETNAME_LAYERS: [(&str, RenderLayer); 4] = [
    // Pad numbers and the net names on pads are separate switches, as in KiCad
    // (`m_DisplayPadNumbers`, `m_NetNames`); both draw on the pad name layers.
    ("Pad numbers", RenderLayer::PadNetnames),
    ("Pad net names", RenderLayer::PadNetnames),
    ("Via net names", RenderLayer::ViaNetnames),
    (
        "Track net names",
        RenderLayer::TrackNetnames(PcbLayerId::F_CU),
    ),
];

/// The board, its drawing, the camera and the previews.
pub struct Replica {
    pub(crate) board: Board,
    pub(crate) scene: Scene,
    revision: u64,
    text_variables: BTreeMap<String, String>,
    net_settings: NetSettings,
    /// Whether the server's board reads its nets' classes from the project's net settings,
    /// as the server last said; `None` when it didn't say.
    project_classes: Option<bool>,
    camera: Camera,
    viewport: (f64, f64),
    /// Canvas (device) pixels per CSS pixel.
    pixel_ratio: f64,
    mask: LayerMask,
    /// Layers the user hid, by canonical name; they stay hidden when a snapshot replaces the
    /// board.
    hidden: BTreeSet<String>,
    theme: ColorTheme,
    /// How the board is shown: high contrast, the active layer, zone display, the side.
    view: ViewOptions,
    /// What the frame emphasises: the selection and the highlight.
    emphasis: Emphasis,
    loaded: bool,
    /// A change set failed: see [`Replica::apply_change_set`].
    stale: bool,
    /// The zones whose fills the server says are out of date. The board's text doesn't hold
    /// this, so it comes beside each snapshot and change set.
    stale_fills: HashSet<ItemId>,
    /// The board's connectivity, built from the snapshot and followed through change sets.
    connectivity: Connectivity,
    /// The ratsnest's lines: the static ones from the connectivity and the dynamic ones of the
    /// drag, with a count of the changes to each.
    ratsnest: Ratsnest,
    ratsnest_generation: u64,
    dynamic_generation: u64,
    /// What a paste would add, drawn over the board: see [`crate::ghost`].
    pub(crate) ghost: Option<crate::ghost::Ghost>,
    /// The lines that follow the preview, made for its items.
    local: Option<Local>,
    /// The pads the local ratsnest tool switched from the ratsnest's own setting: their lines
    /// hide with the ratsnest on, and show with it off.
    switched: HashSet<ItemId>,
    /// Milliseconds the latest work on the drag's lines took, until it is taken: one figure,
    /// replaced by the next, as the renderer keeps its own, so it can't grow in a viewer that
    /// never draws.
    lines_ms: f64,
    /// Each net's missing connections as they were when the nets last changed, to find the
    /// nets a change set changed without listing every net.
    missing: BTreeMap<NetCode, Vec<Unconnected>>,
    /// The nets whose missing connections changed since the browser last asked.
    changed_nets: BTreeSet<NetCode>,
}

/// The missing connections a change set changed: the board's count, and the count of each net
/// whose connections changed, by name, 0 for a net that has none left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnconnectedChanges {
    pub total: usize,
    pub nets: BTreeMap<String, usize>,
}

/// The turns and flips of a move, from their JSON ([`Replica::preview_turned`]).
fn turns_from(json: &str) -> Result<Vec<ItemTransform>, String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Turn {
        Rotate { degrees: f64, about: (f64, f64) },
        Flip { about: (f64, f64) },
    }
    let point = |(x, y): (f64, f64)| Ok::<_, String>(Vector2I::new(to_iu(x)?, to_iu(y)?));
    serde_json::from_str::<Vec<Turn>>(json)
        .map_err(|e| format!("the turns are an array: {e}"))?
        .into_iter()
        .map(|turn| match turn {
            Turn::Rotate { degrees, about } => {
                finite(&[degrees])?;
                Ok(ItemTransform::Rotate {
                    centre: point(about)?,
                    angle: EdaAngle::from_degrees(degrees),
                })
            }
            Turn::Flip { about } => Ok(ItemTransform::Flip {
                centre: point(about)?,
                direction: FlipDirection::LeftRight,
            }),
        })
        .collect()
}

/// The lines that follow a preview, and the items they were made for.
struct Local {
    ids: Vec<ItemId>,
    /// The preview's turns and flips the lines' moving ends were turned by.
    turns: Vec<ItemTransform>,
    ratsnest: LocalRatsnest,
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
        let connectivity = Connectivity::build_on(&board, 1);
        Replica {
            board,
            scene,
            revision: 0,
            text_variables: BTreeMap::new(),
            net_settings: NetSettings::default(),
            project_classes: None,
            camera: Camera::default(),
            viewport: (size.0.max(1.0), size.1.max(1.0)),
            pixel_ratio: 1.0,
            mask,
            hidden: BTreeSet::new(),
            theme: ColorTheme::default(),
            view: ViewOptions::default(),
            emphasis: Emphasis::default(),
            loaded: false,
            stale: false,
            stale_fills: HashSet::new(),
            connectivity,
            ratsnest: Ratsnest::default(),
            ratsnest_generation: 0,
            dynamic_generation: 0,
            ghost: None,
            local: None,
            switched: HashSet::new(),
            lines_ms: 0.0,
            missing: BTreeMap::new(),
            changed_nets: BTreeSet::new(),
        }
    }

    /// The project's net settings, as the last snapshot or change set gave them.
    pub fn net_settings(&self) -> &NetSettings {
        &self.net_settings
    }

    /// The project's text variables, as the last snapshot or change set gave them.
    pub fn text_variables(&self) -> &BTreeMap<String, String> {
        &self.text_variables
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    /// The viewport, in canvas pixels.
    pub fn viewport(&self) -> (f64, f64) {
        self.viewport
    }

    /// Canvas pixels per CSS pixel: the browser's `devicePixelRatio`.
    pub fn pixel_ratio(&self) -> f64 {
        self.pixel_ratio
    }

    /// Sets the canvas pixels per CSS pixel. A ratio that isn't a finite number above 0 is 1.
    pub fn set_pixel_ratio(&mut self, ratio: f64) {
        self.pixel_ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            1.0
        };
    }

    /// How the board is shown.
    pub fn view(&self) -> &ViewOptions {
        &self.view
    }

    /// What the frame emphasises.
    pub fn emphasis(&self) -> &Emphasis {
        &self.emphasis
    }

    /// The camera as the frame is drawn: mirrored when the board is seen from the back. Every
    /// pixel-to-board conversion goes through it.
    pub fn view_camera(&self) -> Camera {
        self.view.camera(&self.camera)
    }

    /// Sets how the board is shown. A new ratsnest mode puts back every pad the local
    /// ratsnest tool switched, as KiCad sets every pad to the ratsnest's new setting.
    pub fn set_view(&mut self, view: ViewOptions) {
        let mode_changed = view.ratsnest != self.view.ratsnest;
        self.view = view;
        if mode_changed && !self.switched.is_empty() {
            self.switched.clear();
            self.refresh_ratsnest();
        }
    }

    /// KiCad's Local Ratsnest tool, for the item a click found: a pad switches its own lines,
    /// and a footprint switches every pad to the opposite of its first pad's setting. `None`
    /// puts every pad back to the ratsnest's own setting, as a click on nothing or leaving the
    /// tool does. The switches are the browser's alone: not saved and not sent anywhere.
    pub fn toggle_local_ratsnest(&mut self, id: Option<&str>) -> Result<(), String> {
        let Some(name) = id else {
            if !self.switched.is_empty() {
                self.switched.clear();
                self.refresh_ratsnest();
            }
            return Ok(());
        };
        let id = crate::inspect::resolve(&self.board, name)?;
        match self.board.item(&id) {
            Some(BoardItem::Pad(_)) => {
                if !self.switched.remove(&id) {
                    self.switched.insert(id);
                }
            }
            Some(BoardItem::Footprint(fp)) => {
                if let Some(first) = fp.pads.first() {
                    let switch = !self.switched.contains(first);
                    for pad in &fp.pads {
                        if switch {
                            self.switched.insert(*pad);
                        } else {
                            self.switched.remove(pad);
                        }
                    }
                }
            }
            _ => return Err(format!("`{name}` is not a pad or a footprint")),
        }
        self.refresh_ratsnest();
        Ok(())
    }

    /// The pads the local ratsnest tool switched from the ratsnest's own setting.
    pub fn local_ratsnest_switched(&self) -> &HashSet<ItemId> {
        &self.switched
    }

    /// Forgets the switches of pads the board no longer has.
    fn prune_switched(&mut self) {
        let board = &self.board;
        self.switched
            .retain(|id| matches!(board.item(id), Some(BoardItem::Pad(_))));
    }

    /// Sets what the frame emphasises.
    pub fn set_emphasis(&mut self, emphasis: Emphasis) {
        self.emphasis = emphasis;
    }

    /// Shows the layers of one of KiCad's built-in presets, and the board from the back when
    /// KiCad's preset flips it. Net-name layers keep their setting.
    pub fn apply_preset(&mut self, preset: LayerPreset) {
        let shown = preset_layers(&self.board, preset).layers;
        let enabled = LayerMask::enabled(&self.board).layers;
        for (id, def) in self.board.layers.iter() {
            if !enabled.contains(id) {
                continue;
            }
            if shown.contains(id) {
                self.hidden.remove(&def.name);
            } else {
                self.hidden.insert(def.name.clone());
            }
        }
        self.view.from_back = preset.flips_board();
        // As `doApplyLayerPreset` does: a preset that lacks the active layer makes its first
        // layer the active one.
        if let Some(active) = preset.active_layer()
            && enabled.contains(active)
        {
            self.view.active_layer = Some(active);
        } else if shown.0 != 0
            && !shown.contains(self.view.active())
            && let Some(first) = shown.seq().into_iter().next()
        {
            self.view.active_layer = Some(first);
        }
        self.refresh_mask();
    }

    pub fn mask(&self) -> &LayerMask {
        &self.mask
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn resize(&mut self, size: (f64, f64)) {
        self.viewport = (size.0.max(1.0), size.1.max(1.0));
        self.sync_view();
    }

    /// Works on the scene's pending net-name layout for about `budget`: see
    /// [`Scene::step`].
    pub fn step(&mut self, budget: std::time::Duration) -> StepResult {
        self.scene.step(&self.board, budget)
    }

    /// Gives the scene the view, so it lays out the pad numbers and net names it shows. The
    /// scene lays out again only when the view leaves what it laid out last, a slice at a
    /// time as [`Replica::step`] is called.
    fn sync_view(&mut self) {
        self.scene.set_view(
            &self.board,
            self.camera.viewport(self.viewport),
            self.camera.view_scale(),
        );
    }

    /// Replaces the whole board with the server's snapshot. The first snapshot also fits the
    /// view to the board; later ones keep the camera and the layers the user hid.
    ///
    /// `nets` is the server's net names in its order, as a JSON array. The engine numbers nets
    /// by that order, so it must be the server's. Empty, as from an older server that sends
    /// none, keeps the order the text gives them.
    pub fn load_snapshot(
        &mut self,
        text: &str,
        revision: u64,
        text_variables: &str,
        net_settings: &str,
        nets: &str,
    ) -> Result<(), String> {
        self.load_snapshot_with_classes(text, revision, text_variables, net_settings, nets, None)
    }

    /// As [`Replica::load_snapshot`], with the snapshot's `project_classes`: whether the
    /// server's board reads its nets' classes from `net_settings`. `None`, as from an older
    /// server, takes them from there unless the board's own file holds classes.
    pub fn load_snapshot_with_classes(
        &mut self,
        text: &str,
        revision: u64,
        text_variables: &str,
        net_settings: &str,
        nets: &str,
        project_classes: Option<bool>,
    ) -> Result<(), String> {
        let variables = parse_variables(text_variables)?;
        let net_settings = parse_net_settings(net_settings)?;
        let nets = parse_nets(nets)?;
        let mut board = read_board(text).map_err(|e| format!("the board can't be read: {e}"))?;
        if let Some(names) = nets {
            put_nets_in_order(&mut board, &names);
        }
        give_net_settings(&mut board, &net_settings, project_classes);
        // The server's nets have spread already, so the engine is built, not loaded.
        self.connectivity = Connectivity::build(&board);
        // The scene draws a pad's or via's copper where the engine has it.
        self.scene = Scene::build_with_options(
            &board,
            &variables,
            SceneOptions {
                flashing: self.connectivity.flashing().clone(),
                ..SceneOptions::default()
            },
        );
        self.board = board;
        self.text_variables = variables;
        self.net_settings = net_settings;
        self.project_classes = project_classes;
        // Build the board's index of who lists what now, so the first change set doesn't
        // wait for it, and the pick index, so the first click doesn't.
        self.board.index();
        self.scene
            .inspector_mut(&self.board)
            .set_net_settings(self.net_settings.clone());
        self.revision = revision;
        self.stale = false;
        self.stale_fills.clear();
        self.prune_switched();
        // The browser reads every net after a snapshot, so no net is left to report.
        self.missing = missing_by_net(&self.connectivity);
        self.changed_nets.clear();
        // The new scene has no preview, so the drag's lines go too.
        self.refresh_lines();
        self.refresh_mask();
        self.place_ghost();
        if !self.loaded {
            self.loaded = true;
            self.fit();
        }
        // The scene is new, so the names are laid out at once rather than left out until
        // they are stepped.
        self.scene.lay_out_now(
            &self.board,
            self.camera.viewport(self.viewport),
            self.camera.view_scale(),
        );
        Ok(())
    }

    /// Takes the zones whose fills are out of date, a JSON array of their UUIDs, as a
    /// snapshot lists them: [`Replica::load_snapshot`] forgets the ones before.
    pub fn set_stale_fills(&mut self, ids: &str) -> Result<(), String> {
        let ids: Vec<String> =
            serde_json::from_str(ids).map_err(|e| format!("not a list of item IDs: {e}"))?;
        self.stale_fills = item_ids(&ids);
        Ok(())
    }

    /// Whether the server says the fill of the zone `id` is out of date.
    pub(crate) fn fill_is_stale(&self, id: &ItemId) -> bool {
        self.stale_fills.contains(id)
    }

    /// Sets the project's text variables and redraws the text that uses them.
    pub fn set_text_variables(&mut self, text_variables: &str) -> Result<(), String> {
        let variables = parse_variables(text_variables)?;
        self.scene.set_text_variables(&self.board, &variables);
        // The scene keeps a built index across the change; this builds it if it had none.
        self.scene.inspector(&self.board);
        self.text_variables = variables;
        Ok(())
    }

    /// Applies a change set: every item it lists is replaced, whole, by the text it carries,
    /// or removed. A change to Board Setup comes first: the board takes the layers, design
    /// settings and properties of the header text, and the text variables and net settings the
    /// board reads from the project are the set's; a change to the board's setup builds the engine and the
    /// scene again. The connectivity follows it, without spreading nets: the set carries every
    /// item whose net the server changed. Gives `false`, and changes nothing, when the set
    /// isn't newer than the board. A preview that moves a listed item ends first: its copies
    /// would otherwise be read again from the changed board and moved a second time.
    ///
    /// Everything is checked before the board is touched: every text is read, and the keys
    /// the new items use must be free once the replaced ones are gone, also among the new
    /// items themselves. A set that fails the checks changes nothing, but the replica has
    /// then missed a revision, so it goes stale (see [`Replica::is_stale`]). A set that passes
    /// the checks and still fails while its items go in leaves the board part-changed, and
    /// goes stale too. A stale replica refuses change sets until the next snapshot.
    pub fn apply_change_set(&mut self, json: &str) -> Result<bool, String> {
        if self.stale {
            return Err(STALE.into());
        }
        let change_set: ChangeSet =
            serde_json::from_str(json).map_err(|e| format!("not a change set: {e}"))?;
        if change_set.revision <= self.revision {
            return Ok(false);
        }
        // The board's new setup goes on before the items are read, as they name its layers. A
        // set that fails its checks puts the old one back.
        let setup = change_set.setup.as_ref();
        let header = match setup.and_then(|s| s.board.as_deref()).map(read_board) {
            Some(Ok(header)) => Some(header.setup()),
            Some(Err(e)) => {
                self.stale = true;
                return Err(format!(
                    "the board's setup can't be read: {e}; the replica needs a new snapshot"
                ));
            }
            None => None,
        };
        let embedded = match setup.and_then(|s| s.embedded.as_deref()).map(read_board) {
            Some(Ok(text)) => Some(text.embedded()),
            Some(Err(e)) => {
                self.stale = true;
                return Err(format!(
                    "the board's embedded files can't be read: {e}; the replica needs a new \
                     snapshot"
                ));
            }
            None => None,
        };
        let project = match setup.filter(|s| s.project.is_some()).map(project_settings) {
            Some(Ok(project)) => Some(project),
            Some(Err(e)) => {
                self.stale = true;
                return Err(format!("{e}; the replica needs a new snapshot"));
            }
            None => None,
        };
        let old_setup = header.map(|new| {
            let old = self.board.setup();
            self.board.set_setup(new);
            old
        });
        let (work, emptied) = match self.check_change_set(&change_set) {
            Ok(checked) => checked,
            Err(e) => {
                if let Some(old) = old_setup {
                    self.board.set_setup(old);
                }
                self.stale = true;
                return Err(format!("{e}; the replica needs a new snapshot"));
            }
        };
        // A change set wins over a preview of the same item. The preview is cleared before the
        // board and the scene change, or the scene would move the changed item again.
        if let Some(p) = self.scene.preview()
            && work.iter().any(|(old, _)| p.moves(old))
        {
            self.scene.clear_preview();
        }
        self.stale_fills = item_ids(&change_set.stale_fills);
        // The server's renames come first, each net keeping its place, then its new nets go on
        // the end, in its order, so the items' nets get the server's numbers whatever order the
        // items come in.
        for (from, to) in &change_set.nets_renamed {
            if let Some(i) = self.board.find_net(from) {
                self.board.nets[i].name = to.clone();
            }
        }
        for name in &change_set.nets {
            self.board.find_or_add_net(name);
        }
        let mut touched: Vec<ItemId> = Vec::new();
        // A group or generator the server emptied, which it writes as nothing: the replica's
        // copy loses its members too.
        for id in emptied {
            let Some(mut item) = self.board.item(&id).cloned() else {
                continue;
            };
            match &mut item {
                BoardItem::Group(g) => g.members.clear(),
                BoardItem::Generator(g) => g.members.clear(),
                _ => continue,
            }
            self.board.replace_item(&id, item);
            touched.push(id);
        }
        let mut failure = None;
        for (old, tree) in work {
            touched.push(old);
            if let Some(BoardItem::Footprint(fp)) = self.board.item(&old) {
                touched.extend(fp.pads.iter().copied());
            }
            match tree {
                Some(tree) => match tree.insert_into(&mut self.board, Some(&old)) {
                    Ok(id) => touched.push(id),
                    Err(e) => {
                        failure = Some(format!("item {old} can't be placed: {e}"));
                        break;
                    }
                },
                None => remove_with_children(&mut self.board, &old),
            }
        }
        // The scene follows the board whatever happened. The connectivity is left as it was
        // after a failure, stale with the rest, until the next snapshot builds it again.
        if let Some(e) = failure {
            self.scene
                .update_items(&self.board, self.connectivity.flashing(), &touched);
            self.stale = true;
            return Err(format!("{e}; the replica needs a new snapshot"));
        }
        // The nets the server took off go after the items that named them have changed, as
        // the server's commit takes them off.
        if !change_set.nets_removed.is_empty() {
            let gone = &change_set.nets_removed;
            self.board.nets.retain(|net| !gone.contains(&net.name));
        }
        // Nothing drawn or joined reads them.
        if let Some(embedded) = embedded {
            self.board.set_embedded(embedded);
        }
        let project_changed = project.is_some();
        let mut drills = false;
        if let Some((variables, net_settings)) = project {
            let project_classes = change_set.setup.as_ref().and_then(|s| s.project_classes);
            self.text_variables = variables;
            if net_settings != self.net_settings || project_classes != self.project_classes {
                give_net_settings(&mut self.board, &net_settings, project_classes);
                // A via without a drill of its own takes its net class's.
                drills = self
                    .board
                    .items()
                    .any(|(_, item)| matches!(item, BoardItem::Via(via) if via.drill() <= 0));
            }
            self.net_settings = net_settings;
            self.project_classes = project_classes;
        }
        if old_setup.is_some() || drills {
            // The board's setup changed what everything is drawn and joined with: the engine and
            // the scene are built again, as from a snapshot, keeping the camera.
            self.rebuild();
            self.revision = change_set.revision;
            return Ok(true);
        }
        if project_changed {
            self.scene
                .set_text_variables(&self.board, &self.text_variables);
            self.scene
                .inspector_mut(&self.board)
                .set_net_settings(self.net_settings.clone());
        }
        // Every item the set names is searched again.
        self.connectivity.update(&self.board, &touched);
        // The replica answers for the missing connections of this revision, so they are worked
        // out now.
        self.connectivity.refresh_unconnected(&self.board);
        self.note_changed_nets();
        // The pads and vias whose copper layers the change moved are drawn again too.
        touched.extend(self.connectivity.take_flash_changes());
        self.scene
            .update_items(&self.board, self.connectivity.flashing(), &touched);
        // A drag that goes on has its lines made again from the engine as it is now. One whose
        // items the set changed or removed has lost its preview, and its lines go with it.
        self.prune_switched();
        self.refresh_lines();
        self.revision = change_set.revision;
        Ok(true)
    }

    /// Builds the engine and the scene again from the board, as a snapshot does, keeping the
    /// camera, the hidden layers and the nets' missing connections last reported.
    fn rebuild(&mut self) {
        self.scene.clear_preview();
        self.connectivity = Connectivity::build(&self.board);
        self.scene = Scene::build_with_options(
            &self.board,
            &self.text_variables,
            SceneOptions {
                flashing: self.connectivity.flashing().clone(),
                ..SceneOptions::default()
            },
        );
        self.scene
            .inspector_mut(&self.board)
            .set_net_settings(self.net_settings.clone());
        self.note_changed_nets();
        self.prune_switched();
        self.refresh_lines();
        self.refresh_mask();
        self.place_ghost();
        self.scene.lay_out_now(
            &self.board,
            self.camera.viewport(self.viewport),
            self.camera.view_scale(),
        );
    }

    /// Notes the nets whose missing connections differ from those last kept, and keeps the new
    /// ones.
    fn note_changed_nets(&mut self) {
        let now = missing_by_net(&self.connectivity);
        for (net, lines) in &now {
            if self.missing.get(net) != Some(lines) {
                self.changed_nets.insert(*net);
            }
        }
        for net in self.missing.keys() {
            if !now.contains_key(net) {
                self.changed_nets.insert(*net);
            }
        }
        self.missing = now;
    }

    /// The board's count of missing connections, and the counts of the nets whose connections
    /// changed since the last call or the last snapshot, which it forgets. Cheap: no net is
    /// listed whole.
    pub fn take_unconnected_changes(&mut self) -> UnconnectedChanges {
        let mut nets = BTreeMap::new();
        for net in std::mem::take(&mut self.changed_nets) {
            let name = self.connectivity.net_name(net);
            if !name.is_empty() {
                let count = self.missing.get(&net).map_or(0, Vec::len);
                nets.insert(name.to_string(), count);
            }
        }
        UnconnectedChanges {
            total: self.connectivity.unconnected_count(),
            nets,
        }
    }

    /// Takes the static lines from the connectivity again, less those of the items a drag
    /// blocks and with the ends the local ratsnest tool switched, counting a change only when
    /// they differ, so the renderer uploads them only then.
    fn refresh_ratsnest(&mut self) {
        let none = HashSet::new();
        let blocked = self.local.as_ref().map_or(&none, |l| l.ratsnest.blocked());
        let ratsnest = Ratsnest::from_connectivity_blocked(
            &self.board,
            &self.connectivity,
            blocked,
            &self.switched,
        );
        if ratsnest.lines != self.ratsnest.lines {
            self.ratsnest.lines = ratsnest.lines;
            self.ratsnest_generation += 1;
        }
    }

    /// Makes the drag's lines again for the scene's preview, if it has one, and the static
    /// lines with them.
    fn refresh_lines(&mut self) {
        let start = now_ms();
        // A ghost's items aren't in the connectivity, so it has no lines.
        self.local = self.scene.preview().filter(|p| !p.is_ghost()).map(|p| {
            let mut ratsnest = self.connectivity.local(&self.board, p.ids());
            for turn in p.turns() {
                ratsnest.map_moving(&|at| turn.point(at));
            }
            Local {
                ids: p.ids().to_vec(),
                turns: p.turns().to_vec(),
                ratsnest,
            }
        });
        self.refresh_ratsnest();
        self.refresh_dynamic();
        self.lines_ms = now_ms() - start;
    }

    /// Follows the scene's preview after it was set or ended: the drag's lines move with it,
    /// and are made again for other items.
    pub(crate) fn follow_preview(&mut self) {
        let preview = self.scene.preview().filter(|p| !p.is_ghost());
        let same = match (preview, &self.local) {
            (Some(p), Some(l)) => p.ids() == l.ids.as_slice() && p.turns() == l.turns.as_slice(),
            (None, None) => true,
            _ => false,
        };
        if same {
            let start = now_ms();
            self.refresh_dynamic();
            self.lines_ms = now_ms() - start;
        } else {
            self.refresh_lines();
        }
    }

    /// Works out the dynamic lines at the preview's offset.
    fn refresh_dynamic(&mut self) {
        let connectivity = &self.connectivity;
        let dynamic: Vec<RatsnestLine> = match (&mut self.local, self.scene.preview()) {
            (Some(local), Some(p)) => local
                .ratsnest
                .lines(connectivity, p.offset())
                .iter()
                .map(|line| RatsnestLine {
                    net: connectivity.net_name(line.net).to_string(),
                    a: line.a,
                    b: line.b,
                    a_layers: LayerSet::new(),
                    b_layers: LayerSet::new(),
                    a_shown: true,
                    b_shown: true,
                })
                .collect(),
            _ => Vec::new(),
        };
        if dynamic != self.ratsnest.dynamic {
            self.ratsnest.dynamic = dynamic;
            self.dynamic_generation += 1;
        }
    }

    /// The ratsnest's lines: the board's missing connections, as the server's `render_png`
    /// draws them for the same revision, less those of the items being dragged, and the lines
    /// that follow the drag.
    pub fn ratsnest(&self) -> &Ratsnest {
        &self.ratsnest
    }

    /// A count of the changes to [`Replica::ratsnest`]'s static lines: the same until they
    /// change.
    pub fn ratsnest_generation(&self) -> u64 {
        self.ratsnest_generation
    }

    /// A count of the changes to [`Replica::ratsnest`]'s dynamic lines.
    pub fn dynamic_generation(&self) -> u64 {
        self.dynamic_generation
    }

    /// The milliseconds the latest work on the drag's lines took, if none was taken since, and
    /// 0 until there is more.
    pub fn take_lines_ms(&mut self) -> f64 {
        std::mem::take(&mut self.lines_ms)
    }

    /// Reads every text of a change set and checks the keys, without changing the board.
    fn check_change_set(&self, change_set: &ChangeSet) -> Result<(Work, Vec<ItemId>), String> {
        let mut work: Work = Vec::with_capacity(change_set.items.len());
        let mut emptied: Vec<ItemId> = Vec::new();
        for item in &change_set.items {
            let old =
                Kiid::parse(&item.id).ok_or_else(|| format!("`{}` is not an item ID", item.id))?;
            let tree = match (&item.sexpr, item.deleted) {
                (Some(text), false) if !text.trim().is_empty() => Some(
                    item_from_sexpr_in(&self.board, text)
                        .map_err(|e| format!("item {}: {e}", item.id))?,
                ),
                // An item that stays but that KiCad writes nothing for: the text has nothing to
                // replace it with. A group or generator written as nothing has no members, so
                // the replica's copy is emptied too; any other such item draws nothing, and
                // the replica keeps its copy.
                (_, false) => {
                    if matches!(
                        self.board.item(&old),
                        Some(BoardItem::Group(_) | BoardItem::Generator(_))
                    ) {
                        emptied.push(old);
                    }
                    continue;
                }
                (_, true) => None,
            };
            work.push((old, tree));
        }
        let mut leaving: BTreeSet<ItemId> = BTreeSet::new();
        for (old, _) in &work {
            if let Some(item) = self.board.item(old) {
                leaving.insert(*old);
                leaving.extend(Board::referenced_ids(item));
            }
        }
        let mut claimed: BTreeSet<ItemId> = BTreeSet::new();
        for (_, tree) in &work {
            for id in tree.iter().flat_map(ItemTree::ids) {
                if (self.board.item(&id).is_some() && !leaving.contains(&id)) || !claimed.insert(id)
                {
                    return Err(format!("key {id} is used twice"));
                }
            }
        }
        Ok((work, emptied))
    }

    /// The board's copper contacts and missing connections, as the server's engine has them.
    /// While the replica is stale (see [`Replica::is_stale`]) they are those of the last change
    /// set that applied, and may not match the board: ask for a snapshot first.
    pub fn connectivity(&self) -> &Connectivity {
        &self.connectivity
    }

    /// Whether a change set failed and the replica no longer matches the server. It refuses
    /// change sets until [`Replica::load_snapshot`] succeeds.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// Every footprint of the board, in board order. A footprint being previewed is listed
    /// where the board has it (its committed position), not where the preview shows it: a
    /// preview is a drawing, and the board changes only when a change set says so.
    pub fn footprints(&self) -> Vec<FootprintInfo> {
        let mut out = Vec::new();
        for child in &self.board.children {
            let BoardChild::Item(id) = child else {
                continue;
            };
            let Some(BoardItem::Footprint(fp)) = self.board.item(id) else {
                continue;
            };
            let at = fp.position();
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

    /// Draws the footprint with its anchor at `(x_mm, y_mm)` without touching the board or its
    /// revision: a preview of the move by the offset from where the board has it (see
    /// [`Scene::set_preview`]). The anchor where the board has it ends the preview.
    pub fn preview_move(&mut self, id: &str, x_mm: f64, y_mm: f64) -> Result<(), String> {
        let id = Kiid::parse(id).ok_or_else(|| format!("`{id}` is not an item ID"))?;
        let Some(BoardItem::Footprint(fp)) = self.board.item(&id) else {
            return Err(format!("`{id}` is not a footprint on this board"));
        };
        let at = Vector2I::new(to_iu(x_mm)?, to_iu(y_mm)?);
        let from = fp.position();
        let offset = Vector2I::new(
            i32::try_from(i64::from(at.x) - i64::from(from.x)).map_err(|_| OFF_BOARD)?,
            i32::try_from(i64::from(at.y) - i64::from(from.y)).map_err(|_| OFF_BOARD)?,
        );
        self.set_preview(&[id], &[], offset)
    }

    /// Draws the items (a JSON array of UUIDs or footprint references) moved by `(dx_mm,
    /// dy_mm)`, as a group drag shows them, without touching the board or its revision. A zero
    /// offset ends the preview.
    pub fn preview_items(&mut self, ids_json: &str, dx_mm: f64, dy_mm: f64) -> Result<(), String> {
        let ids = self.moving_ids(ids_json)?;
        let offset = Vector2I::new(to_iu(dx_mm)?, to_iu(dy_mm)?);
        self.set_preview(&ids, &[], offset)
    }

    /// Draws the items turned and flipped by `turns_json`, then moved by `(dx_mm, dy_mm)`, as
    /// a move shows them after R or F, without touching the board or its revision: what each
    /// turn's `rotate_items` or `flip_items`, then `move_items`, would do. `turns_json` is the
    /// turns and flips in order, such as `[{"rotate": {"degrees": 90, "about": [10, 20]}},
    /// {"flip": {"about": [10, 20]}}]`: a turn in degrees counter-clockwise, a flip left to
    /// right, each about a point in mm.
    pub fn preview_turned(
        &mut self,
        ids_json: &str,
        turns_json: &str,
        dx_mm: f64,
        dy_mm: f64,
    ) -> Result<(), String> {
        let ids = self.moving_ids(ids_json)?;
        let turns = turns_from(turns_json)?;
        let offset = Vector2I::new(to_iu(dx_mm)?, to_iu(dy_mm)?);
        self.set_preview(&ids, &turns, offset)
    }

    /// `[x, y]` in mm: the point F flips the items about during a move that has made
    /// `turns_json` so far, as it is before the move's offset. As `EDIT_TOOL::Flip` has it,
    /// that is the point they were picked up by, `grab`, for a lone item, and the middle of
    /// the box around them for several, and for a lone rectangle, rectangular text box or
    /// table.
    pub fn flip_pivot(
        &self,
        ids_json: &str,
        turns_json: &str,
        (grab_x_mm, grab_y_mm): (f64, f64),
    ) -> Result<[f64; 2], String> {
        let ids = self.moving_ids(ids_json)?;
        if let [one] = ids[..]
            && !lf_board::selection::flips_about_centre(&self.board, &one)
        {
            finite(&[grab_x_mm, grab_y_mm])?;
            return Ok([grab_x_mm, grab_y_mm]);
        }
        let turns = turns_from(turns_json)?;
        // The boxes as the turns so far have the items.
        let turned;
        let board = if turns.is_empty() {
            &self.board
        } else {
            let copies = self
                .board
                .previewed_copies(&ids, &turns, Vector2I::default())
                .map_err(|e| e.to_string())?;
            let mut scratch = self.board.clone();
            scratch.apply_copies(copies);
            turned = scratch;
            &turned
        };
        let inspector = self.scene.inspector(&self.board);
        let boxes = |id: &ItemId| {
            inspector
                .fresh_bounding_box(board, id)
                .map(|[x0, y0, x1, y1]| {
                    Box2I::new(
                        Vector2I::new(x0 as i32, y0 as i32),
                        Vector2I::new((x1 - x0) as i32, (y1 - y0) as i32),
                    )
                })
        };
        let centre = lf_board::selection::selection_center(&ids, &boxes);
        Ok([f64::from(centre.x) / 1e6, f64::from(centre.y) / 1e6])
    }

    /// The items of a move, as the commands of its drop take them.
    fn moving_ids(&self, ids_json: &str) -> Result<Vec<ItemId>, String> {
        let ids = self.ids_from(ids_json)?;
        Ok(lf_board::selection::selection(&self.board, &ids))
    }

    /// IDs from a JSON array of UUIDs or footprint references.
    fn ids_from(&self, ids_json: &str) -> Result<Vec<ItemId>, String> {
        let names: Vec<String> = serde_json::from_str(ids_json)
            .map_err(|e| format!("the items are an array of IDs: {e}"))?;
        names
            .iter()
            .map(|n| crate::inspect::resolve(&self.board, n))
            .collect()
    }

    /// Sets the scene's preview, and says so when the board refuses the move.
    fn set_preview(
        &mut self,
        ids: &[ItemId],
        turns: &[ItemTransform],
        offset: Vector2I,
    ) -> Result<(), String> {
        self.scene
            .set_turned_preview(&self.board, ids, turns, offset);
        self.follow_preview();
        if turns.is_empty() && offset == Vector2I::default() {
            return Ok(());
        }
        match self.scene.preview() {
            Some(p) if p.turns() == turns && ids.iter().all(|id| p.moves(id)) => Ok(()),
            _ => Err("the board can't move these items there".into()),
        }
    }

    /// Ends the preview: the board is drawn as it is. A ghost stays.
    pub fn end_preview(&mut self) {
        if self.scene.preview().is_some_and(|p| p.is_ghost()) {
            return;
        }
        self.scene.clear_preview();
        self.follow_preview();
    }

    /// The layers of the board, copper first, then the technical and user layers, then the
    /// pad, via and track net names.
    pub fn layers(&self) -> Vec<LayerInfo> {
        let table = &self.board.layers;
        let mut ids = table.cu_stack();
        ids.extend(table.tech_and_user_order());
        let swatch = |layer: RenderLayer| {
            let c = self.theme.render_color(layer);
            let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
        };
        let mut list: Vec<LayerInfo> = ids
            .into_iter()
            .map(|id| LayerInfo {
                name: self.display_name(id),
                canonical: id.name(),
                color: swatch(RenderLayer::Board(id)),
                visible: self.mask.layers.contains(id),
            })
            .collect();
        list.extend(NETNAME_LAYERS.iter().map(|(name, layer)| LayerInfo {
            name: (*name).to_string(),
            canonical: (*name).to_string(),
            color: swatch(*layer),
            visible: !self.hidden.contains(*name),
        }));
        list
    }

    /// Shows or hides a layer, by its name or the user's name for it, or one of the net-name
    /// layers by its name in the list.
    pub fn set_layer_visible(&mut self, name: &str, visible: bool) -> Result<(), String> {
        if let Some((name, _)) = NETNAME_LAYERS.iter().find(|(n, _)| *n == name) {
            if visible {
                self.hidden.remove(*name);
            } else {
                self.hidden.insert((*name).to_string());
            }
            self.refresh_mask();
            return Ok(());
        }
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
        let sign = if self.view.from_back { -1.0 } else { 1.0 };
        self.camera.center_iu.0 -= sign * dx_px * self.camera.iu_per_px;
        self.camera.center_iu.1 -= dy_px * self.camera.iu_per_px;
        self.sync_view();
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
        let sign = if self.view.from_back { -1.0 } else { 1.0 };
        self.camera.center_iu.0 += sign * cx * (old - new);
        self.camera.center_iu.1 += cy * (old - new);
        self.camera.iu_per_px = new;
        self.sync_view();
        Ok(())
    }

    /// Fits the board into the viewport: its outline when it has one, else everything the
    /// scene drew. `PCB_BASE_FRAME::GetDocumentExtents` asks `BOARD::ComputeBoundingBox` for
    /// the board edges only, which falls back to every item when there are none.
    pub fn fit(&mut self) {
        let edges = self
            .scene
            .mesh(RenderLayer::Board(PcbLayerId::EDGE_CUTS))
            .and_then(|m| m.bounds());
        let mut bounds: Option<[f64; 4]> = edges;
        if edges.is_none() {
            // Every layer drawn, the text placed on layers of its own included.
            for layer in self.scene.mesh_layers().filter(|l| !l.is_netname()) {
                let Some(b) = self.scene.mesh(layer).and_then(|m| m.bounds()) else {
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
        }
        if let Some(bounds) = bounds {
            let mut camera = Camera::fit(bounds, self.viewport);
            camera.iu_per_px = camera.iu_per_px.clamp(MIN_IU_PER_PX, MAX_IU_PER_PX);
            self.camera = camera;
            self.sync_view();
        }
    }

    /// Fits the view to a box in page millimetres, with the margin [`Replica::fit`] leaves.
    /// The corners may come in either order. A box narrower than [`MIN_BOX_MM`] either way is
    /// widened to it about its middle, so a box round one spot still shows what is round it.
    pub fn show_box(&mut self, x1: f64, y1: f64, x2: f64, y2: f64) -> Result<(), String> {
        finite(&[x1, y1, x2, y2])?;
        let widen = |a: f64, b: f64| {
            let (lo, hi) = (a.min(b), a.max(b));
            let half = (hi - lo).max(MIN_BOX_MM) / 2.0;
            let mid = (lo + hi) / 2.0;
            Ok::<_, String>((to_iu(mid - half)?, to_iu(mid + half)?))
        };
        let (x_min, x_max) = widen(x1, x2)?;
        let (y_min, y_max) = widen(y1, y2)?;
        let bounds = [
            f64::from(x_min),
            f64::from(y_min),
            f64::from(x_max),
            f64::from(y_max),
        ];
        let mut camera = Camera::fit(bounds, self.viewport);
        camera.iu_per_px = camera.iu_per_px.clamp(MIN_IU_PER_PX, MAX_IU_PER_PX);
        self.camera = camera;
        self.sync_view();
        Ok(())
    }

    /// Hides the ratsnest lines of these nets, by name, and shows every other net's. A name
    /// the board lacks is kept and does nothing. Their missing connections still count.
    pub fn set_hidden_nets(&mut self, names: BTreeSet<String>) {
        if names != self.ratsnest.hidden_nets {
            self.ratsnest.hidden_nets = names;
            self.ratsnest_generation += 1;
        }
    }

    /// The canvas pixel a board point (millimetres) is at.
    pub fn to_screen(&self, x_mm: f64, y_mm: f64) -> Result<[f64; 2], String> {
        let at = Vector2I::new(to_iu(x_mm)?, to_iu(y_mm)?);
        let (x, y) = self.view_camera().board_to_screen(at);
        Ok([x + self.viewport.0 / 2.0, y + self.viewport.1 / 2.0])
    }

    /// The name the user gave a layer, as KiCad's layer list shows it, or its canonical name.
    /// The name the layer list gives a layer.
    pub fn display_name(&self, id: PcbLayerId) -> String {
        match self.board.layers.get(id) {
            Some(def) if !def.user_name.is_empty() => def.user_name.clone(),
            _ => self.canonical_name(id),
        }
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
        let [numbers, pads, vias, tracks] =
            NETNAME_LAYERS.map(|(name, _)| !self.hidden.contains(name));
        // The pads' text is switched in the scene, number and name each; the layer shows
        // while either does. The vias' names are switched there too: a blind, buried or micro
        // via shows the copper layers it spans with net names off, as KiCad's does.
        mask.pad_netnames = true;
        mask.via_netnames = true;
        mask.track_netnames = tracks;
        self.mask = mask;
        self.scene.set_pad_text(&self.board, numbers, pads);
        self.scene.set_via_net_names(&self.board, vias);
    }
}

/// The missing connections, by net.
pub fn missing_by_net(connectivity: &Connectivity) -> BTreeMap<NetCode, Vec<Unconnected>> {
    let mut out: BTreeMap<NetCode, Vec<Unconnected>> = BTreeMap::new();
    for line in connectivity.unconnected() {
        out.entry(line.net).or_default().push(*line);
    }
    out
}

/// A millimetre value in board units, with `KiROUND`.
pub(crate) fn to_iu(mm: f64) -> Result<i32, String> {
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

/// The text variables and net settings the board reads after a change to the project: the
/// ones the set gives, or, from a server that gives only the tree, the tree's.
fn project_settings(
    setup: &SetupChanged,
) -> Result<(BTreeMap<String, String>, NetSettings), String> {
    let tree = setup.project.as_ref();
    let variables = match &setup.text_variables {
        Some(variables) => variables.clone(),
        None => match tree.and_then(|t| t.get("text_variables")) {
            None => BTreeMap::new(),
            Some(v) => serde_json::from_value(v.clone()).map_err(|e| {
                format!("the project's text variables must be an object of strings: {e}")
            })?,
        },
    };
    let net_settings = match setup
        .net_settings
        .as_ref()
        .or_else(|| tree.and_then(|t| t.get("net_settings")))
    {
        None => NetSettings::default(),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| format!("the project's net settings must be an object: {e}"))?,
    };
    Ok((variables, net_settings))
}

/// Gives the board the project's net settings when the server's board reads its nets'
/// classes from them, so a via without a drill of its own takes its net class's; otherwise
/// the board reads the classes its own file holds, as the server's does. With no word from
/// the server, a board that carries its own classes (an old board) reads those.
fn give_net_settings(board: &mut Board, net_settings: &NetSettings, project: Option<bool>) {
    if project.unwrap_or(!board.design_settings.net_settings.legacy_loaded) {
        board.set_project_net_settings(net_settings.clone());
    } else {
        board.clear_project_net_settings();
    }
}

/// The keys of `ids`; text that isn't an item ID names no item.
fn item_ids(ids: &[String]) -> HashSet<ItemId> {
    ids.iter().filter_map(|id| Kiid::parse(id)).collect()
}

fn parse_net_settings(json: &str) -> Result<NetSettings, String> {
    if json.trim().is_empty() {
        return Ok(NetSettings::default());
    }
    serde_json::from_str(json).map_err(|e| format!("net settings must be an object: {e}"))
}

fn parse_variables(json: &str) -> Result<BTreeMap<String, String>, String> {
    if json.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    serde_json::from_str(json)
        .map_err(|e| format!("text variables must be an object of strings: {e}"))
}

/// The server's net names, from a JSON array. `None` for an empty string.
fn parse_nets(json: &str) -> Result<Option<Vec<String>>, String> {
    if json.trim().is_empty() {
        return Ok(None);
    }
    serde_json::from_str(json)
        .map(Some)
        .map_err(|e| format!("the nets must be an array of names: {e}"))
}

/// Puts the board's nets in the server's order. A net the server lists that no item names is
/// added, as it still takes a number; one it doesn't list keeps its place after them.
fn put_nets_in_order(board: &mut Board, names: &[String]) {
    let mut old: Vec<Option<NetInfo>> = std::mem::take(&mut board.nets)
        .into_iter()
        .map(Some)
        .collect();
    let mut place: BTreeMap<String, usize> = BTreeMap::new();
    for (i, net) in old.iter().enumerate() {
        if let Some(net) = net {
            place.entry(net.name.clone()).or_insert(i);
        }
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut nets = Vec::with_capacity(names.len().max(old.len()));
    for name in names {
        if name.is_empty() || !seen.insert(name) {
            continue;
        }
        match place.get(name) {
            Some(i) => nets.extend(old[*i].take()),
            None => nets.push(NetInfo::new(name.as_str())),
        }
    }
    nets.extend(old.into_iter().flatten());
    board.nets = nets;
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
pub(crate) fn field_text(board: &Board, fp: &Footprint, name: &str) -> String {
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
