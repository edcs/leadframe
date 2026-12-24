// Ported from KiCad: common/paths.cpp (PATHS::GetUserSettingsPath, PATHS::CalculateUserSettingsPath, PATHS::GetStockDataPath, PATHS::GetStockEDALibraryPath, PATHS::GetStockFootprintsPath, PATHS::GetStockTemplatesPath, PATHS::GetOSXKicadDataDir, PATHS::getWindowsKiCadRoot, getOSXBundleRoot), common/settings/settings_manager.cpp (SETTINGS_MANAGER::GetSettingsVersion), common/settings/common_settings.cpp (the `environment.vars` parameter) @ 717864d
// Deliberate differences: `data_dir`, `FOOTPRINTS_PIN` and the fetched library's paths are Leadframe's, not KiCad's; the platform's config directory is worked out from `HOME`, `XDG_CONFIG_HOME` and `APPDATA` as `KIPLATFORM::ENV::GetUserConfigPath` does, from a map of variables the caller gives rather than the process; the stock library path (`GetStockEDALibraryPath`) is found from the kicad-cli on `PATH`, or else in the folders KiCad's macOS and Windows installers use, rather than from the running executable, and Linux has no fixed folder in place of the compiled-in `KICAD_LIBRARY_DATA`; only the string values of `environment.vars` are read, as KiCad's loader skips the others.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The settings version of the pinned KiCad, `<major>.<minor>`.
pub const SETTINGS_VERSION: &str = "11.0";

/// `PATHS::CalculateUserSettingsPath`: `$KICAD_CONFIG_HOME`, or the platform's config directory
/// and `kicad`, then the settings version. `None` when there is no home to work from.
pub fn user_settings_path(env: &BTreeMap<String, String>) -> Option<PathBuf> {
    let base = match env.get("KICAD_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(home) => PathBuf::from(home),
        None => config_dir(env)?.join("kicad"),
    };
    Some(base.join(SETTINGS_VERSION))
}

fn config_dir(env: &BTreeMap<String, String>) -> Option<PathBuf> {
    let var = |name: &str| env.get(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        return var("APPDATA");
    }
    if cfg!(target_os = "macos") {
        return var("HOME").map(|h| h.join("Library/Preferences"));
    }
    var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
}

/// The `environment.vars` of `kicad_common.json` in the settings directory: variables the user
/// defined in KiCad's Configure Paths. A file that is missing or doesn't read gives none.
pub fn environment_vars(settings_dir: &Path) -> BTreeMap<String, String> {
    let Ok(text) = std::fs::read_to_string(settings_dir.join("kicad_common.json")) else {
        return BTreeMap::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return BTreeMap::new();
    };
    json["environment"]["vars"]
        .as_object()
        .map(|vars| {
            vars.iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// `PATHS::GetStockFootprintsPath` and `PATHS::GetStockTemplatesPath` of a KiCad whose stock
/// library path (`GetStockEDALibraryPath`) is `data`: its `footprints` and `template` folders,
/// when it has footprints.
pub fn stock_library_in(data: &Path) -> Option<(PathBuf, PathBuf)> {
    let footprints = data.join("footprints");
    footprints
        .is_dir()
        .then(|| (footprints, data.join("template")))
}

/// The platform whose installer layout [`standard_stock_dirs`] follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    /// Linux and the rest, where KiCad's data path is compiled in.
    Other,
}

impl Platform {
    /// The platform this build runs on.
    pub fn current() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Other
        }
    }
}

