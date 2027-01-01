// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask kicad-refs [--only <name>] [--check]`: KiCad makes the reference edits in
//! `corpus/edits`, and reads the pages Leadframe set for the Board Setup checks in
//! `corpus/setup-checks` (`--only setup-checks`, or `--only setup-checks/<page>` for one; see
//! `lf_conformance::setup_checks`).
//!
//! For each `corpus/edits/<name>/edit.toml`, a headless `kicad-cli api-server` opens a copy of
//! the source board and saves it as `before.kicad_pcb`. A no-op `UpdateItems` of every item the
//! edit touches, then a save, must give the same file, or the pair is refused: the API would
//! change something of its own. Then the `kicad` steps run in order, and the board is saved
//! as `after.kicad_pcb`. The installed KiCad package goes in `kicad_build`.
//!
//! A pair with `driver = "gui"` is made by the board editor under Xvfb (`kicad_gui`), whose
//! steps can also select items, run the editor's actions and press keys. With
//! `compare = "copy"`, the text KiCad copies for the selection is written to `copy.txt` in place
//! of `after.kicad_pcb`. With `compare = "search"`, nothing is saved after the steps: the
//! `save_chooser` step's file holds what the pair compares. With `compare = "project"`, the
//! source and its project are opened as `before.kicad_pcb` and `before.kicad_pro`, the board is
//! saved in place after the steps, and the project KiCad writes beside it becomes
//! `after.kicad_pro`.
//!
//! An `UpdateItems` item names its item by `id` and gives only the fields that change: it is
//! laid over the item as `GetItemsById` returns it. A request's document is filled in when it
//! leaves it out. With `--check`, the pairs are made again into `target/tmp` and compared with
//! the committed files, and nothing in the corpus is written.

use std::fs;
use std::path::Path;

use anyhow::{Context, anyhow, bail};
use lf_conformance::edits::{Compare, Driver, Step};
use lf_conformance::setup_checks::{self, ShownWidget};
use lf_conformance::{head_path, oracle};
use serde_json::{Value, json};

use crate::kicad_gui::KicadGui;
use crate::kicad_ipc::{self, KicadApi};

const UPDATE_ITEMS: &str = "type.googleapis.com/kiapi.common.commands.UpdateItems";
const DELETE_ITEMS: &str = "type.googleapis.com/kiapi.common.commands.DeleteItems";
const FLIP_ITEMS: &str = "type.googleapis.com/kiapi.board.commands.FlipItems";

pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    run_inner(root, args).map_err(|e| format!("{e:#}"))
}

