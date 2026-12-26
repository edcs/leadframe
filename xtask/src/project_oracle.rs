// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask project-oracle [--only <stem>]`: KiCad resaves each project of
//! `corpus/projects.toml`, and the resave is cached in `target/oracle/projects/`.
//!
//! One headless `kicad-cli api-server` serves the whole set. Each project and its board are
//! copied to `target/tmp/project-oracle/<stem>/`, the board is opened there (`OpenDocument`),
//! and `SaveCopyOfDocument` with `include_project` writes the board and its project into an
//! empty folder beside them. That save always writes the project, as KiCad's
//! `SETTINGS_MANAGER::SaveProjectCopy` forces it, and gives the bytes KiCad's own save writes
//! whenever it writes the project: the tree at KiCad's current schema versions, after its
//! migrations, merged over the file as read. The board is closed again before the next one.
//!
//! The set's boards with no project are copied there alone (with a legacy `.pro` beside them if
//! they have one), opened, and saved in place with `SaveDocument`, which writes a project beside
//! the board as KiCad's every save of such a board does (`HEADLESS_PCB_CONTEXT::SaveBoard`,
//! which calls `SaveProjectAs` as `PCB_EDIT_FRAME::SavePcbFile` does with `aChangeProject`).
//!
//! The resave is keyed by the SHA-256 of the project's file name, its bytes and its board's
//! ([`project::project_key`]), or for a board with no project by [`project::bare_board_key`],
//! and the folder is cleared when the installed KiCad package isn't the one recorded beside it.

use std::fs;
use std::path::Path;

use anyhow::{Context, anyhow, bail};
use lf_conformance::oracle;
use lf_conformance::project::{self, ProjectSet};
use serde_json::json;

use crate::kicad_ipc::KicadApi;

pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    run_inner(root, args).map_err(|e| format!("{e:#}"))
}

fn run_inner(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let mut only = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--only" => {
                only = Some(
                    args.next()
                        .context("--only needs a project's stem")?
                        .clone(),
                )
            }
            other => bail!("unknown argument {other:?}; usage: project-oracle [--only <stem>]"),
        }
    }
    let build = oracle::installed_package().map_err(|e| anyhow!(e))?;
    if let Some(old) = project::clear_stale(root, &build).map_err(|e| anyhow!(e))? {
        println!("cleared resaves made with {old}, which is no longer the installed KiCad");
    }
    let set = ProjectSet::load(root).map_err(|e| anyhow!(e))?;
    let mut projects: Vec<String> = set.projects.into_iter().map(|p| p.path).collect();
    let mut bare: Vec<String> = set.bare_boards.into_iter().map(|b| b.path).collect();
    if let Some(only) = &only {
        projects.retain(|p| stem(p) == only);
        bare.retain(|b| stem(b) == only);
        if projects.is_empty() && bare.is_empty() {
            bail!("no project {only:?} in {}", project::PROJECTS_TOML);
        }
    }

    let work_root = root.join("target/tmp/project-oracle");
    let config = work_root.join("config");
    fs::create_dir_all(&config).with_context(|| format!("creating {}", config.display()))?;
    fs::create_dir_all(project::projects_dir(root))?;
    let mut api: Option<KicadApi> = None;
    let (mut made, mut cached) = (0, 0);
    let mut failed = Vec::new();
    for path in &projects {
        let source = root.join(path);
        let project_bytes =
            fs::read(&source).with_context(|| format!("reading {}", source.display()))?;
        let board_source = project::board_of(&source);
        let board_bytes = fs::read(&board_source)
            .with_context(|| format!("reading {}", board_source.display()))?;
        let file_name = source
            .file_name()
            .and_then(|n| n.to_str())
            .with_context(|| format!("{} has no file name", source.display()))?;
        let stored = project::cached_path(
            root,
            &project::project_key(file_name, &project_bytes, &board_bytes),
        );
        if stored.exists() {
            cached += 1;
            continue;
        }
        if api.is_none() {
            api = Some(KicadApi::start_server(
                None,
                "project-oracle",
                Some(&config),
            )?);
        }
        let work = work_root.join(stem(path));
        match resave(
            api.as_mut().unwrap(),
            &work,
            &project_bytes,
            &board_bytes,
            stem(path),
        ) {
            Ok(resaved) => {
                write_atomic(&stored, &resaved)?;
                fs::remove_dir_all(&work).ok();
                made += 1;
            }
            Err(e) => {
                failed.push(format!("{path}: {e:#}"));
                // The server may still hold the board: the next project gets a fresh one.
                api = None;
            }
        }
    }
    for path in &bare {
        let source = root.join(path);
        let key = project::bare_board_key_of(&source)
            .with_context(|| format!("reading {}", source.display()))?;
        let stored = project::cached_path(root, &key);
        if stored.exists() {
            cached += 1;
            continue;
        }
        if api.is_none() {
            api = Some(KicadApi::start_server(
                None,
                "project-oracle",
                Some(&config),
            )?);
        }
        let work = work_root.join(format!("bare-{}", stem(path)));
        match save_bare(api.as_mut().unwrap(), &work, &source) {
            Ok(resaved) => {
                write_atomic(&stored, &resaved)?;
                fs::remove_dir_all(&work).ok();
                made += 1;
            }
            Err(e) => {
                failed.push(format!("{path}: {e:#}"));
                api = None;
            }
        }
    }
    drop(api);
    project::record_package(root, &build).map_err(|e| anyhow!(e))?;
    println!(
        "project-oracle: {made} resaved, {cached} already cached, with {build}; in {}",
        project::projects_dir(root).display()
    );
    if !failed.is_empty() {
        bail!(
            "{} project(s) weren't resaved:\n{}",
            failed.len(),
            failed.join("\n")
        );
    }
    Ok(())
}

