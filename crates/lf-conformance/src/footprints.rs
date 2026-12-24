// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The footprint library the tests read: the folder `LEADFRAME_FOOTPRINT_DIR` names, such as the
//! one `leadframe libraries fetch` unpacks, or else the stock library of the installed
//! `kicad-nightly`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use lf_library::{
    Libraries, LibraryConfig, LibraryTable, TABLE_FILE_NAME, TableRow, format_table,
    versioned_env_var_name,
};

use crate::manifest::workspace_root;

/// The variable naming a folder of `.pretty` folders to read instead of the installed library.
pub const FOOTPRINT_DIR_VAR: &str = "LEADFRAME_FOOTPRINT_DIR";
/// The stock footprint library and table of the `kicad-nightly` package the oracle pins.
pub const STOCK_FOOTPRINTS: &str = "/usr/share/kicad-nightly/footprints";
pub const STOCK_TEMPLATE: &str = "/usr/share/kicad-nightly/template";

/// Where the library comes from.
#[derive(Debug, Clone)]
struct Source {
    footprints: PathBuf,
    /// The folder whose `fp-lib-table` is the stock table.
    template: PathBuf,
}

/// The footprint library the tests read, or why there is none, worked out once per process.
fn source() -> &'static Result<Source, String> {
    static SOURCE: OnceLock<Result<Source, String>> = OnceLock::new();
    SOURCE.get_or_init(
        || match std::env::var_os(FOOTPRINT_DIR_VAR).filter(|v| !v.is_empty()) {
            Some(dir) => {
                let footprints = PathBuf::from(dir);
                if !footprints.is_dir() {
                    return Err(format!(
                        "{FOOTPRINT_DIR_VAR} is {}, which isn't a folder",
                        footprints.display()
                    ));
                }
                let template = table_over(&footprints)?;
                Ok(Source {
                    footprints,
                    template,
                })
            }
            None => {
                let template = PathBuf::from(STOCK_TEMPLATE);
                if !Path::new(STOCK_FOOTPRINTS).is_dir()
                    || !template.join(TABLE_FILE_NAME).is_file()
                {
                    return Err(format!(
                        "KiCad's stock footprint library isn't at {STOCK_FOOTPRINTS} and \
                     {FOOTPRINT_DIR_VAR} isn't set"
                    ));
                }
                Ok(Source {
                    footprints: STOCK_FOOTPRINTS.into(),
                    template,
                })
            }
        },
    )
}

/// Writes a stand-in for KiCad's stock table over the `.pretty` folders of `footprints`, one row
/// per folder named after it, as `leadframe libraries fetch` lists them, and returns the folder
/// holding it. The rows are in name order where the stock table's aren't quite, and have no
/// descriptions; the chooser ranks libraries by name, not by row, so a search finds the same.
fn table_over(footprints: &Path) -> Result<PathBuf, String> {
    let mut folders: Vec<String> = std::fs::read_dir(footprints)
        .map_err(|e| format!("reading {}: {e}", footprints.display()))?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| n.ends_with(".pretty"))
        .collect();
    folders.sort();
    if folders.is_empty() {
        return Err(format!(
            "{FOOTPRINT_DIR_VAR} is {}, which holds no .pretty folders",
            footprints.display()
        ));
    }
    let var = versioned_env_var_name("FOOTPRINT_DIR");
    let rows = folders
        .iter()
        .map(|folder| TableRow {
            name: folder.trim_end_matches(".pretty").to_string(),
            kind: "KiCad".to_string(),
            uri: format!("${{{var}}}/{folder}"),
            ..TableRow::default()
        })
        .collect();
    let table = format_table(&LibraryTable {
        version: Some(7),
        rows,
    });
    // One folder per library folder, written whole and renamed into place, so runs at once
    // share it and none reads half a table.
    let key = crate::oracle::sha256_hex(footprints.as_os_str().as_encoded_bytes());
    let dir = workspace_root()
        .join("target/tmp")
        .join(format!("footprint-table-{}", &key[..16]));
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let file = dir.join(TABLE_FILE_NAME);
    let partial = dir.join(format!(".{TABLE_FILE_NAME}.{}", std::process::id()));
    std::fs::write(&partial, table).map_err(|e| format!("writing {}: {e}", partial.display()))?;
    std::fs::rename(&partial, &file).map_err(|e| format!("writing {}: {e}", file.display()))?;
    Ok(dir)
}

/// The libraries the GUI harness's KiCad reads: the global table of `xtask/kicad-gui-config`
/// (one row naming the stock table), with the footprint library the tests read as the install's.
/// `Err` says why there is none here.
pub fn harness_libraries() -> Result<Arc<Libraries>, String> {
    let source = source().clone()?;
    let settings = workspace_root().join("xtask/kicad-gui-config/11.0");
    Ok(Arc::new(Libraries::new(LibraryConfig {
        settings_dir: Some(settings),
        install_footprint_dir: Some(source.footprints),
        template_dir: Some(source.template),
        env: Default::default(),
        notice: None,
    })))
}