fn run_inner(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let mut only = None;
    let mut check = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--only" => only = Some(args.next().context("--only needs a pair name")?.clone()),
            "--check" => check = true,
            other => {
                bail!("unknown argument {other:?}; usage: kicad-refs [--only <name>] [--check]")
            }
        }
    }
    let build = oracle::installed_package().map_err(|e| anyhow!(e))?;
    if let Some(only) = only
        .as_deref()
        .filter(|o| o.split('/').next() == Some("setup-checks"))
    {
        return run_setup_checks(root, only.strip_prefix("setup-checks/"), check, &build);
    }
    let edits = root.join("corpus/edits");
    let mut names: Vec<String> = fs::read_dir(&edits)
        .with_context(|| format!("reading {}", edits.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.path().join("edit.toml").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    if let Some(only) = &only {
        if !names.contains(only) {
            bail!("no pair {only:?} in {}", edits.display());
        }
        names.retain(|n| n == only);
    }
    let mut differ = Vec::new();
    for name in &names {
        let dir = edits.join(name);
        let made = make_pair(root, name, &dir).with_context(|| format!("pair {name}"))?;
        if check {
            let project = made.project.iter().map(|p| ("before.kicad_pro", p));
            let after_project = made.after_project.iter().map(|p| ("after.kicad_pro", p));
            let tables = made.tables.iter().map(|(f, t)| (f.as_str(), t));
            let after = made.after.iter().map(|(f, t)| (*f, t));
            for (file, text) in [("before.kicad_pcb", &made.before)]
                .into_iter()
                .chain(after)
                .chain(project)
                .chain(after_project)
                .chain(tables)
            {
                let path = dir.join(file);
                let committed = fs::read_to_string(&path).unwrap_or_default();
                if &committed != text {
                    let line = first_difference(&committed, text);
                    differ.push(format!(
                        "{name}: {file} differs at line {line} ({})",
                        head_path(text, line)
                    ));
                }
            }
            if made.project.is_none() && dir.join("before.kicad_pro").exists() {
                differ.push(format!(
                    "{name}: before.kicad_pro is there without `project = true`"
                ));
            }
            println!("{name}: checked with KiCad {}", made.version);
        } else {
            fs::write(dir.join("before.kicad_pcb"), &made.before)?;
            if let Some((file, text)) = &made.after {
                fs::write(dir.join(file), text)?;
            }
            for (file, text) in &made.tables {
                fs::write(dir.join(file), text)?;
            }
            if let Some(text) = &made.after_project {
                fs::write(dir.join("after.kicad_pro"), text)?;
            }
            match &made.project {
                Some(project) => fs::write(dir.join("before.kicad_pro"), project)?,
                // Without `project = true` the replay must not find an old one.
                None => _ = fs::remove_file(dir.join("before.kicad_pro")),
            }
            record_build(&dir.join("edit.toml"), &build)?;
            println!("{name}: made with KiCad {} ({build})", made.version);
        }
    }
    if !differ.is_empty() {
        bail!(
            "{} file(s) differ from what this KiCad makes:\n{}",
            differ.len(),
            differ.join("\n")
        );
    }
    // Without `--only`, every pair and then every Board Setup check.
    if only.is_none() {
        run_setup_checks(root, None, check, &build)?;
    }
    Ok(())
}

/// `--only setup-checks` (or `--only setup-checks/<name>` for one): for each check in
/// `corpus/setup-checks`, Leadframe sets the page on a copy of the source board and saves, the
/// board editor opens what it saved and runs the check's steps, and the files go beside
/// `check.toml`: Leadframe's `board.kicad_pcb` and `board.kicad_pro`, the `save_widgets` step's
/// file, and for a `resave` check the board and project KiCad saves after the steps.
fn run_setup_checks(
    root: &Path,
    one: Option<&str>,
    check: bool,
    build: &str,
) -> anyhow::Result<()> {
    let mut checks = setup_checks::load_checks(&root.join("corpus"))?;
    if let Some(one) = one {
        if !checks.iter().any(|c| c.name == one) {
            bail!("no check {one:?} in corpus/setup-checks");
        }
        checks.retain(|c| c.name == one);
    }
    let mut differ = Vec::new();
    for setup in &checks {
        let name = &setup.name;
        let dir = root.join("corpus/setup-checks").join(name);
        let files = make_setup_check(root, setup, &dir).with_context(|| format!("check {name}"))?;
        if check {
            for (file, text) in &files {
                let committed = fs::read_to_string(dir.join(file)).unwrap_or_default();
                if &committed != text {
                    let line = first_difference(&committed, text);
                    differ.push(format!("{name}: {file} differs at line {line}"));
                }
            }
            println!("{name}: checked");
        } else {
            for (file, text) in &files {
                fs::write(dir.join(file), text)?;
            }
            // A file an earlier version of the check wrote must not be compared.
            let stale: &[&str] = match (setup.read, setup.resave) {
                (true, false) => &[setup_checks::RESAVED_BOARD, setup_checks::RESAVED_PROJECT],
                (false, _) => &[setup_checks::SHOWN],
                (true, true) => &[],
            };
            for file in stale {
                _ = fs::remove_file(dir.join(file));
            }
            record_build(&dir.join("check.toml"), build)?;
            println!("{name}: made with {build}");
        }
    }
    if !differ.is_empty() {
        bail!(
            "{} file(s) differ from what this KiCad makes:\n{}",
            differ.len(),
            differ.join("\n")
        );
    }
    Ok(())
}

/// One check's files, by name: Leadframe's save, then what KiCad shows or saves.
fn make_setup_check(
    root: &Path,
    setup: &setup_checks::SetupCheck,
    dir: &Path,
) -> anyhow::Result<Vec<(String, String)>> {
    let (board_text, project_text) = setup_checks::leadframe_files(root, setup)?;
    let work = kicad_ipc::scratch(root)
        .join("setup-checks")
        .join(&setup.name);
    fs::remove_dir_all(&work).ok();
    fs::create_dir_all(&work)?;
    let board = work.join(setup_checks::BOARD);
    fs::write(&board, &board_text)?;
    fs::write(work.join(setup_checks::PROJECT), &project_text)?;
    let mut session = Session::Gui(Box::new(KicadGui::start(&board)?));
    let docs = session.api().request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.GetOpenDocuments",
        "type": "DOCTYPE_PCB",
    }))?;
    let document = docs
        .pointer("/documents/0")
        .cloned()
        .context("KiCad has no board open")?;
    let mut files = vec![
        (setup_checks::BOARD.to_string(), board_text),
        (setup_checks::PROJECT.to_string(), project_text),
    ];
    files.extend(run_steps(
        &mut session,
        &setup.kicad,
        dir,
        &document,
        &setup.name,
    )?);
    if setup.resave {
        if let Session::Gui(gui) = &mut session {
            gui.settle()?;
        }
        // Saved in place, with its project, as File > Save does.
        session.api().request(&json!({
            "@type": "type.googleapis.com/kiapi.common.commands.SaveDocument",
            "document": document,
        }))?;
        for (from, to) in [
            (setup_checks::BOARD, setup_checks::RESAVED_BOARD),
            (setup_checks::PROJECT, setup_checks::RESAVED_PROJECT),
        ] {
            let path = work.join(from);
            let text = fs::read_to_string(&path)
                .with_context(|| format!("reading KiCad's save {}", path.display()))?;
            files.push((to.to_string(), text));
        }
    }
    Ok(files)
}

