// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask`: the entry point for codegen, the corpus and oracle runs.

mod corpus;
mod keywords;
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
        Some("corpus") => report("corpus", corpus::generate(root)),
        Some("oracle") => report("oracle", corpus::run_oracle(root)),
        _ => {
            println!(
                "usage: cargo xtask <subcommand>\n\n\
                 subcommands:\n  gen-keywords   regenerate crates/lf-sexpr/src/keywords.rs from vendor/kicad/common/pcb.keywords\n  \
                 corpus         scan vendor/kicad boards and write corpus/manifest.toml\n  \
                 oracle         run kicad-cli over current-format boards into target/oracle/"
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
