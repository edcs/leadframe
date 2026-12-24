// Ported from KiCad: common/paths.cpp (PATHS::GetUserSettingsPath, PATHS::CalculateUserSettingsPath, PATHS::GetStockTemplatesPath), common/settings/settings_manager.cpp (SETTINGS_MANAGER::GetSettingsVersion), common/settings/common_settings.cpp (the `environment.vars` parameter) @ 717864d
// Deliberate differences: the platform's config directory is worked out from `HOME`, `XDG_CONFIG_HOME` and `APPDATA` as `KIPLATFORM::ENV::GetUserConfigPath` does, from a map of variables the caller gives rather than the process; the stock template path is found from the kicad-cli on `PATH` rather than from the running executable; only the string values of `environment.vars` are read, as KiCad's loader skips the others.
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

/// `PATHS::GetStockTemplatesPath` and the stock footprints of a KiCad installed under `prefix`:
/// the install's `share/kicad-nightly` or `share/kicad`, whichever has footprints.
pub fn install_under(prefix: &Path) -> Option<(PathBuf, PathBuf)> {
    ["kicad-nightly", "kicad"].iter().find_map(|name| {
        let share = prefix.join("share").join(name);
        let footprints = share.join("footprints");
        footprints
            .is_dir()
            .then(|| (footprints, share.join("template")))
    })
}

/// The prefixes a kicad-cli on `PATH` may be installed under: the one its link sits in, and the
/// one its link points to.
pub fn kicad_cli_prefixes(path_var: &str) -> Vec<PathBuf> {
    let mut prefixes = Vec::new();
    for dir in std::env::split_paths(path_var) {
        for name in ["kicad-cli", "kicad-cli-nightly"] {
            let exe = dir.join(name);
            if !exe.is_file() {
                continue;
            }
            let real = std::fs::canonicalize(&exe).unwrap_or_else(|_| exe.clone());
            for path in [&exe, &real] {
                // <prefix>/bin/kicad-cli
                if let Some(prefix) = path.parent().and_then(Path::parent)
                    && !prefixes.iter().any(|p| p == prefix)
                {
                    prefixes.push(prefix.to_path_buf());
                }
            }
        }
    }
    prefixes
}