struct Made {
    before: String,
    /// `after.kicad_pcb`, or for a copy pair `copy.txt`, by file name; none for a search pair.
    after: Option<(&'static str, String)>,
    /// With `project = true`, the source's project, which the replay opens with `before`.
    project: Option<String>,
    /// For a `compare = "project"` pair, the project KiCad saved after the steps.
    after_project: Option<String>,
    /// The files `save_table` steps write, by name.
    tables: Vec<(String, String)>,
    version: String,
}

/// What `edit.toml` gives kicad-refs.
struct Edit {
    source: String,
    steps: Vec<Value>,
    driver: Driver,
    compare: Compare,
    /// Whether the replay needs the source's project (`project = true`, or a
    /// `compare = "project"` pair).
    project: bool,
}

/// A KiCad with the source board open.
enum Session {
    Headless(KicadApi),
    Gui(Box<KicadGui>),
}

impl Session {
    fn api(&mut self) -> &mut KicadApi {
        match self {
            Session::Headless(api) => api,
            Session::Gui(gui) => gui.api(),
        }
    }
}

/// The `kicad` steps of a pair's `edit.toml`, its source board, and how it is made.
fn read_edit(path: &Path) -> anyhow::Result<Edit> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let edit: toml::Value =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let edit = serde_json::to_value(edit)?;
    let source = edit
        .get("source")
        .and_then(Value::as_str)
        .context("edit.toml has no `source`")?
        .to_string();
    let steps = edit
        .get("kicad")
        .and_then(Value::as_array)
        .context("edit.toml has no `kicad` steps")?
        .clone();
    let driver = Driver::of(&edit)?;
    let compare = Compare::of(&edit)?;
    lf_conformance::edits::check_steps(&steps, driver, compare)?;
    let project = match edit.get("project") {
        None => compare == Compare::Project,
        Some(Value::Bool(true)) => true,
        Some(Value::Bool(false)) if compare == Compare::Project => {
            bail!("a `compare = \"project\"` pair opens its project: drop `project = false`")
        }
        Some(Value::Bool(b)) => *b,
        Some(other) => bail!("`project` is {other}; it is true or false"),
    };
    Ok(Edit {
        source,
        steps,
        driver,
        compare,
        project,
    })
}

fn make_pair(root: &Path, name: &str, dir: &Path) -> anyhow::Result<Made> {
    let edit = read_edit(&dir.join("edit.toml"))?;
    let source = root.join(&edit.source);
    // KiCad opens a copy, with its project, so nothing it writes beside the board (a lock
    // file, local settings) lands in the vendored tree.
    let work = kicad_ipc::scratch(root).join(name);
    fs::remove_dir_all(&work).ok();
    fs::create_dir_all(&work)?;
    // A project pair's copy is named as the replay's, since KiCad writes the project's name
    // into the project file.
    let board = match edit.compare {
        Compare::Project => work.join("before.kicad_pcb"),
        _ => work.join(
            source
                .file_name()
                .with_context(|| format!("{} has no file name", source.display()))?,
        ),
    };
    fs::copy(&source, &board).with_context(|| format!("copying {}", source.display()))?;
    let project = source.with_extension("kicad_pro");
    if project.is_file() {
        fs::copy(&project, board.with_extension("kicad_pro"))?;
    }
    // The project as it was before KiCad opened it, for a pair whose replay reads it.
    let project_text = if edit.project {
        Some(
            fs::read_to_string(&project)
                .with_context(|| format!("`project = true`, but reading {}", project.display()))?,
        )
    } else {
        None
    };

    let mut session = match edit.driver {
        Driver::Headless => Session::Headless(KicadApi::start(&board)?),
        Driver::Gui => Session::Gui(Box::new(KicadGui::start(&board)?)),
    };
    let api = session.api();
    let docs = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.GetOpenDocuments",
        "type": "DOCTYPE_PCB",
    }))?;
    let document = docs
        .pointer("/documents/0")
        .cloned()
        .context("KiCad has no board open")?;

    let saves = work.join("saves");
    fs::create_dir_all(&saves)?;
    let before = save(api, &document, &saves.join("before.kicad_pcb"))?;

    // The lossless round trip: the touched items given back unchanged must save the same file.
    // Actions edit the board inside KiCad, so only the requests' items are checked.
    let requests: Vec<Value> = edit
        .steps
        .iter()
        .filter(|step| matches!(Step::of(step), Ok(Step::Request(_))))
        .cloned()
        .collect();
    let touched = touched_ids(&requests);
    if !touched.is_empty() {
        for (container, items) in by_container(api, &document, &touched)? {
            let mut header = json!({"document": document});
            if let Some(container) = container {
                header["container"] = json!({"value": container});
            }
            let reply = api.request(&json!({
                "@type": UPDATE_ITEMS,
                "header": header,
                "items": items,
            }))?;
            check_item_statuses(&reply)?;
        }
        let noop = save(api, &document, &saves.join("noop.kicad_pcb"))?;
        if noop != before {
            let line = first_difference(&before, &noop);
            bail!(
                "KiCad's API doesn't give these items back losslessly: an unchanged UpdateItems \
                 moves {} at line {line}\n--- before\n{}\n--- after a no-op update\n{}",
                head_path(&before, line),
                before.lines().nth(line - 1).unwrap_or(""),
                noop.lines().nth(line - 1).unwrap_or(""),
            );
        }
    }

    let tables = run_steps(&mut session, &edit.steps, dir, &document, name)?;
    if let Session::Gui(gui) = &mut session {
        gui.settle()?;
    }
    let api = session.api();
    let after = match edit.compare {
        Compare::Board => Some((
            "after.kicad_pcb",
            save(api, &document, &saves.join("after.kicad_pcb"))?,
        )),
        Compare::Search => None,
        Compare::Project => {
            // The board is saved in place, with its project, as File > Save does.
            api.request(&json!({
                "@type": "type.googleapis.com/kiapi.common.commands.SaveDocument",
                "document": document,
            }))?;
            Some((
                "after.kicad_pcb",
                fs::read_to_string(&board)
                    .with_context(|| format!("reading KiCad's save {}", board.display()))?,
            ))
        }
        Compare::Copy => {
            let reply = api.request(&json!({
                "@type": "type.googleapis.com/kiapi.common.commands.SaveSelectionToString",
            }))?;
            let text = reply
                .get("contents")
                .and_then(Value::as_str)
                .context("SaveSelectionToString gave no contents: is anything selected?")?;
            Some(("copy.txt", text.to_string()))
        }
    };
    let after_project = match edit.compare {
        Compare::Project => {
            let path = board.with_extension("kicad_pro");
            Some(
                fs::read_to_string(&path)
                    .with_context(|| format!("reading KiCad's saved project {}", path.display()))?,
            )
        }
        _ => None,
    };
    Ok(Made {
        before,
        after,
        project: project_text,
        after_project,
        tables,
        version: api.version().to_string(),
    })
}

