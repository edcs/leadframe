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

/// Name of the environment variable that turns skipped boards into a failure (set in CI).
pub const REQUIRE_ORACLE_VAR: &str = "LEADFRAME_REQUIRE_ORACLE";

/// Decides what to do about boards with no oracle output. With `require` set (CI), any skip is
/// an error, so an empty or missing cache can't pass vacuously.
pub fn check_skips(skipped: usize, require: bool) -> Result<(), String> {
    if skipped == 0 {
        return Ok(());
    }
    if require {
        return Err(format!(
            "{skipped} board(s) have no oracle output and {REQUIRE_ORACLE_VAR} is set"
        ));
    }
    println!(
        "skipped {skipped} board(s) with no oracle output; run `cargo xtask oracle` with kicad-cli installed"
    );
    Ok(())
}

/// True when [`REQUIRE_ORACLE_VAR`] is set to anything but empty or `0`.
pub fn require_oracle_from_env() -> bool {
    std::env::var(REQUIRE_ORACLE_VAR).is_ok_and(|v| !v.is_empty() && v != "0")
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunSummary {
    pub generated: usize,
    pub cached: usize,
}

/// The oracle's output for these input bytes: the stored one, or the result of running
/// `kicad-cli pcb upgrade --force` on a copy, which is then stored under the input's hash.
pub fn upgrade_bytes(root: &Path, input: &[u8], cli: &Path) -> Result<String, String> {
    let stored = expected_path(root, input);
    if let Some(text) = expected_text(root, input)? {
        return Ok(text);
    }
    let dir = oracle_dir(root);
    let work = dir.join("work");
    for d in [&work, &dir.join("expected")] {
        fs::create_dir_all(d).map_err(|e| format!("creating {d:?}: {e}"))?;
    }
    let scratch = work.join(format!("{}.kicad_pcb", sha256_hex(input)));
    fs::write(&scratch, input).map_err(|e| format!("writing {scratch:?}: {e}"))?;
    let out = Command::new(cli)
        .args(["pcb", "upgrade", "--force"])
        .arg(&scratch)
        .output()
        .map_err(|e| format!("running {cli:?}: {e}"))?;
    if !out.status.success() {
        fs::remove_file(&scratch).ok();
        return Err(format!(
            "kicad-cli failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    fs::copy(&scratch, &stored).map_err(|e| format!("storing {stored:?}: {e}"))?;
    fs::remove_file(&scratch).ok();
    fs::read_to_string(&stored).map_err(|e| format!("reading {stored:?}: {e}"))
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
        upgrade_bytes(root, &input, cli).map_err(|e| format!("{}: {e}", entry.path))?;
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
    fn skips_pass_unless_required() {
        assert!(check_skips(0, true).is_ok());
        assert!(check_skips(5, false).is_ok());
        assert!(check_skips(5, true).unwrap_err().contains("5 board(s)"));
    }

    #[test]
    fn nothing_found_is_none() {
        assert_eq!(find_cli(None, Some("/nonexistent".into())), None);
    }
}