/// `PATHS::GetStockEDALibraryPath` for a KiCad installed where its installer puts it, as the
/// folders to try in order. `root` is the file system's root, or a test's fixture folder.
///
/// On macOS it is the bundle's `Contents/SharedSupport` (`GetOSXKicadDataDir`), for the bundle
/// in `/Applications/KiCad` where the disk image puts it, then in `/Applications`, then in
/// `~/Applications`. On Windows it is `KICAD_STOCK_DATA_HOME` when set, as `GetStockDataPath`
/// reads it, then the install's `share/kicad` (`getWindowsKiCadRoot`), the install being
/// `KiCad\<major>.<minor>` in `%ProgramFiles%`, or in `Program Files` under `root`. Elsewhere
/// there are none: KiCad's path is the one it was built with, and the kicad-cli on `PATH`
/// stands in for it.
pub fn standard_stock_dirs(
    platform: Platform,
    env: &BTreeMap<String, String>,
    root: &Path,
) -> Vec<PathBuf> {
    let var = |name: &str| env.get(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = Vec::new();
    match platform {
        Platform::MacOs => {
            let mut applications = vec![root.join("Applications")];
            if let Some(home) = var("HOME") {
                applications.push(home.join("Applications"));
            }
            for apps in applications {
                for bundle in [apps.join("KiCad").join("KiCad.app"), apps.join("KiCad.app")] {
                    dirs.push(macos_data_dir(&bundle));
                }
            }
        }
        Platform::Windows => {
            dirs.extend(var("KICAD_STOCK_DATA_HOME"));
            let mut program_files: Vec<PathBuf> = ["ProgramFiles", "ProgramW6432"]
                .iter()
                .filter_map(|n| var(n))
                .collect();
            program_files.push(root.join("Program Files"));
            for folder in program_files {
                dirs.push(
                    folder
                        .join("KiCad")
                        .join(SETTINGS_VERSION)
                        .join("share")
                        .join("kicad"),
                );
            }
        }
        Platform::Other => {}
    }
    let mut unique = Vec::new();
    for dir in dirs {
        if !unique.contains(&dir) {
            unique.push(dir);
        }
    }
    unique
}

/// `PATHS::GetOSXKicadDataDir`: a bundle's `Contents/SharedSupport`.
fn macos_data_dir(bundle: &Path) -> PathBuf {
    bundle.join("Contents").join("SharedSupport")
}

/// `getOSXBundleRoot`: the main `.app` bundle of an executable in one, the bundle of a helper
/// app inside it (`main.app/Contents/Applications/helper.app`) counting as the main one.
pub fn macos_bundle_root(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    if dir.file_name()? != "MacOS" {
        return None;
    }
    let bundle = dir.parent()?.parent()?;
    let name = |p: Option<&Path>| {
        p.and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
    };
    let applications = bundle.parent();
    let contents = applications.and_then(Path::parent);
    let main = contents.and_then(Path::parent);
    if name(applications).as_deref() == Some("Applications")
        && name(main).is_some_and(|n| n.to_lowercase().ends_with("app"))
    {
        return main.map(Path::to_path_buf);
    }
    Some(bundle.to_path_buf())
}

/// The stock library folders a kicad-cli on `PATH` may belong to, for the link and for what it
/// points to: the `Contents/SharedSupport` of the app bundle it sits in, and the `share/kicad`
/// and `share/kicad-nightly` of the prefix it is installed under (`<prefix>/bin/kicad-cli`).
pub fn kicad_cli_stock_dirs(path_var: &str) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push = |dir: PathBuf| {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };
    for dir in std::env::split_paths(path_var) {
        for name in ["kicad-cli", "kicad-cli-nightly", "kicad-cli.exe"] {
            let exe = dir.join(name);
            if !exe.is_file() {
                continue;
            }
            let real = std::fs::canonicalize(&exe).unwrap_or_else(|_| exe.clone());
            for path in [&exe, &real] {
                if let Some(bundle) = macos_bundle_root(path) {
                    push(macos_data_dir(&bundle));
                }
                if let Some(prefix) = path.parent().and_then(Path::parent) {
                    for share in ["kicad-nightly", "kicad"] {
                        push(prefix.join("share").join(share));
                    }
                }
            }
        }
    }
    dirs
}

/// The KiCad footprint library at the commit that goes with the pinned KiCad. Moving the KiCad
/// pin moves this one (`PORTING.md`), and `cargo xtask oracle-check` compares it with
/// `corpus/oracle.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FootprintsPin {
    /// The `kicad-footprints` commit.
    pub commit: &'static str,
    /// The SHA-256 of that commit's GitLab archive, `kicad-footprints-<commit>.tar.gz`.
    pub sha256: &'static str,
}

/// The `kicad-footprints` commit whose `.pretty` folders are the ones installed with the pinned
/// KiCad package.
pub const FOOTPRINTS_PIN: FootprintsPin = FootprintsPin {
    commit: "eccfd9e53926f0d28096f0b80a9e49ecb21f19f5",
    sha256: "5e4dc1c2ab4ea369850a4c71b6c37e70cae0614dd0ce9347896c53758b240a04",
};

/// Leadframe's data directory from a map of variables: `$LEADFRAME_DATA_DIR`, else
/// `$XDG_DATA_HOME/leadframe` or `~/.local/share/leadframe` on Linux, and
/// `~/Library/Application Support/leadframe` on macOS. `None` when there is no home to work from.
pub fn data_dir_in(env: &BTreeMap<String, String>) -> Option<PathBuf> {
    let var = |name: &str| env.get(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("LEADFRAME_DATA_DIR") {
        return Some(dir);
    }
    if cfg!(target_os = "macos") {
        return var("HOME").map(|h| h.join("Library/Application Support/leadframe"));
    }
    if cfg!(windows) {
        return var("APPDATA").map(|d| d.join("leadframe"));
    }
    var("XDG_DATA_HOME")
        .or_else(|| var("HOME").map(|h| h.join(".local/share")))
        .map(|d| d.join("leadframe"))
}

/// [`data_dir_in`] for this process. Without a home it is a `leadframe` folder in the working
/// directory.
pub fn data_dir() -> PathBuf {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    data_dir_in(&env).unwrap_or_else(|| PathBuf::from("leadframe"))
}

/// Where `leadframe libraries fetch` unpacks the pinned library under `data_dir`: a folder of
/// `.pretty` folders.
pub fn fetched_footprints_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("footprints").join(FOOTPRINTS_PIN.commit)
}