/// Runs a pair's or check's `kicad` steps on the open board; returns the files the steps that
/// save something (`save_table`, `save_widgets`, `save_chooser`) write, by name, beside `dir`'s
/// step file.
fn run_steps(
    session: &mut Session,
    steps: &[Value],
    dir: &Path,
    document: &Value,
    name: &str,
) -> anyhow::Result<Vec<(String, String)>> {
    let mut tables = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        let input_follows = steps.get(at + 1).is_some_and(|next| {
            Step::of(next).is_ok_and(|s| s.is_editor_input() && !matches!(s, Step::Action(_)))
        });
        match (Step::of(step)?, &mut *session) {
            (Step::Request(request), session) => {
                if let Session::Gui(gui) = session {
                    gui.settle()?;
                }
                let api = session.api();
                let request = expand(api, document, request)?;
                check_item_statuses(&api.request(&request)?)?;
            }
            (Step::Select(ids), Session::Gui(gui)) => {
                let ids: Vec<String> = ids.into_iter().map(str::to_string).collect();
                gui.select(&ids)?;
            }
            (Step::Action(name), Session::Gui(gui)) => gui.run_action(name, input_follows)?,
            (Step::Key(combo), Session::Gui(gui)) => gui.press_key(combo)?,
            (Step::Type(text), Session::Gui(gui)) => gui.type_text(text)?,
            (Step::Window(title), Session::Gui(gui)) => gui.wait_window(title)?,
            (Step::WindowGone(title), Session::Gui(gui)) => gui.wait_gone(title)?,
            (
                Step::Click {
                    name,
                    role,
                    right,
                    offset,
                },
                Session::Gui(gui),
            ) => gui.click(name, role, right, offset)?,
            (Step::ClickAfter { label, role }, Session::Gui(gui)) => {
                gui.click_after(label, role)?
            }
            (Step::ClickCanvas { x, y, right }, Session::Gui(gui)) => {
                // Input just before, such as Ctrl+V, starts a tool for the click to end.
                let after_input = at.checked_sub(1).is_some_and(|before| {
                    Step::of(&steps[before]).is_ok_and(|s| {
                        s.is_editor_input() && !matches!(s, Step::ClickCanvas { .. })
                    })
                });
                gui.click_canvas(x, y, right, after_input)?
            }
            (Step::Fill { label, text, skip }, Session::Gui(gui)) => gui.fill(label, text, skip)?,
            (Step::Check { name, value }, Session::Gui(gui)) => gui.check(name, value)?,
            (Step::Choose { label, item }, Session::Gui(gui)) => gui.choose(label, item)?,
            (Step::Menu(path), Session::Gui(gui)) => gui.menu(&path)?,
            (Step::Clipboard(file), Session::Gui(gui)) => {
                let path = dir.join(file);
                let text = fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))?;
                gui.set_clipboard(&text)?;
            }
            (Step::SaveTable { label, file }, Session::Gui(gui)) => {
                let cells = gui.table(label)?;
                tables.push((file.to_string(), cells.join("\n") + "\n"));
            }
            (Step::SaveWidgets { window, file }, Session::Gui(gui)) => {
                let lines: Vec<String> =
                    gui.widgets(window)?.iter().map(ShownWidget::line).collect();
                tables.push((file.to_string(), lines.join("\n") + "\n"));
            }
            (Step::SaveChooser { query, rows, file }, Session::Gui(gui)) => {
                let mut found = Vec::new();
                // The chooser may list fewer than `rows`: then all it lists.
                for index in 0..rows {
                    let picked =
                        gui.chooser_pick(query, index, found.len())
                            .with_context(|| {
                                format!("picking footprint {} for {query:?}", index + 1)
                            })?;
                    let Some(lib_id) = picked else { break };
                    println!("{name}: {query:?} {}: {lib_id}", index + 1);
                    found.push(lib_id);
                }
                tables.push((file.to_string(), found.join("\n") + "\n"));
            }
            (_, Session::Headless(_)) => bail!("the headless server can't run {step}"),
        }
    }
    Ok(tables)
}

