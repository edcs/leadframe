// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reference edits: pairs of boards KiCad saved before and after an edit, in
//! `corpus/edits/<name>/`, with the edit as KiCad's API requests and as Leadframe commands
//! (`edit.toml`). `cargo xtask kicad-refs` makes the boards; [`check_pair`] replays the
//! Leadframe side and compares.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::Path;

use anyhow::{Context, bail};
use lf_api::{Envelope, Workspace};
use lf_commit::Origin;
use serde_json::Value;

use crate::compare::{Outcome, diff, head_path};

/// One reference edit.
#[derive(Debug, Clone)]
pub struct EditPair {
    /// The pair's directory name under `corpus/edits`.
    pub name: String,
    /// The board KiCad opened, relative to the workspace.
    pub source: String,
    /// The KiCad package that made `before` and `after`.
    pub kicad_build: String,
    /// The edit as KiCad API requests, in protobuf JSON.
    pub kicad: Vec<Value>,
    /// The edit as Leadframe commands, each an envelope as the public interface takes it.
    /// Empty when the edit has no command yet and a test of its own replays it on the board
    /// model; [`check_pair`] refuses such a pair.
    pub leadframe: Vec<Value>,
    pub new_ids: NewIds,
    /// Which KiCad made the pair: the headless server or the GUI board editor.
    pub driver: Driver,
    /// What the replay is compared with.
    pub compare: Compare,
    /// The Leadframe command the pair waits for (`pending` in `edit.toml`), when Leadframe
    /// can't make the edit yet. [`check_pair`] skips the pair, with a message, while the
    /// command doesn't exist, and fails once it does.
    pub pending: Option<String>,
}

/// The KiCad that runs a pair's `kicad` steps (`driver` in `edit.toml`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// `kicad-cli api-server`: protobuf requests only.
    Headless,
    /// The board editor under Xvfb, with the API on: requests, `select` and `action` steps,
    /// and the steps that give the editor input as a person would (keys, clicks, menus).
    Gui,
}

/// What a pair compares (`compare` in `edit.toml`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    /// The board saved after the edit, `after.kicad_pcb`.
    Board,
    /// The text KiCad's `SaveSelectionToString` gives for the selection, `copy.txt`, against
    /// the `text` of the last Leadframe command's result (`copy_items`).
    Copy,
    /// The footprints KiCad's chooser lists for a query, `results.txt` (a `save_chooser`
    /// step's file), against the `items` of the last Leadframe command's result
    /// (`search_footprints`), by lib id in order. Leadframe reads the libraries the harness's
    /// KiCad reads: the global table of `xtask/kicad-gui-config`, with the stock library of the
    /// installed `kicad-nightly`, or the folder `LEADFRAME_FOOTPRINT_DIR` names. Without either
    /// the pair is skipped, with a message.
    Search,
    /// The board and the project saved after the edit, `after.kicad_pcb` and `after.kicad_pro`.
    /// kicad-refs opens the source as `before.kicad_pcb` with its project as
    /// `before.kicad_pro`, so KiCad's project is named as the replay's, and keeps the project
    /// KiCad saves beside the board. The replay runs on copies of `before.kicad_pcb` and
    /// `before.kicad_pro`, ends with a `save`, and compares both files byte for byte.
    Project,
}

impl Driver {
    /// The `driver` key of an edit file, `"headless"` when it is left out.
    pub fn of(edit: &Value) -> anyhow::Result<Driver> {
        match edit.get("driver").map(|d| d.as_str()) {
            None | Some(Some("headless")) => Ok(Driver::Headless),
            Some(Some("gui")) => Ok(Driver::Gui),
            Some(other) => bail!("`driver` is {other:?}; it is \"headless\" or \"gui\""),
        }
    }
}

impl Compare {
    /// The `compare` key of an edit file, `"board"` when it is left out.
    pub fn of(edit: &Value) -> anyhow::Result<Compare> {
        match edit.get("compare").map(|d| d.as_str()) {
            None | Some(Some("board")) => Ok(Compare::Board),
            Some(Some("copy")) => Ok(Compare::Copy),
            Some(Some("search")) => Ok(Compare::Search),
            Some(Some("project")) => Ok(Compare::Project),
            Some(other) => {
                bail!(
                    "`compare` is {other:?}; it is \"board\", \"copy\", \"search\" or \"project\""
                )
            }
        }
    }
}