/// The file stem of a project's or a board's path, which `--only` names it by.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".kicad_pro")
        .or_else(|| name.strip_suffix(".kicad_pcb"))
        .unwrap_or(name)
}

/// Stores a resave under `path` through a temporary file beside it, so a run stopped part way
/// never leaves a partial resave in the cache.
fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let tmp = path.with_extension("kicad_pro.tmp");
    fs::write(&tmp, bytes).with_context(|| format!("storing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("storing {}", path.display()))
}

/// Copies the board at `source` (and a legacy `.pro` beside it) to `work`, has KiCad open the
/// board and save it in place, and returns the project the save wrote beside it.
fn save_bare(api: &mut KicadApi, work: &Path, source: &Path) -> anyhow::Result<Vec<u8>> {
    fs::remove_dir_all(work).ok();
    fs::create_dir_all(work).with_context(|| format!("creating {}", work.display()))?;
    let name = source
        .file_name()
        .with_context(|| format!("{} has no file name", source.display()))?;
    let board = work.join(name);
    fs::copy(source, &board).with_context(|| format!("copying {}", source.display()))?;
    let legacy = source.with_extension("pro");
    if legacy.is_file() {
        fs::copy(&legacy, board.with_extension("pro"))?;
    }
    let opened = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.OpenDocument",
        "type": "DOCTYPE_PCB",
        "path": board.to_string_lossy(),
    }))?;
    let document = opened
        .get("document")
        .cloned()
        .context("OpenDocument gave no document")?;
    let saved = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.SaveDocument",
        "document": document,
    }));
    let closed = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.CloseDocument",
        "document": document,
    }));
    saved?;
    closed?;
    let project = board.with_extension("kicad_pro");
    fs::read(&project).with_context(|| format!("reading KiCad's project {}", project.display()))
}