/// KiCad answers a create, update or delete `IRS_OK` even when it refused items, and says so
/// item by item: any item not `ISC_OK` (`IDS_OK` for a delete) fails the pair.
fn check_item_statuses(reply: &Value) -> anyhow::Result<()> {
    for list in ["created_items", "updated_items", "deleted_items"] {
        for result in reply
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (code, ok) = if list == "deleted_items" {
                (result.get("status"), "IDS_OK")
            } else {
                (result.pointer("/status/code"), "ISC_OK")
            };
            let code = code.and_then(Value::as_str).unwrap_or("no status");
            if code != ok {
                let id = result
                    .pointer("/item/id/value")
                    .or_else(|| result.pointer("/id/value"))
                    .and_then(Value::as_str)
                    .unwrap_or("with no id");
                let why = result
                    .pointer("/status/error_message")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                bail!("KiCad answered {code} for item {id}: {why}");
            }
        }
    }
    Ok(())
}

/// Saves a copy of the open board to `path` and returns its text.
fn save(api: &mut KicadApi, document: &Value, path: &Path) -> anyhow::Result<String> {
    api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.SaveCopyOfDocument",
        "document": document,
        "path": path.to_string_lossy(),
        "options": {"overwrite": true, "include_project": false},
    }))?;
    fs::read_to_string(path).with_context(|| format!("reading KiCad's save {}", path.display()))
}

fn get_items(api: &mut KicadApi, document: &Value, ids: &[String]) -> anyhow::Result<Vec<Value>> {
    let reply = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.GetItemsById",
        "header": {"document": document},
        "items": ids.iter().map(|id| json!({"value": id})).collect::<Vec<_>>(),
    }))?;
    let items = reply
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if items.len() != ids.len() {
        bail!(
            "GetItemsById found {} of the {} items {ids:?}",
            items.len(),
            ids.len()
        );
    }
    Ok(items)
}

/// The items under each container an `UpdateItems` of them must name: the footprint that holds
/// a pad or another child, which KiCad refuses to update without, and none for the board's own.
#[allow(clippy::type_complexity)]
fn by_container(
    api: &mut KicadApi,
    document: &Value,
    ids: &[String],
) -> anyhow::Result<Vec<(Option<String>, Vec<Value>)>> {
    let mut groups: Vec<(Option<String>, Vec<Value>)> = Vec::new();
    for item in get_items(api, document, ids)? {
        let mut container = item
            .pointer("/parent/value")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(parent) = &container {
            let found = get_items(api, document, std::slice::from_ref(parent));
            let footprint = found.is_ok_and(|items| {
                items[0]["@type"]
                    .as_str()
                    .is_some_and(|t| t.ends_with("FootprintInstance"))
            });
            if !footprint {
                container = None;
            }
        }
        match groups.iter_mut().find(|(c, _)| *c == container) {
            Some((_, items)) => items.push(item),
            None => groups.push((container, vec![item])),
        }
    }
    Ok(groups)
}

