// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask`: the entry point for codegen, the corpus and oracle runs.

mod a11y;
mod census;
mod connectivity_check;
mod corpus;
mod font;
mod keywords;
mod kicad_gui;
mod kicad_ipc;
mod kicad_refs;
mod pending;
mod project_oracle;
mod render_check;
mod schema;
mod sets;
mod ts_types;
mod xtest;
mod yaml;

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits in the workspace");
    match std::env::args().nth(1).as_deref() {
        Some("gen-keywords") => match keywords::generate(root) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("gen-keywords: {e}");
                ExitCode::FAILURE
            }
        },
        Some("gen-font") => report("gen-font", font::generate(root)),
        Some("corpus") => report("corpus", corpus::generate(root)),
        Some("census") => report("census", census::run(root)),
        Some("pending") => report("pending", pending::run(root)),
        Some("oracle") => report("oracle", corpus::run_oracle(root)),
        Some("oracle-check") => {
            let record = std::env::args().nth(2).as_deref() == Some("--record");
            report("oracle-check", corpus::check_oracle(root, record))
        }
        Some("render-check") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            report("render-check", render_check::run(root, &args))
        }
        Some("connectivity-check") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            report("connectivity-check", connectivity_check::run(root, &args))
        }
        Some("project-oracle") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            report("project-oracle", project_oracle::run(root, &args))
        }
        Some("new-project") => report("new-project", project_oracle::new_project(root)),
        Some("migrated-project") => {
            report("migrated-project", project_oracle::migrated_project(root))
        }
        Some("kicad-refs") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            report("kicad-refs", kicad_refs::run(root, &args))
        }
        // Run by kicad-refs itself, once per look at the board editor's widgets.
        Some("kicad-gui-a11y") => report("kicad-gui-a11y", a11y::print_windows()),
        Some("schema") => report("schema", schema::run(root)),
        Some("ts-types") => report("ts-types", ts_types::run(root)),
        _ => {
            println!(
                "usage: cargo xtask <subcommand>\n\n\
                 subcommands:\n  gen-keywords   regenerate crates/lf-sexpr/src/keywords.rs from vendor/kicad/common/pcb.keywords\n  \
                 gen-font       regenerate crates/lf-board/src/font/newstroke.bin from vendor/kicad/common/newstroke_font.cpp\n  \
                 corpus         scan vendor/kicad boards into corpus/manifest.toml and corpus/projects.toml, and build kicad-yaml's examples (tier 2)\n  \
                 census         list the raw nodes each corpus board still keeps, by tier\n  \
                 pending        list the boards on each pending list of corpus/allowlist.toml, by class and reason\n  \
                 oracle         run kicad-cli over current-format boards into target/oracle/\n  \
                 project-oracle have KiCad resave each project of corpus/projects.toml into target/oracle/projects/ ([--only <stem>])\n  \
                 new-project    have KiCad's New Project make corpus/edits/new-board.kicad_pro and .kicad_pcb, which new_board is checked against\n  \
                 migrated-project  have KiCad's project manager migrate issue4257's .pro into corpus/edits/old-board-migrated.kicad_pro, beside its board\n  \
                 oracle-check   check the installed kicad-nightly is the one corpus/oracle.toml records (--record: record it)\n  \
                 render-check   compare each layer as Leadframe draws it with kicad-cli's SVG plot
                \x20               ([--set ci|tier1|tier2|all] [--board <path>]; ci is corpus/render.toml)
  \
                 connectivity-check   compare missing connections and dangling ends with kicad-cli's DRC report
                \x20               ([--set ci|tier1|tier2|all] [--board <path>]; ci is corpus/connectivity.toml)
  \
                 kicad-refs     have KiCad make the reference edits in corpus/edits and read corpus/setup-checks
                \x20               ([--only <name>] [--check])\n  \
                 schema         write the public interface's JSON Schemas to schemas/v0/\n  \
                 ts-types       write TypeScript types for the public interface to web/src/lib/api.ts, from schemas/v0/"
            );
            ExitCode::SUCCESS
        }
    }
}

fn report(name: &str, result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{name}: {e}");
            ExitCode::FAILURE
        }
    }
}