/// Checks that `driver` can run every step and make what `compare` needs.
pub fn check_steps(steps: &[Value], driver: Driver, compare: Compare) -> anyhow::Result<()> {
    for step in steps {
        if !matches!(Step::of(step)?, Step::Request(_)) && driver == Driver::Headless {
            bail!("the headless server can't run {step}: give the pair `driver = \"gui\"`");
        }
    }
    if compare == Compare::Copy && driver == Driver::Headless {
        bail!("only the GUI can copy a selection: give the pair `driver = \"gui\"`");
    }
    if compare == Compare::Search {
        if driver == Driver::Headless {
            bail!("only the GUI has the footprint chooser: give the pair `driver = \"gui\"`");
        }
        let files: Vec<&str> = steps
            .iter()
            .filter_map(|step| match Step::of(step) {
                Ok(Step::SaveChooser { file, .. }) => Some(file),
                _ => None,
            })
            .collect();
        if files != [SEARCH_RESULTS] {
            bail!(
                "a `compare = \"search\"` pair has one `save_chooser` step, whose file is \
                 {SEARCH_RESULTS:?}"
            );
        }
    }
    Ok(())
}

/// One `kicad` step of an edit file.
#[derive(Debug, Clone, PartialEq)]
pub enum Step<'a> {
    /// `{ select = ["<uuid>", ...] }`: the editor's selection becomes these items.
    Select(Vec<&'a str>),
    /// `{ action = "pcbnew.InteractiveEdit.rotateCcw" }`: the editor runs this action.
    Action(&'a str),
    /// `{ key = "shift+r" }`: a key pressed on the editor's display, by its X keysym name, with
    /// any of the modifiers `ctrl`, `shift` and `alt` held. An action just before it may leave a
    /// tool running, such as duplicate's move, for the key to end.
    Key(&'a str),
    /// `{ type = "2.54" }`: text typed on the editor's display, into whatever has the focus.
    Type(&'a str),
    /// `{ window = "Move Item" }`: waits for the editor to show a window whose title holds
    /// this, and looks for the widgets of the steps after it there first.
    Window(&'a str),
    /// `{ window_gone = "Footprint Chooser" }`: waits for the editor to show no window whose
    /// title holds this, for input that must reach the editor once a dialog has closed.
    WindowGone(&'a str),
    /// `{ click = "OK" }`: clicks the widget with this name, such as a button's label. `role`
    /// narrows it to one kind of widget (`push button`, `menu item`, `table cell`...), and
    /// `button = "right"` clicks with the right button. `offset = [dx, dy]` clicks that many
    /// pixels right of and below the widget's middle instead, for a control KiCad draws that
    /// isn't on the accessibility bus, such as a grid under its label.
    Click {
        name: &'a str,
        role: Option<&'a str>,
        right: bool,
        offset: (i32, i32),
    },
    /// `{ click_after = "Filter items by net:", role = "panel" }`: clicks the first widget with
    /// the role `role` from the widget with this name (its label) on, for a control with no name
    /// of its own, such as KiCad's net picker.
    ClickAfter { label: &'a str, role: &'a str },
    /// `{ click_canvas = [0.5, 0.5] }`: clicks the editor's canvas at a point given as fractions
    /// of its width and height from its top left corner, `[0.5, 0.5]` being the middle;
    /// `button = "right"` clicks with the right button.
    ClickCanvas { x: f64, y: f64, right: bool },
    /// `{ fill = "Move X:", text = "2.54" }`: replaces the text of the first text box after the
    /// widget with this name (its label) with `text`. `skip = n` passes over the first `n` text
    /// boxes, for a row of boxes that only its first label names.
    Fill {
        label: &'a str,
        text: &'a str,
        skip: usize,
    },
    /// `{ check = "Use polar coordinates", value = false }`: ticks or unticks a check box, or
    /// selects a radio button (`value = true`).
    Check { name: &'a str, value: bool },
    /// `{ choose = "Track width:", item = "..." }`: picks `item` in the first drop-down list
    /// after the widget with this name (its label).
    Choose { label: &'a str, item: &'a str },
    /// `{ menu = ["Edit", "Edit Track & Via Properties..."] }`: a menu bar item, then each item
    /// of the menus it opens.
    Menu(Vec<&'a str>),
    /// `{ clipboard = "clip.txt" }`: the text of this file, beside `edit.toml`, goes on the
    /// display's clipboard for the editor to paste.
    Clipboard(&'a str),
    /// `{ save_table = "Changes to be applied:", file = "changes.txt" }`: writes the cells of
    /// the table after the widget with this name (its label), one per line in the table's order,
    /// to `file` beside `edit.toml`, for a test to compare with Leadframe's answer.
    SaveTable { label: &'a str, file: &'a str },
    /// `{ save_widgets = "Board Setup", file = "shown.txt" }`: writes what the window whose title
    /// holds this shows, widget by widget in tree order, one per line, to `file` beside the step's
    /// file: each label, text box, drop-down list, check box and radio button on the screen, with
    /// its role, its name and its text or state
    /// ([`ShownWidget::line`](crate::setup_checks::ShownWidget::line)), for a test to compare
    /// with what Leadframe set.
    SaveWidgets { window: &'a str, file: &'a str },
    /// `{ save_chooser = "0603", rows = 10, file = "results.txt" }`: writes the first `rows`
    /// footprints the footprint chooser lists for the query (all of them if it lists fewer), as `Lib:Name`, one per line, to
    /// `file` beside `edit.toml`. The chooser's cells have no names on the accessibility bus,
    /// so each footprint is picked in turn and read from the place tool's selection.
    SaveChooser {
        query: &'a str,
        rows: usize,
        file: &'a str,
    },
    /// A protobuf request, with its `"@type"`.
    Request(&'a Value),
}

impl<'a> Step<'a> {
    pub fn of(step: &'a Value) -> anyhow::Result<Step<'a>> {
        let object = step.as_object();
        // The step's keys must be `main` and those of `extra` only.
        let only = |main: &str, extra: &[&str]| -> anyhow::Result<()> {
            let stray: Vec<&String> = object
                .into_iter()
                .flatten()
                .map(|(k, _)| k)
                .filter(|k| k.as_str() != main && !extra.contains(&k.as_str()))
                .collect();
            if !stray.is_empty() {
                bail!("a `{main}` step has no key {stray:?}: {step}");
            }
            Ok(())
        };
        let string = |key: &str, what: &str| -> anyhow::Result<&'a str> {
            step.get(key)
                .and_then(Value::as_str)
                .with_context(|| format!("`{key}` is {what}: {step}"))
        };
        let names = |key: &str, what: &str| -> anyhow::Result<Vec<&'a str>> {
            step.get(key)
                .and_then(Value::as_array)
                .filter(|v| !v.is_empty())
                .with_context(|| format!("`{key}` is a list of {what}: {step}"))?
                .iter()
                .map(|v| {
                    v.as_str()
                        .with_context(|| format!("`{key}` is a list of {what}"))
                })
                .collect()
        };
        let has = |key: &str| step.get(key).is_some();
        let right_button = || -> anyhow::Result<bool> {
            match step.get("button").map(Value::as_str) {
                None | Some(Some("left")) => Ok(false),
                Some(Some("right")) => Ok(true),
                Some(_) => bail!("`button` is \"left\" or \"right\": {step}"),
            }
        };
        // A request's own fields may share a step's key, such as `type`.
        if step.get("@type").and_then(Value::as_str).is_some() {
            Ok(Step::Request(step))
        } else if has("select") {
            only("select", &[])?;
            Ok(Step::Select(names("select", "UUIDs")?))
        } else if has("action") {
            only("action", &[])?;
            Ok(Step::Action(string("action", "an action's name")?))
        } else if has("key") {
            only("key", &[])?;
            Ok(Step::Key(string(
                "key",
                "an X keysym name with any modifiers, such as \"shift+r\"",
            )?))
        } else if has("type") {
            only("type", &[])?;
            Ok(Step::Type(string("type", "the text to type")?))
        } else if has("window") {
            only("window", &[])?;
            Ok(Step::Window(string("window", "part of a window's title")?))
        } else if has("window_gone") {
            only("window_gone", &[])?;
            Ok(Step::WindowGone(string(
                "window_gone",
                "part of a window's title",
            )?))
        } else if has("click") {
            only("click", &["role", "button", "offset"])?;
            let right = right_button()?;
            let role = match step.get("role") {
                None => None,
                Some(_) => Some(string("role", "a widget's role")?),
            };
            let offset = match step.get("offset") {
                None => (0, 0),
                Some(v) => {
                    let pixels: Vec<i32> = v
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64)
                        .filter_map(|p| i32::try_from(p).ok())
                        .collect();
                    let [dx, dy] = pixels[..] else {
                        bail!("`offset` is two whole numbers of pixels, such as [20, 60]: {step}");
                    };
                    (dx, dy)
                }
            };
            Ok(Step::Click {
                name: string("click", "a widget's name")?,
                role,
                right,
                offset,
            })
        } else if has("click_after") {
            only("click_after", &["role"])?;
            Ok(Step::ClickAfter {
                label: string("click_after", "a label's text")?,
                role: string("role", "the role of the widget to click")?,
            })
        } else if has("click_canvas") {
            only("click_canvas", &["button"])?;
            let fractions: Vec<f64> = step
                .get("click_canvas")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_f64)
                .filter(|f| (0.0..=1.0).contains(f))
                .collect();
            let [fx, fy] = fractions[..] else {
                bail!("`click_canvas` is two fractions of the canvas, such as [0.5, 0.5]: {step}");
            };
            Ok(Step::ClickCanvas {
                x: fx,
                y: fy,
                right: right_button()?,
            })
        } else if has("fill") {
            only("fill", &["text", "skip"])?;
            let skip = match step.get("skip") {
                None => 0,
                Some(v) => v
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .with_context(|| format!("`skip` is a whole number of text boxes: {step}"))?,
            };
            Ok(Step::Fill {
                label: string("fill", "a label's text")?,
                text: string("text", "the text to fill in")?,
                skip,
            })
        } else if has("check") {
            only("check", &["value"])?;
            Ok(Step::Check {
                name: string("check", "a check box's or radio button's label")?,
                value: step
                    .get("value")
                    .and_then(Value::as_bool)
                    .with_context(|| format!("`value` is true or false: {step}"))?,
            })
        } else if has("choose") {
            only("choose", &["item"])?;
            Ok(Step::Choose {
                label: string("choose", "a label's text")?,
                item: string("item", "the item to pick")?,
            })
        } else if has("menu") {
            only("menu", &[])?;
            Ok(Step::Menu(names("menu", "menu items")?))
        } else if has("clipboard") {
            only("clipboard", &[])?;
            Ok(Step::Clipboard(string(
                "clipboard",
                "a file beside edit.toml",
            )?))
        } else if has("save_table") {
            only("save_table", &["file"])?;
            Ok(Step::SaveTable {
                label: string("save_table", "a label's text")?,
                file: string("file", "a file beside edit.toml")?,
            })
        } else if has("save_widgets") {
            only("save_widgets", &["file"])?;
            Ok(Step::SaveWidgets {
                window: string("save_widgets", "part of a window's title")?,
                file: string("file", "a file beside the step's file")?,
            })
        } else if has("save_chooser") {
            only("save_chooser", &["rows", "file"])?;
            Ok(Step::SaveChooser {
                query: string("save_chooser", "the text to search for")?,
                rows: step
                    .get("rows")
                    .and_then(Value::as_u64)
                    .filter(|n| *n > 0)
                    .with_context(|| format!("`rows` is a number above 0: {step}"))?
                    as usize,
                file: string("file", "a file beside edit.toml")?,
            })
        } else {
            bail!(
                "a kicad step is a request with an \"@type\", or one of `select`, `action`, \
                 `key`, `type`, `window`, `window_gone`, `click`, `click_after`, `click_canvas`, `fill`, \
                 `check`, `choose`, `menu`, `clipboard`, `save_table`, `save_widgets` and \
                 `save_chooser`: {step}"
            )
        }
    }

    /// Whether the step edits through the board editor itself (an action, or input a person
    /// would give it), rather than through the API.
    pub fn is_editor_input(&self) -> bool {
        !matches!(
            self,
            Step::Select(_)
                | Step::Request(_)
                | Step::Window(_)
                | Step::WindowGone(_)
                | Step::Clipboard(_)
                | Step::SaveTable { .. }
                | Step::SaveWidgets { .. }
                | Step::SaveChooser { .. }
        )
    }
}

/// How the items an edit adds are matched up, since each side makes up its own UUIDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewIds {
    /// The edit adds nothing.
    None,
    /// The UUIDs that are new in Leadframe's save are renamed, in file order, to those new
    /// in KiCad's.
    InOrder,
}

/// Why a pair's replay doesn't give KiCad's `after`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairMismatch {
    pub pair: String,
    pub detail: String,
}

impl fmt::Display for PairMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.pair, self.detail)
    }
}

impl std::error::Error for PairMismatch {}

/// The pairs in `<corpus>/edits`, by name.
pub fn load_pairs(corpus: &Path) -> anyhow::Result<Vec<EditPair>> {
    let edits = corpus.join("edits");
    let mut pairs = Vec::new();
    for entry in fs::read_dir(&edits).with_context(|| format!("reading {}", edits.display()))? {
        let dir = entry?.path();
        let file = dir.join("edit.toml");
        if !file.is_file() {
            continue;
        }
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        pairs.push(parse_pair(name, &file).with_context(|| format!("{}", file.display()))?);
    }
    pairs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(pairs)
}

fn parse_pair(name: String, file: &Path) -> anyhow::Result<EditPair> {
    let text = fs::read_to_string(file)?;
    let edit: toml::Value = toml::from_str(&text)?;
    let edit = serde_json::to_value(edit)?;
    let string = |key: &str| -> anyhow::Result<String> {
        match edit.get(key).and_then(Value::as_str) {
            Some(s) => Ok(s.to_string()),
            None if key == "kicad_build" => {
                bail!("no `kicad_build`: run `cargo xtask kicad-refs --only {name}`")
            }
            None => bail!("no `{key}`"),
        }
    };
    let list = |key: &str| -> anyhow::Result<Vec<Value>> {
        match edit.get(key).and_then(Value::as_array) {
            Some(items) if !items.is_empty() => Ok(items.clone()),
            _ => bail!("no `{key}` list"),
        }
    };
    // A pair may leave out its Leadframe commands while the edit has none yet.
    let leadframe = match edit.get("leadframe") {
        None => Vec::new(),
        Some(_) => list("leadframe")?,
    };
    let new_ids = match string("new_ids")?.as_str() {
        "none" => NewIds::None,
        "in_order" => NewIds::InOrder,
        other => bail!("`new_ids` is {other:?}; it is \"none\" or \"in_order\""),
    };
    let driver = Driver::of(&edit)?;
    let compare = Compare::of(&edit)?;
    let kicad = list("kicad")?;
    check_steps(&kicad, driver, compare)?;
    let pending = match edit.get("pending") {
        None => None,
        Some(Value::String(command)) => Some(command.clone()),
        Some(other) => bail!("`pending` is {other}; it is the name of a Leadframe command"),
    };
    Ok(EditPair {
        source: string("source")?,
        kicad_build: string("kicad_build")?,
        kicad,
        leadframe,
        new_ids,
        driver,
        compare,
        pending,
        name,
    })
}

/// Opens `before`, runs the Leadframe commands through `lf_api::Workspace`, saves to text, and
/// compares with `after` using the save comparison the corpus tests use. Items the edit added
/// are matched in order and their UUIDs renamed to KiCad's before comparing.
pub fn check_pair(dir: &Path, pair: &EditPair) -> Result<(), PairMismatch> {
    let mismatch = |detail: String| PairMismatch {
        pair: pair.name.clone(),
        detail,
    };
    let read = |file: &str| {
        fs::read_to_string(dir.join(file)).map_err(|e| mismatch(format!("reading {file}: {e}")))
    };
    if let Some(command) = &pair.pending {
        if lf_api::schema::commands()
            .iter()
            .any(|c| &c.name == command)
        {
            return Err(mismatch(format!(
                "the pair waits for `{command}`, which exists now: give it its `leadframe` \
                 commands and drop `pending`"
            )));
        }
        println!("{}: skipped: it waits for `{command}`", pair.name);
        return Ok(());
    }
    if pair.leadframe.is_empty() {
        return Err(mismatch(
            "the pair has no `leadframe` commands to replay".to_string(),
        ));
    }
    let before = read("before.kicad_pcb")?;
    let after = read(match pair.compare {
        Compare::Board | Compare::Project => "after.kicad_pcb",
        Compare::Copy => "copy.txt",
        Compare::Search => SEARCH_RESULTS,
    })?;

    // A project pair saves, so it runs on copies of `before`.
    let copies = match pair.compare {
        Compare::Project => {
            let scratch = crate::scratch::scratch_dir(&format!("edit-pair-{}", pair.name));
            for file in ["before.kicad_pcb", "before.kicad_pro"] {
                fs::copy(dir.join(file), scratch.join(file))
                    .map_err(|e| mismatch(format!("copying {file}: {e}")))?;
            }
            Some(scratch)
        }
        _ => None,
    };
    let mut workspace = Workspace::new(copies.as_deref().unwrap_or(dir));
    // A search, or a footprint placed or exchanged from a library, reads the libraries KiCad
    // read.
    let places = pair.leadframe.iter().any(|c| {
        matches!(
            c.get("command").and_then(Value::as_str),
            Some("place_footprint" | "exchange_footprints")
        )
    });
    if pair.compare == Compare::Search || places {
        match crate::footprints::harness_libraries() {
            Ok(libraries) => workspace.set_libraries(libraries),
            Err(why) => {
                println!("{}: skipped: {why}", pair.name);
                return Ok(());
            }
        }
    }
    let mut ours_before = String::new();
    let mut last = Value::Null;
    let open = serde_json::json!({"command": "open_board", "path": "before.kicad_pcb"});
    for (step, command) in std::iter::once(&open).chain(&pair.leadframe).enumerate() {
        let command = &inline_files(dir, command).map_err(|e| mismatch(format!("{e:#}")))?;
        let envelope: Envelope = serde_json::from_value(command.clone())
            .map_err(|e| mismatch(format!("command {step} ({command}): {e}")))?;
        (last, _) = workspace
            .execute(envelope, Origin::Server)
            .map_err(|e| mismatch(format!("command {step} ({command}) failed: {e:?}")))?;
        if step == 0 {
            ours_before = lf_pcb_io::save_board(&workspace.documents()[0].board)
                .map_err(|e| mismatch(format!("saving before the edit: {e}")))?;
        }
    }
    if pair.compare == Compare::Search {
        let ours: Vec<&str> = last
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| mismatch(format!("the last command's result has no `items`: {last}")))?
            .iter()
            .filter_map(|item| item.get("lib_id").and_then(Value::as_str))
            .collect();
        let ours = ours.join("\n") + "\n";
        return compare_text(&after, &ours, "the footprints found differ").map_err(mismatch);
    }
    if pair.compare == Compare::Copy {
        let ours = last
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| mismatch(format!("the last command's result has no `text`: {last}")))?;
        return compare_text(&after, ours, "the copied text differs").map_err(mismatch);
    }
    if let Some(copies) = &copies {
        let save = serde_json::json!({"command": "save"});
        let envelope: Envelope =
            serde_json::from_value(save).map_err(|e| mismatch(format!("save: {e}")))?;
        workspace
            .execute(envelope, Origin::Server)
            .map_err(|e| mismatch(format!("the save failed: {e:?}")))?;
        let kicad = read("after.kicad_pro")?;
        let ours = fs::read_to_string(copies.join("before.kicad_pro"))
            .map_err(|e| mismatch(format!("reading Leadframe's saved project: {e}")))?;
        compare_text(&kicad, &ours, "the saved project differs").map_err(mismatch)?;
    }
    let board = &workspace.documents()[0].board;
    let mut ours = lf_pcb_io::save_board(board).map_err(|e| mismatch(format!("saving: {e}")))?;
    if pair.new_ids == NewIds::InOrder {
        let renamed = rename_new_ids(&before, &after, &ours_before, &ours).map_err(mismatch)?;
        ours = resort(&renamed).map_err(mismatch)?;
    }
    match diff(&after, &ours) {
        Outcome::Fail {
            first_diff_line,
            expected,
            actual,
        } => Err(mismatch(format!(
            "first difference at line {first_diff_line} ({})\n--- KiCad\n{expected}--- Leadframe\n{actual}",
            head_path(&after, first_diff_line)
        ))),
        _ => Ok(()),
    }
}