/// The UUIDs of the existing items the requests change.
fn touched_ids(requests: &[Value]) -> Vec<String> {
    let mut ids = Vec::new();
    for request in requests {
        let found: Vec<&Value> = match request.get("@type").and_then(Value::as_str) {
            Some(UPDATE_ITEMS) => request
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|i| i.pointer("/id/value"))
                .collect(),
            Some(DELETE_ITEMS) => request
                .get("item_ids")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|i| i.get("value"))
                .collect(),
            Some(FLIP_ITEMS) => request
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|i| i.get("value"))
                .collect(),
            _ => Vec::new(),
        };
        for id in found.into_iter().filter_map(Value::as_str) {
            if !ids.iter().any(|i| i == id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

/// The request as sent: the open board as its document where it names none, its project as
/// the project where it names none, and each
/// `UpdateItems` item laid over the item as it is.
fn expand(api: &mut KicadApi, document: &Value, request: &Value) -> anyhow::Result<Value> {
    let mut request = request.clone();
    let kind = request
        .get("@type")
        .and_then(Value::as_str)
        .context("a kicad request needs an \"@type\"")?
        .to_string();
    let object = request
        .as_object_mut()
        .ok_or_else(|| anyhow!("a kicad request must be a table"))?;
    if api.has_field(&kind, "header")? {
        let header = object.entry("header").or_insert_with(|| json!({}));
        if header.get("document").is_none() {
            header["document"] = document.clone();
        }
    } else if api.has_field(&kind, "document")? && !object.contains_key("document") {
        object.insert("document".into(), document.clone());
    } else if api.has_field(&kind, "board")? && !object.contains_key("board") {
        // A board request that names its board outright (`SetBoardEnabledLayers`).
        object.insert("board".into(), document.clone());
    }
    // A request that names its project outright (`SetNetClassAssignments`, `SetNetClasses`)
    // gets the open board's.
    if api.has_field(&kind, "project")? && !object.contains_key("project") {
        let mut target = json!({"type": "DOCTYPE_PROJECT"});
        fill_project(&mut target, document)?;
        object.insert("project".into(), target["project"].take());
    }
    if let Some(target) = object.get_mut("document") {
        fill_project(target, document)?;
    }
    if let Some(target) = object.get_mut("header").and_then(|h| h.get_mut("document")) {
        fill_project(target, document)?;
    }
    if kind == UPDATE_ITEMS
        && let Some(items) = object.get_mut("items").and_then(Value::as_array_mut)
    {
        let ids: Vec<String> = items
            .iter()
            .map(|i| {
                i.pointer("/id/value")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| anyhow!("an UpdateItems item needs `id.value`: {i}"))
            })
            .collect::<anyhow::Result<_>>()?;
        let current = get_items(api, document, &ids)?;
        for (item, mut whole) in items.iter_mut().zip(current) {
            if whole.get("@type") != item.get("@type") {
                bail!(
                    "item {} is a {}, not a {}",
                    item["id"]["value"],
                    whole["@type"],
                    item["@type"]
                );
            }
            carry_children(&mut whole, item)?;
            overlay(&mut whole, item);
            *item = whole;
        }
    }
    Ok(request)
}

/// Gives a project document (`type = "DOCTYPE_PROJECT"`) that names no project the open
/// board's. The board's document gives the project's directory without the trailing `/` that
/// `PROJECT::GetProjectPath` has, and a project request whose path differs from that is refused
/// (`validateProject` in `common/api/api_handler_common.cpp`), so the `/` is added.
fn fill_project(target: &mut Value, board: &Value) -> anyhow::Result<()> {
    if target.get("type").and_then(Value::as_str) != Some("DOCTYPE_PROJECT")
        || target.get("project").is_some()
    {
        return Ok(());
    }
    let name = board
        .pointer("/project/name")
        .and_then(Value::as_str)
        .context("the open board's document names no project")?;
    let mut path = board
        .pointer("/project/path")
        .and_then(Value::as_str)
        .context("the open board's document gives no project path")?
        .to_string();
    if !path.ends_with('/') {
        path.push('/');
    }
    target["project"] = json!({"name": name, "path": path});
    Ok(())
}

/// The `Vector2` fields that place a point on the board. The API reads them as absolute, so a
/// footprint's children don't follow its `position`; the others (`size`, `offset` and the like)
/// are lengths or relative.
const POINT_FIELDS: [&str; 11] = [
    "position",
    "start",
    "mid",
    "end",
    "center",
    "radius_point",
    "top_left",
    "bottom_right",
    "control1",
    "control2",
    "point",
];

/// When `patch` moves a footprint and gives no `definition`, moves the board points of the
/// footprint's children and fields in `whole` by the same offset, as the board editor's move
/// does (`FOOTPRINT::SetPosition`). `FOOTPRINT::Deserialize` sets the position and then reads
/// every child at the absolute point it is given, so without this the children would stay put.
///
/// Only the child types listed here are moved, each in the parts that hold board points: a
/// pad's `position` only, since its pad stack's custom shapes are relative to the pad
/// (`PAD::m_padStack`, written and read unchanged by `PADSTACK::Serialize`). Any other child
/// type is refused, so a footprint the tool hasn't been taught can't be sent with its parts
/// half moved.
fn carry_children(whole: &mut Value, patch: &Value) -> anyhow::Result<()> {
    const FOOTPRINT: &str = "type.googleapis.com/kiapi.board.types.FootprintInstance";
    let (Some(to), Some(from)) = (patch.get("position"), whole.get("position").cloned()) else {
        return Ok(());
    };
    if whole.get("@type").and_then(Value::as_str) != Some(FOOTPRINT)
        || patch.get("definition").is_some()
    {
        return Ok(());
    }
    let coord = |v: &Value, axis: &str| -> anyhow::Result<i64> {
        let n = &v[axis];
        n.as_i64()
            .or_else(|| n.as_str().and_then(|s| s.parse().ok()))
            .or_else(|| n.is_null().then_some(0))
            .ok_or_else(|| anyhow!("{axis} isn't an integer: {v}"))
    };
    let dx = coord(to, "x_nm")? - coord(&from, "x_nm")?;
    let dy = coord(to, "y_nm")? - coord(&from, "y_nm")?;
    let Value::Object(fields) = whole else {
        return Ok(());
    };
    for (key, value) in fields.iter_mut() {
        if key.ends_with("_field") {
            shift_points(
                "text",
                value.get_mut("text").unwrap_or(&mut Value::Null),
                dx,
                dy,
            )?;
        }
    }
    let items = fields
        .get_mut("definition")
        .and_then(|d| d.get_mut("items"))
        .and_then(Value::as_array_mut);
    for item in items.into_iter().flatten() {
        let kind = item
            .get("@type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string();
        let parts: &[&str] = match kind.as_str() {
            "kiapi.board.types.Pad" | "kiapi.board.types.ReferencePoint" => &["position"],
            "kiapi.board.types.BoardGraphicShape" => &["shape"],
            "kiapi.board.types.BoardText" | "kiapi.board.types.Field" => &["text"],
            "kiapi.board.types.BoardTextBox" => &["textbox"],
            "kiapi.board.types.Zone" => &["outline", "filled_polygons"],
            "kiapi.board.types.Group" | "kiapi.board.types.Footprint3DModel" => &[],
            other => bail!(
                "a footprint child of type {other:?} can't be moved yet: kicad-refs only moves \
                 the children of footprints whose types it knows the board points of"
            ),
        };
        for part in parts {
            if let Some(value) = item.get_mut(*part) {
                shift_points(part, value, dx, dy)?;
            }
        }
    }
    Ok(())
}

/// Moves every point field under `value` (named `key`) by (`dx`, `dy`).
fn shift_points(key: &str, value: &mut Value, dx: i64, dy: i64) -> anyhow::Result<()> {
    match value {
        Value::Object(fields) => {
            let is_vector = fields.keys().all(|k| k == "x_nm" || k == "y_nm");
            if POINT_FIELDS.contains(&key) && is_vector {
                for (axis, d) in [("x_nm", dx), ("y_nm", dy)] {
                    let v = &fields.get(axis).cloned().unwrap_or(json!(0));
                    let n = v
                        .as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                        .ok_or_else(|| anyhow!("{key}.{axis} isn't an integer: {v}"))?;
                    fields.insert(axis.into(), json!(n + d));
                }
            } else {
                for (k, v) in fields.iter_mut() {
                    shift_points(k, v, dx, dy)?;
                }
            }
        }
        // A list's items take the list's name, as a repeated field's do.
        Value::Array(items) => {
            for item in items {
                shift_points(key, item, dx, dy)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Lays `patch` over `base`: tables merge key by key, anything else replaces.
fn overlay(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(base), Value::Object(patch)) => {
            for (key, value) in patch {
                match base.get_mut(key) {
                    Some(slot) => overlay(slot, value),
                    None => {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base, patch) => *base = patch.clone(),
    }
}

/// The first line (1-based) where the texts differ.
fn first_difference(a: &str, b: &str) -> usize {
    let a: Vec<&str> = a.split('\n').collect();
    let b: Vec<&str> = b.split('\n').collect();
    (0..a.len().max(b.len()))
        .find(|&i| a.get(i) != b.get(i))
        .unwrap_or(0)
        + 1
}

/// Writes `kicad_build = "<build>"` into the edit file, keeping the rest of it as written.
fn record_build(path: &Path, build: &str) -> anyhow::Result<()> {
    let text = fs::read_to_string(path)?;
    let line = format!("kicad_build = {}", toml::Value::String(build.to_string()));
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if let Some(at) = lines.iter().position(|l| l.starts_with("kicad_build")) {
        lines[at] = line;
    } else {
        let at = lines
            .iter()
            .position(|l| l.starts_with("source"))
            .map_or(0, |i| i + 1);
        lines.insert(at, line);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    fs::write(path, out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overlay_merges_tables_and_replaces_the_rest() {
        let mut base =
            json!({"id": {"value": "a"}, "position": {"x_nm": 1, "y_nm": 2}, "pads": [1, 2]});
        overlay(&mut base, &json!({"position": {"x_nm": 5}, "pads": [3]}));
        assert_eq!(
            base,
            json!({"id": {"value": "a"}, "position": {"x_nm": 5, "y_nm": 2}, "pads": [3]})
        );
    }

    #[test]
    fn a_footprint_move_carries_its_children() {
        let fp = "type.googleapis.com/kiapi.board.types.FootprintInstance";
        let mut whole = json!({
            "@type": fp,
            "position": {"x_nm": 10, "y_nm": 20},
            "reference_field": {"text": {"position": {"x_nm": 11, "y_nm": 21}}},
            "definition": {"items": [
                {
                    "@type": "type.googleapis.com/kiapi.board.types.Pad",
                    "position": {"x_nm": 12, "y_nm": 22},
                    "pad_stack": {
                        "size": {"x_nm": 5, "y_nm": 5},
                        "copper_layers": [{"custom_shapes": [{"shape": {"segment": {"start": {"x_nm": 1, "y_nm": 2}, "end": {"x_nm": 3}}}}]}],
                    },
                },
                {
                    "@type": "type.googleapis.com/kiapi.board.types.BoardGraphicShape",
                    "shape": {"polygon": {"polygons": [{"outline": {"nodes": [{"point": {"x_nm": 1}}]}}]}},
                },
            ]},
        });
        let patch = json!({"@type": fp, "position": {"x_nm": 110, "y_nm": 20}});
        carry_children(&mut whole, &patch).unwrap();
        let custom = json!({"segment": {"start": {"x_nm": 1, "y_nm": 2}, "end": {"x_nm": 3}}});
        assert_eq!(
            whole["definition"]["items"][0]["pad_stack"]["copper_layers"][0]["custom_shapes"][0]["shape"],
            custom,
            "a pad's custom shapes are relative to the pad and stay put"
        );
        assert_eq!(whole["position"], json!({"x_nm": 10, "y_nm": 20}));
        assert_eq!(
            whole["reference_field"]["text"]["position"],
            json!({"x_nm": 111, "y_nm": 21})
        );
        let items = &whole["definition"]["items"];
        assert_eq!(items[0]["position"], json!({"x_nm": 112, "y_nm": 22}));
        assert_eq!(items[0]["pad_stack"]["size"], json!({"x_nm": 5, "y_nm": 5}));
        assert_eq!(
            items[1]["shape"]["polygon"]["polygons"][0]["outline"]["nodes"][0]["point"],
            json!({"x_nm": 101, "y_nm": 0})
        );
    }

    #[test]
    fn a_footprint_move_refuses_a_child_type_it_has_not_vetted() {
        let fp = "type.googleapis.com/kiapi.board.types.FootprintInstance";
        let mut whole = json!({
            "@type": fp,
            "position": {"x_nm": 0, "y_nm": 0},
            "definition": {"items": [{"@type": "type.googleapis.com/kiapi.board.types.Dimension"}]},
        });
        let patch = json!({"@type": fp, "position": {"x_nm": 1, "y_nm": 0}});
        let err = carry_children(&mut whole, &patch).unwrap_err().to_string();
        assert!(err.contains("kiapi.board.types.Dimension"), "{err}");
    }

    #[test]
    fn touched_ids_come_from_updates_deletes_and_flips() {
        let requests = vec![
            json!({"@type": UPDATE_ITEMS, "items": [{"id": {"value": "a"}}]}),
            json!({"@type": DELETE_ITEMS, "item_ids": [{"value": "b"}, {"value": "a"}]}),
            json!({"@type": FLIP_ITEMS, "items": [{"value": "c"}]}),
        ];
        assert_eq!(touched_ids(&requests), ["a", "b", "c"]);
    }

    #[test]
    fn the_build_line_is_replaced_or_added_after_the_source() {
        let dir = lf_conformance::scratch::scratch_dir("kicad-refs-build");
        let path = dir.join("edit.toml");
        fs::write(&path, "source = \"x\"\nnew_ids = \"none\"\n").unwrap();
        record_build(&path, "kicad-1").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "source = \"x\"\nkicad_build = \"kicad-1\"\nnew_ids = \"none\"\n"
        );
        record_build(&path, "kicad-2").unwrap();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("kicad_build = \"kicad-2\"\n")
        );
    }

    #[test]
    fn a_project_document_gets_the_open_board_project() {
        let board = json!({
            "type": "DOCTYPE_PCB",
            "board_filename": "before.kicad_pcb",
            "project": {"name": "before", "path": "/work/pair"},
        });
        let mut target = json!({"type": "DOCTYPE_PROJECT"});
        fill_project(&mut target, &board).unwrap();
        assert_eq!(
            target,
            json!({"type": "DOCTYPE_PROJECT", "project": {"name": "before", "path": "/work/pair/"}})
        );
        // A board document, or a project document that names its project, is left alone.
        let mut pcb = board.clone();
        fill_project(&mut pcb, &board).unwrap();
        assert_eq!(pcb, board);
        let named = json!({"type": "DOCTYPE_PROJECT", "project": {"name": "x", "path": "/y/"}});
        let mut kept = named.clone();
        fill_project(&mut kept, &board).unwrap();
        assert_eq!(kept, named);
    }

    #[test]
    fn an_item_kicad_refuses_fails_the_pair_and_is_named() {
        let ok = json!({"updated_items": [{"status": {"code": "ISC_OK"}}],
                        "deleted_items": [{"id": {"value": "a"}, "status": "IDS_OK"}]});
        assert!(check_item_statuses(&ok).is_ok());
        let refused = json!({"updated_items": [{
            "status": {"code": "ISC_INVALID_TYPE", "error_message": "no container"},
            "item": {"id": {"value": "9a28"}},
        }]});
        let message = check_item_statuses(&refused).unwrap_err().to_string();
        assert_eq!(
            message,
            "KiCad answered ISC_INVALID_TYPE for item 9a28: no container"
        );
        let deleted = json!({"deleted_items": [{"id": {"value": "b"}, "status": "IDS_IMMUTABLE"}]});
        let message = check_item_statuses(&deleted).unwrap_err().to_string();
        assert!(message.contains("IDS_IMMUTABLE for item b"), "{message}");
    }

    #[test]
    fn first_difference_is_one_based() {
        assert_eq!(first_difference("a\nb\n", "a\nc\n"), 2);
    }
}