/// Copies the project and its board to `work`, has KiCad open the board and save a copy of it
/// with its project into `work/out`, and returns the project KiCad wrote.
fn resave(
    api: &mut KicadApi,
    work: &Path,
    project_bytes: &[u8],
    board_bytes: &[u8],
    stem: &str,
) -> anyhow::Result<Vec<u8>> {
    fs::remove_dir_all(work).ok();
    let out = work.join("out");
    fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;
    let board = work.join(format!("{stem}.kicad_pcb"));
    fs::write(&board, board_bytes)?;
    fs::write(work.join(format!("{stem}.kicad_pro")), project_bytes)?;
    let opened = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.OpenDocument",
        "type": "DOCTYPE_PCB",
        "path": board.to_string_lossy(),
    }))?;
    let document = opened
        .get("document")
        .cloned()
        .context("OpenDocument gave no document")?;
    let copy = out.join(format!("{stem}.kicad_pcb"));
    let saved = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.SaveCopyOfDocument",
        "document": document,
        "path": copy.to_string_lossy(),
        "options": {"overwrite": true, "include_project": true},
    }));
    let closed = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.CloseDocument",
        "document": document,
    }));
    saved?;
    closed?;
    let resaved = copy.with_extension("kicad_pro");
    fs::read(&resaved).with_context(|| format!("reading KiCad's resave {}", resaved.display()))
}

/// The project KiCad's New Project makes, the stem `new_board` is checked with.
pub const NEW_PROJECT_STEM: &str = "new-board";

/// The project file of KiCad's default project template, which `EnsureDefaultProjectTemplate`
/// writes into the user's templates folder and New Project copies.
const DEFAULT_TEMPLATE: &str = "{\n  \"meta\": {\n    \"version\": 1\n  }\n}\n";

/// `cargo xtask new-project`: KiCad's New Project into `corpus/edits/new-board.kicad_pro` and
/// `new-board.kicad_pcb`, the files `new_board` is checked against.
///
/// New Project (`KICAD_MANAGER_CONTROL::NewProject` with the default template, then
/// `KICAD_MANAGER_FRAME::CreateNewProject`) copies the template's project file under the new
/// name, loads it into a project of its own (`SCRATCH_PROJECT`) and saves it with
/// `SaveToFile( path, true )`, then writes the board stub. The project manager's template
/// chooser is a web view, so the steps are taken through the headless API server instead:
/// `OpenDocument` of the copied template loads it as `LoadProject` does, with no board, so no
/// board design settings are attached, as in the scratch project. A plain save would find
/// nothing changed, so `SetTextVariables` saves it twice, first with a variable and then
/// without, which leaves what the forced save writes. The board stub is the text
/// `CreateNewProject` formats.
pub fn new_project(root: &Path) -> Result<(), String> {
    new_project_inner(root).map_err(|e| format!("{e:#}"))
}

fn new_project_inner(root: &Path) -> anyhow::Result<()> {
    let work = root.join("target/tmp/new-project");
    fs::remove_dir_all(&work).ok();
    let config = work.join("config");
    let dir = work.join("project");
    for d in [&config, &dir] {
        fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    let pro = dir.join(format!("{NEW_PROJECT_STEM}.kicad_pro"));
    fs::write(&pro, DEFAULT_TEMPLATE)?;
    let mut api = KicadApi::start_server(None, "new-project", Some(&config))?;
    let opened = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.OpenDocument",
        "type": "DOCTYPE_PROJECT",
        "path": pro.to_string_lossy(),
    }))?;
    let document = opened
        .get("document")
        .cloned()
        .context("OpenDocument gave no document")?;
    for variables in [json!({"variables": {"NEW_PROJECT": "1"}}), json!({})] {
        api.request(&json!({
            "@type": "type.googleapis.com/kiapi.common.commands.SetTextVariables",
            "document": document,
            "variables": variables,
            "merge_mode": "MMM_REPLACE",
        }))?;
    }
    drop(api);
    let text = fs::read(&pro).with_context(|| format!("reading {}", pro.display()))?;
    if text == DEFAULT_TEMPLATE.as_bytes() {
        bail!("KiCad didn't save {}", pro.display());
    }
    let edits = root.join("corpus/edits");
    fs::write(edits.join(format!("{NEW_PROJECT_STEM}.kicad_pro")), &text)?;
    fs::write(
        edits.join(format!("{NEW_PROJECT_STEM}.kicad_pcb")),
        project::kicad_board_stub(root).map_err(|e| anyhow!(e))?,
    )?;
    fs::remove_dir_all(&work).ok();
    println!(
        "new-project: wrote corpus/edits/{NEW_PROJECT_STEM}.kicad_pro and .kicad_pcb with {}",
        oracle::installed_package().map_err(|e| anyhow!(e))?
    );
    Ok(())
}

