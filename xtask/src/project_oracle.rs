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
//! The resave is keyed by the SHA-256 of the project's bytes followed by its board's
//! ([`project::project_key`]), and the folder is cleared when the installed KiCad package isn't
//! the one recorded beside it.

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
    let mut projects: Vec<String> = ProjectSet::load(root)
        .map_err(|e| anyhow!(e))?
        .projects
        .into_iter()
        .map(|p| p.path)
        .collect();
    if let Some(only) = &only {
        projects.retain(|p| stem(p) == only);
        if projects.is_empty() {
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
        let stored =
            project::cached_path(root, &project::project_key(&project_bytes, &board_bytes));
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
                fs::write(&stored, resaved)
                    .with_context(|| format!("storing {}", stored.display()))?;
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

/// The file stem of a project's path, which `--only` names it by.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".kicad_pro").unwrap_or(name)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_is_named_by_its_stem() {
        assert_eq!(stem("corpus/edits/empty-styled.kicad_pro"), "empty-styled");
        assert_eq!(stem("x.kicad_pro"), "x");
    }
}
