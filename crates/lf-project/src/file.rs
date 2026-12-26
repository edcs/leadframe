// Ported from KiCad: common/settings/json_settings.cpp (JSON_SETTINGS::LoadFromFile, parseAndMigrate, Store, SaveToFile, formatFileContents, eraseKey), common/settings/nested_settings.cpp (NESTED_SETTINGS::LoadFromFile, SaveToFile, refreshParentOriginal, dropFromParentOriginal), common/project/project_file.cpp (PROJECT_FILE::LoadFromFile, Store, SaveToFile), pcbnew/board_design_settings.cpp (BOARD_DESIGN_SETTINGS::LoadFromFile), pcbnew/board.cpp (BOARD::SetProject, the legacy net class move), kicad/kicad_manager_frame.cpp (KICAD_MANAGER_FRAME::CreateNewProject: the project file it saves), kicad/project_template.cpp (EnsureDefaultProjectTemplate: the default template's project file) @ 717864d
// Deliberate differences: the design settings, which KiCad attaches to the project when a board is loaded, are loaded with the project here. A project read with a top-level value that isn't an object is an error (nlohmann would read it and KiCad's first write into it would throw). Comments, which KiCad's parser skips, are a parse error. A stale top-level sheet reference from a project template isn't fixed, as that needs the files beside the project. A new project (no file) asks to be written only once a setting changes, where KiCad's settle leaves its design settings looking changed from the start.
// SPDX-License-Identifier: GPL-3.0-or-later

//! A `.kicad_pro` read as KiCad's `PROJECT_FILE` reads it and written as it writes it.

use lf_board::ProjectSettings;
use lf_board::net_settings::NetSettings;
use serde_json::{Value, json};

use crate::defaults::default_tree;
use crate::json::{self, get_int, kicad_eq, to_kicad_json, update};
use crate::migrate;
use crate::params::{
    BOARD_DESIGN_SETTINGS, COMPONENT_CLASS_SETTINGS, NET_SETTINGS, ROOT, Section, TUNING_PROFILES,
    load_and_store,
};

/// Why a project file couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectError {
    pub message: String,
}

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ProjectError {}

/// The nested settings `PROJECT_FILE` loads, in its order, then the design settings a board
/// attaches.
const NESTED: [&Section; 4] = [
    &NET_SETTINGS,
    &COMPONENT_CLASS_SETTINGS,
    &TUNING_PROFILES,
    &BOARD_DESIGN_SETTINGS,
];

/// A project file: KiCad's settings store (`m_internals`) and the tree it was read from
/// (`m_original`), which a save merges the store over.
#[derive(Debug, Clone)]
pub struct ProjectFile {
    /// The file's name, `<project>.kicad_pro`.
    file_name: String,
    /// The settings as KiCad holds them: what was read, migrated, with every registered
    /// parameter loaded and stored back.
    store: Value,
    /// The tree a save starts from: the file as read, less what migration and loading took out.
    original: Value,
    /// `store` as it was loaded, to tell a change from none.
    loaded: Value,
    defaults: Value,
    future: bool,
    /// A nested section's migration failed, so its settle was skipped and the first save
    /// stores it.
    migration_failed: bool,
    /// KiCad holds BOM settings that never match what it stores (the default's `readOnly` flag
    /// is compared but never written), so every save of this project finds it changed.
    bom_mismatch: bool,
    /// `settings_mut` was called.
    touched: bool,
    /// The board's own design settings were taken, which KiCad's next save stores.
    board_settings_unstored: bool,
    /// The file's `board.design_settings` before the design settings' load changed it, for a
    /// board whose settings are never loaded from the project.
    unloaded_board_original: Option<Value>,
}

/// The project file of KiCad's default project template, as `EnsureDefaultProjectTemplate`
/// writes it.
const DEFAULT_TEMPLATE: &str = "{\n  \"meta\": {\n    \"version\": 1\n  }\n}\n";

