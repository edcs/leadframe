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

/// [`check_skips`] for a test that counts what it compared against the oracle (`what`, such as
/// "zone"). Nothing compared is a skip when boards had no oracle output and none is required,
/// and a failure when every board had output, since the gate then checked nothing.
pub fn check_compared(
    what: &str,
    compared: usize,
    skipped: usize,
    require: bool,
) -> Result<(), String> {
    if compared == 0 && skipped == 0 {
        return Err(format!(
            "no {what} was compared, though every board has oracle output"
        ));
    }
    check_skips(skipped, require)?;
    if compared == 0 {
        println!("no {what} compared: no board with one has oracle output");
    }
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
    /// The package whose cached output was thrown away because another one is installed now.
    pub cleared: Option<String>,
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
    let installed = installed_package().ok();
    let mut summary = RunSummary {
        cleared: clear_stale(root, installed.as_deref())?,
        ..RunSummary::default()
    };
    let dir = oracle_dir(root);
    let work = dir.join("work");
    let expected_dir = dir.join("expected");
    for d in [&work, &expected_dir] {
        fs::create_dir_all(d).map_err(|e| format!("creating {d:?}: {e}"))?;
    }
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
    let mut record = format!("kicad_cli_version = {}\n", toml_string(&version));
    if let Some(nevra) = &installed {
        record.push_str(&format!("package = {}\n", toml_string(nevra)));
    }
    fs::write(dir.join("oracle.toml"), record).map_err(|e| format!("writing oracle.toml: {e}"))?;
    Ok(summary)
}

/// The package recorded beside the cached output in `target/oracle/oracle.toml`, if any.
pub fn cached_package(root: &Path) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Record {
        package: Option<String>,
    }
    let text = fs::read_to_string(oracle_dir(root).join("oracle.toml")).ok()?;
    toml::from_str::<Record>(&text).ok()?.package
}

/// Throws away the cached oracle output (the corpus boards' and the re-saved boards', which share
/// `target/oracle/expected/`) when it wasn't made with the installed package, so output from an
/// older KiCad can't pass for the new one's. Returns what the cache was made with when it was
/// cleared ("unknown" when nothing was recorded). Does nothing when the installed package isn't
/// known, as without `rpm`.
pub fn clear_stale(root: &Path, installed: Option<&str>) -> Result<Option<String>, String> {
    let Some(installed) = installed else {
        return Ok(None);
    };
    let expected = oracle_dir(root).join("expected");
    if !expected.exists() {
        return Ok(None);
    }
    let cached = cached_package(root);
    if cached.as_deref() == Some(installed) {
        return Ok(None);
    }
    fs::remove_dir_all(&expected).map_err(|e| format!("clearing {expected:?}: {e}"))?;
    Ok(Some(cached.unwrap_or_else(|| "unknown".to_string())))
}

/// The RPM package the oracle's KiCad comes from.
pub const PACKAGE: &str = "kicad-nightly";

/// Where the package the corpus baselines were made with is recorded.
pub fn recorded_path(root: &Path) -> PathBuf {
    root.join("corpus/oracle.toml")
}

