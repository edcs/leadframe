// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs `kicad-cli pcb upgrade --force` over the corpus and caches the output by input hash.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::manifest::Entry;

pub fn oracle_dir(root: &Path) -> PathBuf {
    root.join("target/oracle")
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Where the oracle's output for these input bytes is stored.
pub fn expected_path(root: &Path, input: &[u8]) -> PathBuf {
    oracle_dir(root)
        .join("expected")
        .join(format!("{}.kicad_pcb", sha256_hex(input)))
}

/// The oracle's output for these input bytes, or `None` when it hasn't been generated.
pub fn expected_text(root: &Path, input: &[u8]) -> Result<Option<String>, String> {
    let path = expected_path(root, input);
    if !path.exists() {
        return Ok(None);
    }
    fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("reading {path:?}: {e}"))
}

/// The kicad-cli to use: `LEADFRAME_KICAD_CLI`, then `kicad-cli-nightly`, then `kicad-cli`.
pub fn find_cli(env_value: Option<OsString>, path_var: Option<OsString>) -> Option<PathBuf> {
    if let Some(v) = env_value.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    let dirs: Vec<PathBuf> = path_var
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    ["kicad-cli-nightly", "kicad-cli"]
        .iter()
        .find_map(|name| dirs.iter().map(|d| d.join(name)).find(|p| p.is_file()))
}

/// [`find_cli`] over the process environment.
pub fn find_cli_from_env() -> Option<PathBuf> {
    find_cli(
        std::env::var_os("LEADFRAME_KICAD_CLI"),
        std::env::var_os("PATH"),
    )
}

pub fn cli_version(cli: &Path) -> Result<String, String> {
    let out = Command::new(cli)
        .arg("version")
        .output()
        .map_err(|e| format!("running {cli:?} version: {e}"))?;
    if !out.status.success() {
        return Err(format!("{cli:?} version exited with {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunSummary {
    pub generated: usize,
    pub cached: usize,
}

/// Upgrades every current-format board in `entries` and stores the result. Boards whose output
/// already exists are left alone. Records the CLI's version in `target/oracle/oracle.toml`.
pub fn run(root: &Path, entries: &[&Entry], cli: &Path) -> Result<RunSummary, String> {
    let version = cli_version(cli)?;
    let dir = oracle_dir(root);
    let work = dir.join("work");
    let expected_dir = dir.join("expected");
    for d in [&work, &expected_dir] {
        fs::create_dir_all(d).map_err(|e| format!("creating {d:?}: {e}"))?;
    }
    let mut summary = RunSummary::default();
    for entry in entries {
        let src = root.join(&entry.path);
        let input = fs::read(&src).map_err(|e| format!("reading {src:?}: {e}"))?;
        let stored = expected_path(root, &input);
        if stored.exists() {
            summary.cached += 1;
            continue;
        }
        let scratch = work.join(format!("{}.kicad_pcb", sha256_hex(&input)));
        fs::write(&scratch, &input).map_err(|e| format!("writing {scratch:?}: {e}"))?;
        let out = Command::new(cli)
            .args(["pcb", "upgrade", "--force"])
            .arg(&scratch)
            .output()
            .map_err(|e| format!("running {cli:?}: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "{} failed ({}): {}",
                entry.path,
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        fs::copy(&scratch, &stored).map_err(|e| format!("storing {stored:?}: {e}"))?;
        fs::remove_file(&scratch).ok();
        summary.generated += 1;
    }
    let record = format!("kicad_cli_version = {}\n", toml_string(&version));
    fs::write(dir.join("oracle.toml"), record).map_err(|e| format!("writing oracle.toml: {e}"))?;
    Ok(summary)
}

fn toml_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_of_empty_input() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn env_var_wins_over_path() {
        let got = find_cli(Some("/opt/kicad-cli".into()), Some("/nonexistent".into()));
        assert_eq!(got, Some(PathBuf::from("/opt/kicad-cli")));
    }

    #[test]
    fn nothing_found_is_none() {
        assert_eq!(find_cli(None, Some("/nonexistent".into())), None);
    }
}