/// The file a `compare = "search"` pair's `save_chooser` step writes.
pub const SEARCH_RESULTS: &str = "results.txt";
/// `command` with each table that is only `{ file = "<name>" }` replaced by the text of that
/// file, a path from the pair's directory `dir`: a long text, such as what a paste is given,
/// lives in a file of its own, which a `clipboard` step can share.
pub fn inline_files(dir: &Path, command: &Value) -> anyhow::Result<Value> {
    Ok(match command {
        Value::Object(fields) => {
            if let (1, Some(Value::String(name))) = (fields.len(), fields.get("file")) {
                let path = dir.join(name);
                Value::String(
                    fs::read_to_string(&path)
                        .with_context(|| format!("reading {}", path.display()))?,
                )
            } else {
                Value::Object(
                    fields
                        .iter()
                        .map(|(k, v)| Ok((k.clone(), inline_files(dir, v)?)))
                        .collect::<anyhow::Result<_>>()?,
                )
            }
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| inline_files(dir, v))
                .collect::<anyhow::Result<_>>()?,
        ),
        other => other.clone(),
    })
}

/// Compares KiCad's text with Leadframe's, naming the first line that differs. `what` begins
/// the message, such as "the copied text differs".
fn compare_text(kicad: &str, ours: &str, what: &str) -> Result<(), String> {
    if kicad == ours {
        return Ok(());
    }
    let (k, o): (Vec<&str>, Vec<&str>) = (kicad.split('\n').collect(), ours.split('\n').collect());
    let line = (0..k.len().max(o.len()))
        .find(|&i| k.get(i) != o.get(i))
        .unwrap_or(0);
    Err(format!(
        "{what} at line {}\n--- KiCad\n{}\n--- Leadframe\n{}",
        line + 1,
        k.get(line).unwrap_or(&"(end)"),
        o.get(line).unwrap_or(&"(end)")
    ))
}