/// The old board `migrated-project` pairs with the project KiCad migrates from its `.pro`.
const MIGRATED_SOURCE: &str = "vendor/kicad/qa/data/pcbnew/issue4257";

/// The stem of that pair in `corpus/edits`.
pub const MIGRATED_STEM: &str = "old-board-migrated";

/// `cargo xtask migrated-project`: KiCad's project manager migrates issue4257's legacy `.pro`
/// into `corpus/edits/old-board-migrated.kicad_pro`, beside a copy of the board, which isn't
/// resaved: an old board with a project file whose design settings are the `.pro`'s.
///
/// `OpenDocument` of the project with no `.kicad_pro` loads it as `LoadProject` does, with no
/// board: `PROJECT_FILE::LoadFromFile` migrates the `.pro` (`MigrateFromLegacy`) and no board
/// attaches its design settings. A plain save would find nothing changed, so `SetTextVariables`
/// saves it twice, first with a variable added and then with the variables it read, which
/// leaves what a forced save writes.
pub fn migrated_project(root: &Path) -> Result<(), String> {
    migrated_project_inner(root).map_err(|e| format!("{e:#}"))
}

fn migrated_project_inner(root: &Path) -> anyhow::Result<()> {
    let work = root.join("target/tmp/migrated-project");
    fs::remove_dir_all(&work).ok();
    let config = work.join("config");
    let dir = work.join("project");
    for d in [&config, &dir] {
        fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    let source = root.join(MIGRATED_SOURCE);
    fs::copy(
        source.with_extension("pro"),
        dir.join(format!("{MIGRATED_STEM}.pro")),
    )?;
    let pro = dir.join(format!("{MIGRATED_STEM}.kicad_pro"));
    let mut api = KicadApi::start_server(None, "migrated-project", Some(&config))?;
    let opened = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.OpenDocument",
        "type": "DOCTYPE_PROJECT",
        "path": pro.to_string_lossy(),
    }))?;
    let document = opened
        .get("document")
        .cloned()
        .context("OpenDocument gave no document")?;
    let read = api.request(&json!({
        "@type": "type.googleapis.com/kiapi.common.commands.GetTextVariables",
        "document": document,
    }))?;
    let variables =
        json!({"variables": read.get("variables").cloned().unwrap_or_else(|| json!({}))});
    let mut added = variables.clone();
    added["variables"]["MIGRATED_PROJECT"] = json!("1");
    for variables in [added, variables] {
        api.request(&json!({
            "@type": "type.googleapis.com/kiapi.common.commands.SetTextVariables",
            "document": document,
            "variables": variables,
            "merge_mode": "MMM_REPLACE",
        }))?;
    }
    drop(api);
    let text = fs::read(&pro).with_context(|| format!("reading {}", pro.display()))?;
    let edits = root.join("corpus/edits");
    fs::write(edits.join(format!("{MIGRATED_STEM}.kicad_pro")), &text)?;
    fs::copy(
        source.with_extension("kicad_pcb"),
        edits.join(format!("{MIGRATED_STEM}.kicad_pcb")),
    )?;
    fs::remove_dir_all(&work).ok();
    println!(
        "migrated-project: wrote corpus/edits/{MIGRATED_STEM}.kicad_pro and .kicad_pcb with {}",
        oracle::installed_package().map_err(|e| anyhow!(e))?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_is_named_by_its_stem() {
        assert_eq!(stem("corpus/edits/empty-styled.kicad_pro"), "empty-styled");
        assert_eq!(stem("x.kicad_pro"), "x");
        assert_eq!(stem("corpus/edits/bare.kicad_pcb"), "bare");
    }
}