/// `<stem>` of `<stem>.kicad_pro`.
fn stem(file_name: &str) -> &str {
    file_name.strip_suffix(".kicad_pro").unwrap_or(file_name)
}

impl ProjectFile {
    /// Reads a project file as `PROJECT_FILE::LoadFromFile` and the design settings'
    /// `LoadFromFile` read it: migrated, with every parameter loaded and stored back.
    pub fn parse(text: &str, file_name: &str) -> Result<ProjectFile, ProjectError> {
        ProjectFile::parse_with(text, file_name, true)
    }

    /// [`ProjectFile::parse`], with the board's design settings loaded when `with_board` holds,
    /// as a board's `BOARD::SetProject` attaches them. A project loaded with no board leaves
    /// them as the file has them.
    fn parse_with(
        text: &str,
        file_name: &str,
        with_board: bool,
    ) -> Result<ProjectFile, ProjectError> {
        let mut doc: Value = serde_json::from_str(text).map_err(|e| ProjectError {
            message: e.to_string(),
        })?;
        if !doc.is_object() {
            return Err(ProjectError {
                message: "a project file holds a JSON object".to_string(),
            });
        }
        let mut original = doc.clone();
        let mut future = false;

        // parseAndMigrate
        let version = json::get(&doc, "meta.version").and_then(get_int);
        if let Some(v) = version {
            if (0..ROOT.schema).contains(&i64::from(v)) {
                if migrate::project(&mut doc) {
                    original = doc.clone();
                }
            } else if i64::from(v) > ROOT.schema {
                future = true;
            }
        }
        // A file whose version can't be read isn't loaded successfully.
        let mut project =
            ProjectFile::load(doc, original, file_name, with_board, version.is_some());
        project.future = future;
        Ok(project)
    }

    /// The rest of `JSON_SETTINGS::LoadFromFile` and `PROJECT_FILE::LoadFromFile`, once the
    /// file is read (or a legacy file migrated) into `doc`, the tree a save starts from being
    /// `original`: every parameter loaded and stored back, the nested settings loaded, and,
    /// when the load succeeded, a top-level sheet for the old single-root format.
    pub(crate) fn load(
        doc: Value,
        mut original: Value,
        file_name: &str,
        with_board: bool,
        success: bool,
    ) -> ProjectFile {
        let defaults = default_tree();
        let (mut migration_failed, mut bom_mismatch) = (false, false);

        // Load, the nested settings, and the settle (`Store`).
        let mut ignored = false;
        let mut store = load_and_store(&ROOT, &doc, &defaults, &defaults, &mut ignored);
        for section in &NESTED[..3] {
            let (failed, bom) = load_nested(section, &mut store, &mut original, &defaults);
            migration_failed |= failed;
            bom_mismatch |= bom;
        }

        // A copy's workspace items and bases live in its local settings.
        for key in ["workspace.items", "workspace.bases"] {
            json::erase(&mut store, key);
            json::erase(&mut original, key);
        }

        // The old single-root format gets a top-level sheet named for the project.
        let sheets_empty = json::get(&store, "schematic.top_level_sheets")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty);
        if success && sheets_empty {
            let name = stem(file_name);
            let sheet = json!([{
                "uuid": crate::lambdas::nil_uuid(),
                "name": name,
                "filename": format!("{name}.kicad_sch"),
            }]);
            if let Some(slot) = json::entry(&mut store, "schematic.top_level_sheets") {
                *slot = sheet;
            }
        }

        let unloaded_board_original = json::get(&original, "board.design_settings").cloned();
        if with_board {
            let (failed, bom) = load_design_settings(&mut store, &mut original, &defaults);
            migration_failed |= failed;
            bom_mismatch |= bom;
        }