/// The `(uuid "...")` values of a saved board, in file order, once each.
fn uuids(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for line in text.lines() {
        if let Some(id) = line
            .trim()
            .strip_prefix("(uuid \"")
            .and_then(|l| l.strip_suffix("\")"))
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    out
}

/// `ours` with each UUID that `ours_before` lacks renamed to the one in the same place among
/// those `after` adds over `before`. Our own save is the base for our side, since opening and
/// saving can introduce UUIDs the file lacked.
/// `renamed`, a save with new UUIDs renamed to KiCad's, read and saved again so that each new
/// item sorts among the others by KiCad's UUID, as the save sorts items such as tracks by UUID.
/// The reader also rewrites some things an edit can leave, such as a negative text angle, so the
/// second save may only move lines: one that changes or adds a line is refused, naming it, so
/// the read can't turn a Leadframe save that differs from KiCad's into a match.
pub fn resort(renamed: &str) -> Result<String, String> {
    let board =
        lf_pcb_io::read_board(renamed).map_err(|e| format!("reading the renamed save: {e}"))?;
    let resaved =
        lf_pcb_io::save_board(&board).map_err(|e| format!("saving the renamed board: {e}"))?;
    only_reordered(renamed, &resaved)?;
    Ok(resaved)
}

/// Whether `moved` holds exactly the lines of `text`, in any order; if not, the first line of
/// `moved` that `text` doesn't hold as many times.
fn only_reordered(text: &str, moved: &str) -> Result<(), String> {
    let mut left: HashMap<&str, i64> = HashMap::new();
    for line in text.lines() {
        *left.entry(line).or_default() += 1;
    }
    for (number, line) in moved.lines().enumerate() {
        let count = left.entry(line).or_default();
        *count -= 1;
        if *count < 0 {
            return Err(format!(
                "reading and saving the renamed save again changes more than the order: line {} \
                 is `{}`, which the renamed save doesn't hold",
                number + 1,
                line.trim()
            ));
        }
    }
    if let Some((line, _)) = left.iter().find(|(_, count)| **count > 0) {
        return Err(format!(
            "reading and saving the renamed save again drops the line `{}`",
            line.trim()
        ));
    }
    Ok(())
}

fn rename_new_ids(
    before: &str,
    after: &str,
    ours_before: &str,
    ours: &str,
) -> Result<String, String> {
    let old = uuids(before);
    let theirs: Vec<&str> = uuids(after)
        .into_iter()
        .filter(|id| !old.contains(id))
        .collect();
    let old_ours = uuids(ours_before);
    let mine: Vec<&str> = uuids(ours)
        .into_iter()
        .filter(|id| !old_ours.contains(id))
        .collect();
    if theirs.len() != mine.len() {
        return Err(format!(
            "KiCad's edit adds {} UUIDs and Leadframe's {}",
            theirs.len(),
            mine.len()
        ));
    }
    let mut out = ours.to_string();
    for (mine, theirs) in mine.iter().zip(&theirs) {
        out = out.replace(&format!("\"{mine}\""), &format!("\"{theirs}\""));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resave_may_only_reorder_lines() {
        assert!(only_reordered("a\nb\nb\n", "b\na\nb\n").is_ok());
        let changed = only_reordered("a\nb\n", "a\nc\n").unwrap_err();
        assert!(
            changed.contains("line 2") && changed.contains("`c`"),
            "{changed}"
        );
        assert!(only_reordered("a\nb\nb\n", "a\nb\n").is_err());
    }

    #[test]
    fn new_ids_are_renamed_in_order() {
        let before = "(a\n\t(uuid \"old\")\n)\n";
        let after = "(a\n\t(uuid \"old\")\n\t(uuid \"k1\")\n\t(uuid \"k2\")\n)\n";
        let ours = "(a\n\t(uuid \"old\")\n\t(uuid \"l1\")\n\t(member \"l2\")\n\t(uuid \"l2\")\n)\n";
        assert_eq!(
            rename_new_ids(before, after, before, ours).unwrap(),
            "(a\n\t(uuid \"old\")\n\t(uuid \"k1\")\n\t(member \"k2\")\n\t(uuid \"k2\")\n)\n"
        );
        assert!(rename_new_ids(before, before, before, ours).is_err());
    }

    #[test]
    fn steps_are_selections_actions_or_requests() {
        let select = serde_json::json!({"select": ["a", "b"]});
        let action = serde_json::json!({"action": "pcbnew.InteractiveEdit.rotateCcw"});
        let request = serde_json::json!({"@type": "x"});
        let key = serde_json::json!({"key": "Return"});
        assert_eq!(Step::of(&key).unwrap(), Step::Key("Return"));
        assert_eq!(Step::of(&select).unwrap(), Step::Select(vec!["a", "b"]));
        assert_eq!(
            Step::of(&action).unwrap(),
            Step::Action("pcbnew.InteractiveEdit.rotateCcw")
        );
        assert_eq!(Step::of(&request).unwrap(), Step::Request(&request));
        let typed = serde_json::json!({"@type": "x", "type": "DOCTYPE_PCB"});
        assert_eq!(Step::of(&typed).unwrap(), Step::Request(&typed));
        let click = serde_json::json!({"click": "Rename", "role": "menu item", "button": "right"});
        assert_eq!(
            Step::of(&click).unwrap(),
            Step::Click {
                name: "Rename",
                role: Some("menu item"),
                right: true,
                offset: (0, 0)
            }
        );
        let below = serde_json::json!({"click": "Tracks", "offset": [20, 60]});
        assert_eq!(
            Step::of(&below).unwrap(),
            Step::Click {
                name: "Tracks",
                role: None,
                right: false,
                offset: (20, 60)
            }
        );
        assert!(Step::of(&serde_json::json!({"click": "Tracks", "offset": [20]})).is_err());
        let fill = serde_json::json!({"fill": "Move X:", "text": "2.54"});
        assert_eq!(
            Step::of(&fill).unwrap(),
            Step::Fill {
                label: "Move X:",
                text: "2.54",
                skip: 0
            }
        );
        let skipped = serde_json::json!({"fill": "Dielectric 2", "text": "1.2", "skip": 1});
        assert_eq!(
            Step::of(&skipped).unwrap(),
            Step::Fill {
                label: "Dielectric 2",
                text: "1.2",
                skip: 1
            }
        );
        assert!(Step::of(&serde_json::json!({"fill": "A", "text": "1", "skip": -1})).is_err());
        let check = serde_json::json!({"check": "Pads", "value": false});
        assert_eq!(
            Step::of(&check).unwrap(),
            Step::Check {
                name: "Pads",
                value: false
            }
        );
        let canvas = serde_json::json!({"click_canvas": [0.25, 1], "button": "right"});
        assert_eq!(
            Step::of(&canvas).unwrap(),
            Step::ClickCanvas {
                x: 0.25,
                y: 1.0,
                right: true
            }
        );
        let menu = serde_json::json!({"menu": ["Edit", "Paste"]});
        assert_eq!(Step::of(&menu).unwrap(), Step::Menu(vec!["Edit", "Paste"]));
        assert!(!Step::of(&select).unwrap().is_editor_input());
        assert!(Step::of(&menu).unwrap().is_editor_input());
        let table = serde_json::json!({"save_table": "Changes:", "file": "changes.txt"});
        assert_eq!(
            Step::of(&table).unwrap(),
            Step::SaveTable {
                label: "Changes:",
                file: "changes.txt"
            }
        );
        assert!(!Step::of(&table).unwrap().is_editor_input());
        let widgets = serde_json::json!({"save_widgets": "Board Setup", "file": "shown.txt"});
        assert_eq!(
            Step::of(&widgets).unwrap(),
            Step::SaveWidgets {
                window: "Board Setup",
                file: "shown.txt"
            }
        );
        assert!(!Step::of(&widgets).unwrap().is_editor_input());
        assert!(Step::of(&serde_json::json!({"save_widgets": "Board Setup"})).is_err());
        let chooser =
            serde_json::json!({"save_chooser": "0603", "rows": 10, "file": "results.txt"});
        assert_eq!(
            Step::of(&chooser).unwrap(),
            Step::SaveChooser {
                query: "0603",
                rows: 10,
                file: "results.txt"
            }
        );
        assert!(
            Step::of(&serde_json::json!({"save_chooser": "x", "rows": 0, "file": "f"})).is_err()
        );
        for bad in [
            serde_json::json!({"click": "OK", "text": "x"}),
            serde_json::json!({"click": "OK", "button": "middle"}),
            serde_json::json!({"check": "Pads"}),
            serde_json::json!({"click_canvas": true}),
            serde_json::json!({"click_canvas": [0.5, 1.5]}),
            serde_json::json!({"menu": []}),
            serde_json::json!({"select": []}),
            serde_json::json!({"select": ["a"], "action": "b"}),
            serde_json::json!({"key": "Return", "action": "b"}),
            serde_json::json!({"key": 13}),
            serde_json::json!({"items": []}),
        ] {
            assert!(Step::of(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn driver_and_compare_default_to_headless_and_board() {
        let none = serde_json::json!({});
        assert_eq!(Driver::of(&none).unwrap(), Driver::Headless);
        assert_eq!(Compare::of(&none).unwrap(), Compare::Board);
        let gui = serde_json::json!({"driver": "gui", "compare": "copy"});
        assert_eq!(Driver::of(&gui).unwrap(), Driver::Gui);
        assert_eq!(Compare::of(&gui).unwrap(), Compare::Copy);
        assert!(Driver::of(&serde_json::json!({"driver": "x"})).is_err());
        let search = serde_json::json!({"compare": "search"});
        assert_eq!(Compare::of(&search).unwrap(), Compare::Search);
        let chooser = serde_json::json!({"save_chooser": "LED", "rows": 10, "file": "results.txt"});
        assert!(check_steps(std::slice::from_ref(&chooser), Driver::Gui, Compare::Search).is_ok());
        assert!(check_steps(&[chooser], Driver::Headless, Compare::Search).is_err());
        assert!(check_steps(&[], Driver::Gui, Compare::Search).is_err());
    }

    #[test]
    fn copied_text_names_its_first_difference() {
        assert!(compare_text("a\nb\n", "a\nb\n", "the text differs").is_ok());
        let err = compare_text("a\nb\n", "a\nc\n", "the text differs").unwrap_err();
        assert!(
            err.contains("line 2") && err.contains("\nb\n") && err.contains("\nc"),
            "{err}"
        );
    }

    #[test]
    fn file_tables_are_replaced_by_the_file() {
        let dir = crate::scratch::scratch_dir("edits-inline-files");
        fs::write(dir.join("clip.txt"), "(footprint)\n").unwrap();
        let command = serde_json::json!({
            "command": "paste",
            "text": {"file": "clip.txt"},
            "at": {"file": "clip.txt", "x": 1},
        });
        assert_eq!(
            inline_files(&dir, &command).unwrap(),
            serde_json::json!({
                "command": "paste",
                "text": "(footprint)\n",
                "at": {"file": "clip.txt", "x": 1},
            })
        );
        let missing = serde_json::json!({"text": {"file": "none.txt"}});
        assert!(inline_files(&dir, &missing).is_err());
    }

    #[test]
    fn new_ids_are_counted_against_our_own_save() {
        let before = "(a\n\t(uuid \"old\")\n)\n";
        let after = "(a\n\t(uuid \"old\")\n\t(uuid \"k1\")\n)\n";
        let ours_before = "(a\n\t(uuid \"old\")\n\t(uuid \"moved\")\n)\n";
        let ours = "(a\n\t(uuid \"old\")\n\t(uuid \"moved\")\n\t(uuid \"l1\")\n)\n";
        assert_eq!(
            rename_new_ids(before, after, ours_before, ours).unwrap(),
            "(a\n\t(uuid \"old\")\n\t(uuid \"moved\")\n\t(uuid \"k1\")\n)\n"
        );
    }
}
