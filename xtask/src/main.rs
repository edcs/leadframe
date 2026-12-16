// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask`: the entry point for codegen, the corpus and oracle runs.

mod keywords;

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
        _ => {
            println!(
                "usage: cargo xtask <subcommand>\n\n\
                 subcommands:\n  gen-keywords   regenerate crates/lf-sexpr/src/keywords.rs from vendor/kicad/common/pcb.keywords"
            );
            ExitCode::SUCCESS
        }
    }
}