/// The installed oracle package's name, version, release and architecture, from `rpm`.
pub fn installed_package() -> Result<String, String> {
    let out = Command::new("rpm")
        .args([
            "-q",
            "--qf",
            "%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}",
            PACKAGE,
        ])
        .output()
        .map_err(|e| format!("running rpm: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{PACKAGE} isn't installed: {}",
            String::from_utf8_lossy(&out.stdout).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The package recorded in `corpus/oracle.toml`.
pub fn recorded_package(root: &Path) -> Result<String, String> {
    #[derive(serde::Deserialize)]
    struct Record {
        package: String,
    }
    let path = recorded_path(root);
    let text = fs::read_to_string(&path).map_err(|e| format!("reading {path:?}: {e}"))?;
    let record: Record = toml::from_str(&text).map_err(|e| format!("parsing {path:?}: {e}"))?;
    Ok(record.package)
}

/// The text of `corpus/oracle.toml` for a package.
pub fn record_text(package: &str) -> String {
    format!(
        "# The KiCad package the corpus baselines (corpus/allowlist.toml) were made with. CI\n\
         # checks the installed one against it; `cargo xtask oracle-check --record` rewrites it.\n\
         package = {}\n",
        toml_string(package)
    )
}

/// Why the installed package differs from the recorded one, with how to re-baseline; `None`
/// when they match.
pub fn package_mismatch(recorded: &str, installed: &str) -> Option<String> {
    (recorded != installed).then(|| {
        format!(
            "the oracle changed: the corpus baselines were made with {recorded}, but {installed} \
             is installed. To re-baseline: run `cargo xtask oracle`, which clears the output \
             cached from the old build and makes it again; run \
             `LEADFRAME_REQUIRE_ORACLE=1 cargo test -j 8 -p lf-conformance`, and for each board \
             a gate reports, change or add the corpus/allowlist.toml entry the failure prints, \
             until the tests pass; then run `cargo xtask oracle-check --record` and commit \
             corpus/allowlist.toml and corpus/oracle.toml."
        )
    })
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
    fn nothing_compared_skips_only_when_boards_were_skipped_and_not_required() {
        assert!(check_compared("zone", 3, 0, true).is_ok());
        assert!(check_compared("zone", 3, 2, false).is_ok());
        // No oracle output at all and none required: a skip, not a failure.
        assert!(check_compared("zone", 0, 5, false).is_ok());
        // Required, a skipped board fails whatever was compared.
        assert!(
            check_compared("zone", 0, 5, true)
                .unwrap_err()
                .contains("5 board(s)")
        );
        assert!(check_compared("zone", 3, 5, true).is_err());
        // Every board had output and still nothing was compared: the gate is vacuous.
        assert!(
            check_compared("zone", 0, 0, false)
                .unwrap_err()
                .contains("no zone")
        );
        assert!(check_compared("zone", 0, 0, true).is_err());
    }

    #[test]
    fn nothing_found_is_none() {
        assert_eq!(find_cli(None, Some("/nonexistent".into())), None);
    }

    #[test]
    fn a_changed_oracle_package_says_how_to_re_baseline() {
        let a = "kicad-nightly-10.99.0-1.20261214git2cd9f70.fc45.x86_64";
        let b = "kicad-nightly-10.99.0-1.20261215gitabcdef0.fc45.x86_64";
        assert_eq!(package_mismatch(a, a), None);
        let why = package_mismatch(a, b).unwrap();
        assert!(why.contains(a) && why.contains(b), "{why}");
        assert!(why.contains("cargo xtask oracle-check --record"), "{why}");
        assert!(why.contains("cargo xtask oracle`"), "{why}");
    }

    #[test]
    fn output_cached_from_another_package_is_cleared() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/oracle-stale");
        fs::remove_dir_all(&root).ok();
        let expected = oracle_dir(&root).join("expected");
        let cache = |package: Option<&str>| {
            fs::create_dir_all(&expected).unwrap();
            fs::write(expected.join("a.kicad_pcb"), "(kicad_pcb)").unwrap();
            let record = package.map_or(String::new(), |p| format!("package = \"{p}\"\n"));
            fs::write(
                oracle_dir(&root).join("oracle.toml"),
                format!("kicad_cli_version = \"10.99.0\"\n{record}"),
            )
            .unwrap();
        };
        let old = "kicad-nightly-10.99.0-1.20261214git2cd9f70.fc45.x86_64";
        let new = "kicad-nightly-10.99.0-1.20261215gitabcdef0.fc45.x86_64";

        cache(Some(old));
        assert_eq!(clear_stale(&root, Some(old)).unwrap(), None);
        assert!(expected.join("a.kicad_pcb").exists());
        assert_eq!(clear_stale(&root, None).unwrap(), None);
        assert!(expected.join("a.kicad_pcb").exists());
        assert_eq!(clear_stale(&root, Some(new)).unwrap().as_deref(), Some(old));
        assert!(!expected.exists());

        cache(None);
        assert_eq!(
            clear_stale(&root, Some(new)).unwrap().as_deref(),
            Some("unknown")
        );
        assert!(!expected.exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_recorded_package_reads_back() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/oracle-record");
        fs::create_dir_all(dir.join("corpus")).unwrap();
        let package = "kicad-nightly-10.99.0-1.fc45.x86_64";
        fs::write(recorded_path(&dir), record_text(package)).unwrap();
        assert_eq!(recorded_package(&dir).unwrap(), package);
        fs::remove_dir_all(&dir).ok();
    }
}