        ProjectFile {
            file_name: file_name.to_string(),
            loaded: store.clone(),
            store,
            original,
            defaults,
            future: false,
            migration_failed,
            bom_mismatch,
            touched: false,
            board_settings_unstored: false,
            unloaded_board_original,
        }
    }

    /// The file's name, `<project>.kicad_pro`.
    pub(crate) fn file_name(&self) -> &str {
        &self.file_name
    }

    /// The project KiCad makes for a board with no project file: every setting at its
    /// default.
    pub fn new(file_name: &str) -> ProjectFile {
        let defaults = default_tree();
        ProjectFile {
            file_name: file_name.to_string(),
            store: defaults.clone(),
            original: Value::Null,
            loaded: defaults.clone(),
            defaults,
            future: false,
            migration_failed: false,
            bom_mismatch: false,
            touched: false,
            board_settings_unstored: false,
            unloaded_board_original: None,
        }
    }

    /// The text KiCad's New Project writes for the project `file_name` (`KICAD_MANAGER_FRAME::
    /// CreateNewProject`): the default template's project file (`EnsureDefaultProjectTemplate`)
    /// copied under the new name, loaded into a project of its own with no board
    /// (`SCRATCH_PROJECT`), and saved with `SaveToFile( path, true )`. With no board, the
    /// board's design settings aren't in it; a board editor that opens the board adds them at
    /// its first save.
    pub fn new_project_text(file_name: &str) -> String {
        ProjectFile::parse_with(DEFAULT_TEMPLATE, file_name, false)
            .expect("KiCad's default project template parses")
            .to_text()
    }

    /// The merged, migrated settings tree, as an edit reads it.
    pub fn settings(&self) -> &Value {
        &self.store
    }

    /// The settings tree, for changing it.
    pub fn settings_mut(&mut self) -> &mut Value {
        self.touched = true;
        &mut self.store
    }

    /// Whether the file comes from a newer KiCad, which KiCad reads but never writes.
    pub fn is_future_format(&self) -> bool {
        self.future
    }

    /// What KiCad's `flushToStore` reports at a save: a setting changed, or the load left the
    /// store unsettled (as a file without BOM settings, or a board's own design settings,
    /// does). A save writes the file when this holds and [`ProjectFile::to_text`] differs from
    /// the file's bytes.
    pub fn needs_write(&self) -> bool {
        if self.future {
            return false;
        }
        self.migration_failed || self.bom_mismatch || self.board_settings_unstored || self.changed()
    }

    /// Whether a setting changed since the project was read or last saved, as an edit through
    /// [`ProjectFile::settings_mut`] changes it. Unlike [`ProjectFile::needs_write`], this
    /// holds for a file from a newer KiCad too, which is how a save knows it would write one.
    pub fn changed(&self) -> bool {
        self.touched && !kicad_eq(&self.normalized(), &self.loaded)
    }

    /// `BOARD::SetProject` for a board whose file held net classes (`m_LegacyNetclassesLoaded`,
    /// a board from before KiCad 6): the board's default class, classes and pattern
    /// assignments replace the project's. Explicit assignments and net colours stay. A save
    /// then finds the project changed, as KiCad's does.
    pub fn take_board_net_classes(&mut self, board: &lf_board::design_settings::NetSettings) {
        let mut others: Vec<&lf_board::NetClass> = board.netclasses.iter().collect();
        // `m_netClasses` is a map by name.
        others.sort_by(|a, b| a.name.cmp(&b.name));
        let classes: Vec<Value> = std::iter::once(&board.default_netclass)
            .chain(others)
            .map(crate::lambdas::board_net_class)
            .collect();
        let patterns: Vec<Value> = board
            .netclass_patterns
            .iter()
            .map(|(pattern, class)| json!({"pattern": pattern, "netclass": class}))
            .collect();
        // `SetNetclassPatternAssignment` expands bus patterns and drops exact repeats, as
        // reading them back does.
        let patterns = crate::lambdas::netclass_patterns(
            &Value::Null,
            Some(&Value::Array(patterns)),
            &json!({}),
        );
        let store = self.settings_mut();
        json::set(store, "net_settings.classes", Value::Array(classes));
        json::set(store, "net_settings.netclass_patterns", patterns);
    }

    /// `BOARD::SetProject` for a board whose file held design settings
    /// (`m_LegacyDesignSettingsLoaded`, a board from before KiCad 6): the design settings
    /// aren't loaded from the project (`SetParent( &project, false )`), so a save stores the
    /// board's own over the project's (`NESTED_SETTINGS::SaveToFile`'s shallow update): what
    /// its file set, and the constructor's values for the rest. The settings keep the file name
    /// their constructor gave them, which a load from the project would have dropped. Those
    /// settings were never loaded, so KiCad's next save stores them and finds the project
    /// changed: [`ProjectFile::needs_write`] holds until a save.
    pub fn take_board_design_settings(&mut self, board: &lf_board::LegacyDesignSettings) {
        use lf_board::LayerClass as C;
        let mm = |iu: i32| json::float(f64::from(iu) / crate::params::inv_scale());
        self.board_settings_unstored = true;
        // The design settings' `LoadFromFile` never ran, so the tree a save starts from keeps
        // what it would have converted (the legacy courtyard severities, an older schema's
        // keys). Only its save's clearing of the subtrees it owns applies.
        if let Some(file) = self.unloaded_board_original.take() {
            json::set(&mut self.original, "board.design_settings", file);
            clear_owned_subtrees(&BOARD_DESIGN_SETTINGS, &mut self.original);
        }
        let constructed = json::get(&self.defaults, "board.design_settings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let store = self.settings_mut();
        if let Some(slot) = json::entry(store, "board.design_settings") {
            update(slot, &constructed, false);
        }
        let mut set = |path: &str, value: Value| {
            json::set(store, &format!("board.design_settings.{path}"), value);
        };
        set("meta.filename", json!("board_design_settings.json"));
        set("rules.min_clearance", mm(board.min_clearance));
        set("rules.min_track_width", mm(board.track_min_width));
        set(
            "rules.min_via_annular_width",
            mm(board.vias_min_annular_width),
        );
        set("rules.min_via_diameter", mm(board.vias_min_size));
        set(
            "rules.min_through_hole_diameter",
            mm(board.min_through_drill),
        );
        set("rules.min_microvia_diameter", mm(board.micro_vias_min_size));
        set("rules.min_microvia_drill", mm(board.micro_vias_min_drill));
        set("rules.min_hole_to_hole", mm(board.hole_to_hole_min));
        set(
            "rules.min_copper_edge_clearance",
            mm(board.copper_edge_clearance),
        );
        set("rules.max_error", mm(board.max_error));
        if let Some(clearance) = board.zone_clearance {
            set("defaults.zones.min_clearance", mm(clearance));
        }
        // `PCB_PARSER`'s lists hold the net class's slot first; the lambdas store them as
        // they are, through `IUTomm`.
        let iu_mm = |iu: i32| json::float(crate::params::iu_to_mm(i64::from(iu)));
        set(
            "track_widths",
            Value::Array(board.track_width_list.iter().map(|w| iu_mm(*w)).collect()),
        );
        set(
            "via_dimensions",
            Value::Array(
                board
                    .vias_dimensions_list
                    .iter()
                    .map(|(diameter, drill)| {
                        json!({"diameter": iu_mm(*diameter), "drill": iu_mm(*drill)})
                    })
                    .collect(),
            ),
        );
        set(
            "diff_pair_dimensions",
            Value::Array(
                board
                    .diff_pair_dimensions_list
                    .iter()
                    .map(|(width, gap, via_gap)| {
                        json!({"width": iu_mm(*width), "gap": iu_mm(*gap), "via_gap": iu_mm(*via_gap)})
                    })
                    .collect(),
            ),
        );
        for (class, name) in [
            (C::Silk, "silk"),
            (C::Copper, "copper"),
            (C::Fab, "fab"),
            (C::Others, "other"),
        ] {
            let i = class as usize;
            set(
                &format!("defaults.{name}_line_width"),
                mm(board.line_thickness[i]),
            );
            set(
                &format!("defaults.{name}_text_size_h"),
                mm(board.text_size[i].0),
            );
            set(
                &format!("defaults.{name}_text_size_v"),
                mm(board.text_size[i].1),
            );
            set(
                &format!("defaults.{name}_text_thickness"),
                mm(board.text_thickness[i]),
            );
            set(
                &format!("defaults.{name}_text_italic"),
                json!(board.text_italic[i]),
            );
            set(
                &format!("defaults.{name}_text_upright"),
                json!(board.text_upright[i]),
            );
        }
        set(
            "defaults.board_outline_line_width",
            mm(board.line_thickness[C::Edges as usize]),
        );
        set(
            "defaults.courtyard_line_width",
            mm(board.line_thickness[C::Courtyard as usize]),
        );
        set(
            "defaults.dimension_units",
            json!(board.dimension_units_mode),
        );
        set(
            "defaults.dimension_precision",
            json!(board.dimension_precision),
        );
    }

    /// The text KiCad's `SaveToFile` writes: the file as read, with the settings merged over
    /// it.
    pub fn to_text(&self) -> String {
        let store = self.stored();
        let mut out = if self.original.is_object() {
            self.original.clone()
        } else {
            json!({})
        };
        for param in ROOT.params.iter().filter(|p| p.clear_unknown) {
            if let Some(slot) = json::entry(&mut out, param.path) {
                *slot = json!({});
            }
        }
        if let Value::Object(map) = &store {
            update(&mut out, map, true);
        }
        to_kicad_json(&out)
    }

    /// Records that the text from [`ProjectFile::to_text`] was written, so the next
    /// [`ProjectFile::needs_write`] compares with it, as KiCad's next save compares with the
    /// store its last save wrote. The tree a save starts from stays the file as read, as KiCad's
    /// does.
    pub fn saved(&mut self) {
        if self.future {
            return;
        }
        self.store = self.stored();
        self.loaded = self.store.clone();
        self.touched = false;
        self.migration_failed = false;
        self.board_settings_unstored = false;
    }

    /// The store a save writes: normalized after an edit, named for the file.
    fn stored(&self) -> Value {
        let mut store = if self.touched {
            self.normalized()
        } else {
            self.store.clone()
        };
        json::set(
            &mut store,
            "meta.filename",
            json!(format!("{}.kicad_pro", stem(&self.file_name))),
        );
        store
    }

    /// What a board reads from the project.
    pub fn view(&self) -> ProjectSettings {
        let text_variables = json::get(&self.store, "text_variables")
            .and_then(Value::as_object)
            .map(|vars| {
                vars.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let net_settings = json::get(&self.store, "net_settings")
            .map(NetSettings::from_json)
            .unwrap_or_default();
        let get = |path: &str| json::get(&self.store, path).cloned().unwrap_or(Value::Null);
        ProjectSettings {
            text_variables,
            net_classes: net_settings.classes.clone(),
            design_rules: get("board.design_settings.rules"),
            design_defaults: get("board.design_settings.defaults"),
            net_settings,
        }
    }

    /// The store with every parameter loaded from it and stored back, as an edit made
    /// through KiCad's settings objects would leave it.
    fn normalized(&self) -> Value {
        let mut ignored = false;
        let mut store = load_and_store(
            &ROOT,
            &self.store,
            &self.loaded,
            &self.defaults,
            &mut ignored,
        );
        for section in NESTED {
            let input = json::get(&store, section.path)
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            let current = json::get(&self.loaded, section.path)
                .cloned()
                .unwrap_or(Value::Null);
            let defaults = json::get(&self.defaults, section.path)
                .cloned()
                .unwrap_or(Value::Null);
            let stored = load_and_store(section, &input, &current, &defaults, &mut ignored);
            merge_into_parent(&mut store, section.path, &stored);
        }
        store
    }
}

/// `( *m_parent->m_internals )[m_path].update( *m_internals )`: a shallow merge.
fn merge_into_parent(store: &mut Value, path: &str, nested: &Value) {
    let Value::Object(map) = nested else { return };
    if let Some(slot) = json::entry(store, path)
        && (slot.is_object() || slot.is_null())
    {
        update(slot, map, false);
    }
}

/// `NESTED_SETTINGS::LoadFromFile` for `section`, with its settle into the parent. Returns
/// whether its migration failed (so the settle is skipped and the next save stores it), and
/// whether its BOM settings can never match their store.
fn load_nested(
    section: &Section,
    store: &mut Value,
    original: &mut Value,
    defaults: &Value,
) -> (bool, bool) {
    let mut internals = json!({});
    let mut success = false;
    if let Some(v) = json::get(store, section.path).filter(|v| v.is_object()) {
        internals = v.clone();
        success = true;
    }
    let mut migration_failed = false;
    if success
        && let Some(version) = json::get(&internals, "meta.version").and_then(get_int)
        && (0..section.schema).contains(&i64::from(version))
    {
        let migrated = match section.path {
            "net_settings" => migrate::net_settings(&mut internals),
            "component_class_settings" => migrate::component_class_settings(&mut internals),
            "tuning_profiles" => migrate::tuning_profiles(&mut internals),
            _ => migrate::board_design_settings(&mut internals),
        };
        if migrated {
            // refreshParentOriginal
            if json::contains(original, section.path) {
                json::set(original, section.path, internals.clone());
            }
        } else {
            migration_failed = true;
        }
    }

    let current = json::get(defaults, section.path)
        .cloned()
        .unwrap_or(Value::Null);
    let mut bom_mismatch = false;
    let stored = load_and_store(section, &internals, &current, &current, &mut bom_mismatch);

    // The settle (`SaveToFile( force )`), or the first save's store after a failed migration.
    clear_owned_subtrees(section, original);
    merge_into_parent(store, section.path, &stored);
    (migration_failed, bom_mismatch)
}

/// `NESTED_SETTINGS::SaveToFile`'s clearing, in the tree a save starts from, of each subtree a
/// parameter of `section` owns (`ClearUnknownKeys`), so the merge leaves only what it stores.
fn clear_owned_subtrees(section: &Section, original: &mut Value) {
    for param in section.params.iter().filter(|p| p.clear_unknown) {
        let path = format!("{}.{}", section.path, param.path);
        if json::contains(original, &path) {
            json::set(original, &path, json!({}));
        }
    }
}

/// `BOARD_DESIGN_SETTINGS::LoadFromFile`: the legacy courtyard severities translated in the
/// parent, the nested load, and the keys the load converted dropped from the original.
fn load_design_settings(store: &mut Value, original: &mut Value, defaults: &Value) -> (bool, bool) {
    if let Some(Value::Object(severities)) =
        json::get_mut(store, "board.design_settings.rule_severities")
    {
        for (legacy, key) in [
            ("legacy_no_courtyard_defined", "missing_courtyard"),
            ("legacy_courtyards_overlap", "courtyards_overlap"),
        ] {
            let Some(v) = severities.get(legacy) else {
                continue;
            };
            let Some(b) = v.as_bool() else { break };
            severities.insert(key.into(), json!(if b { "error" } else { "ignore" }));
        }
    }

    let unsettled = load_nested(&BOARD_DESIGN_SETTINGS, store, original, defaults);

    for key in [
        "legacy_no_courtyard_defined",
        "legacy_courtyards_overlap",
        "hole_near_hole",
    ] {
        json::erase(
            original,
            &format!("board.design_settings.rule_severities.{key}"),
        );
    }
    // A 5.1 import wrote these without a separator. Nothing reads them.
    for key in [
        "rule_severitieslegacy_no_courtyard_defined",
        "rule_severitieslegacy_courtyards_overlap",
    ] {
        if let Some(Value::Object(bds)) = json::get_mut(store, "board.design_settings") {
            bds.remove(key);
        }
        if let Some(Value::Object(bds)) = json::get_mut(original, "board.design_settings") {
            bds.remove(key);
        }
    }
    unsettled
}
