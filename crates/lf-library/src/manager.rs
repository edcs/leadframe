// Ported from KiCad: common/libraries/library_manager.cpp (LIBRARY_MANAGER::DefaultGlobalTablePath, LIBRARY_MANAGER::StockTablePath, LIBRARY_MANAGER::CreateGlobalTable, LIBRARY_MANAGER::loadTables, LIBRARY_MANAGER::loadNestedTables, LIBRARY_MANAGER::Rows), common/libraries/library_table.cpp (LIBRARY_TABLE::LIBRARY_TABLE(wxFileName), LIBRARY_TABLE::IsReadOnly, LIBRARY_TABLE::Save), common/richio.cpp (PRETTIFIED_FILE_OUTPUTFORMATTER), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (the "Footprint library '%s' not found." message) @ 97647cd
// Deliberate differences: tables are read each time rows are asked for rather than held in a manager, so a change on disk shows at once; a missing global table is read as the first-run table `CreateGlobalTable` would write (one `Table` row named KiCad pointing at the stock table) without writing it; the traversal of nested tables and the merge of global and project rows are one pass, with KiCad's seen-set and its replace-in-place order; a table that can't be read or is referenced twice is listed as a row that doesn't load, where KiCad leaves it out; a nested table named by a disabled row is read for the seen-set and not listed, as in KiCad; rows of a type other than `KiCad` are listed as not loadable; `${PROJECTNAME}` and the date variables of `PROJECT::TextVarResolver` are not defined, only the board's text variables and `KIPRJMOD`; `LibraryConfig::from_variables` falls back to the library `leadframe libraries fetch` unpacked into Leadframe's data directory when KiCad isn't installed, or, when the pin has moved since, the newest copy an earlier Leadframe fetched with a notice to fetch again, which KiCad has no counterpart for; `write_table_file` doesn't check whether the file changed on disk since it was read, as an edit here reads the table straight before it writes it, and keeps no load stamp.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::env::{expand, versioned_env_var_name};
use crate::settings::{
    FOOTPRINTS_PIN, Platform, data_dir_in, environment_vars, fetched_footprints_dir,
    kicad_cli_stock_dirs, standard_stock_dirs, stock_library_in, user_settings_path,
};
use crate::table::{LibraryTable, TableRow, parse_table};

/// The name of a footprint library table file.
pub const TABLE_FILE_NAME: &str = "fp-lib-table";

/// Where KiCad's settings and installed libraries are, and the process environment, for one
/// [`Libraries`]. Tests build one by hand so they never read the real settings.
#[derive(Debug, Clone, Default)]
pub struct LibraryConfig {
    /// The user settings directory (`.../kicad/11.0`), holding the global `fp-lib-table` and
    /// `kicad_common.json`.
    pub settings_dir: Option<PathBuf>,
    /// KiCad's own `footprints` folder, the value of `KICAD11_FOOTPRINT_DIR` by default.
    pub install_footprint_dir: Option<PathBuf>,
    /// KiCad's `template` folder, which holds the stock `fp-lib-table`.
    pub template_dir: Option<PathBuf>,
    /// The process environment, as it was when the config was made.
    pub env: BTreeMap<String, String>,
    /// Something the user should know about where the libraries come from, such as a fetched
    /// library older than this Leadframe's pin.
    pub notice: Option<String>,
}

impl LibraryConfig {
    /// The config of this machine: the settings directory as KiCad finds it, and the install by
    /// `KICAD11_FOOTPRINT_DIR` and `KICAD11_TEMPLATE_DIR`, then the kicad-cli on `PATH`, then
    /// the folders KiCad's installer uses on this platform.
    pub fn from_environment() -> LibraryConfig {
        LibraryConfig::from_variables(std::env::vars().collect())
    }

    /// [`from_environment`](Self::from_environment) for a map of variables.
    pub fn from_variables(env: BTreeMap<String, String>) -> LibraryConfig {
        let root = if cfg!(windows) {
            let drive = env
                .get("SystemDrive")
                .filter(|d| !d.is_empty())
                .cloned()
                .unwrap_or_else(|| "C:".to_string());
            PathBuf::from(format!("{drive}\\"))
        } else {
            PathBuf::from("/")
        };
        let installs = standard_stock_dirs(Platform::current(), &env, &root);
        LibraryConfig::from_variables_with(env, &installs)
    }

    /// [`from_variables`](Self::from_variables) with the stock library folders to try after the
    /// kicad-cli on `PATH` given, so a test can lay out any platform's install. When KiCad's
    /// install isn't found and `leadframe libraries fetch` has unpacked the pinned library, the
    /// config points at Leadframe's data directory instead: the fetched folders are the install,
    /// and the global table is the one the fetch wrote there. When the pinned commit hasn't been
    /// fetched but an older one has, as after an upgrade moves the pin, the newest older copy is
    /// used and [`notice`](Self::notice) says to fetch again.
    pub fn from_variables_with(
        mut env: BTreeMap<String, String>,
        installs: &[PathBuf],
    ) -> LibraryConfig {
        let settings_dir = user_settings_path(&env);

        let footprint_var = versioned_env_var_name("FOOTPRINT_DIR");
        let template_var = versioned_env_var_name("TEMPLATE_DIR");
        let mut install_footprint_dir = env
            .get(&footprint_var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let mut template_dir = env
            .get(&template_var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);

        if install_footprint_dir.is_none() || template_dir.is_none() {
            let path = env.get("PATH").cloned().unwrap_or_default();
            let installed = kicad_cli_stock_dirs(&path)
                .iter()
                .chain(installs)
                .find_map(|dir| stock_library_in(dir));
            if let Some((footprints, template)) = installed {
                install_footprint_dir.get_or_insert(footprints);
                template_dir.get_or_insert(template);
            }
        }

        if install_footprint_dir.is_none()
            && let Some(data) = data_dir_in(&env)
        {
            let pinned = fetched_footprints_dir(&data);
            // After an upgrade moves the pin, the copy an earlier Leadframe fetched stands in
            // until the user fetches again, so the data directory's table keeps loading.
            let fetched = if pinned.is_dir() {
                Some((pinned, None))
            } else {
                newest_older_fetch(&data).map(|older| {
                    let commit = older
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let notice = format!(
                        "The fetched footprint library is commit {commit}; this Leadframe pins \
                         {}. Run `leadframe libraries fetch` to update it.",
                        FOOTPRINTS_PIN.commit
                    );
                    (older, Some(notice))
                })
            };
            if let Some((fetched, notice)) = fetched {
                // The fetched table's rows name the footprint variable, which is the fetched
                // folder here: an empty one in the environment would hide it.
                env.remove(&footprint_var);
                return LibraryConfig {
                    settings_dir: Some(data),
                    install_footprint_dir: Some(fetched),
                    template_dir,
                    env,
                    notice,
                };
            }
        }

        LibraryConfig {
            settings_dir,
            install_footprint_dir,
            template_dir,
            env,
            notice: None,
        }
    }

    /// KiCad's own global table, when there is one and this config reads the fetched library's
    /// table in its place because KiCad's install wasn't found. It is never written; its rows
    /// just don't show until KiCad is found.
    pub fn kicad_table_set_aside(&self) -> Option<PathBuf> {
        let kicad = user_settings_path(&self.env)?;
        if self.settings_dir.as_ref() == Some(&kicad) {
            return None;
        }
        Some(kicad.join(TABLE_FILE_NAME)).filter(|f| f.is_file())
    }
}

/// The most recently changed folder under `data/footprints` other than the pinned commit's that
/// holds a `.pretty` folder: a library an earlier Leadframe fetched. A folder whose name starts
/// with a dot, such as a fetch's leftover `.fetch-*` scratch folder, is skipped. Only the disk
/// is read.
fn newest_older_fetch(data: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(data.join("footprints")).ok()?;
    entries
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && name != FOOTPRINTS_PIN.commit
        })
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| holds_a_library(&e.path()))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max()
        .map(|(_, path)| path)
}

/// Whether `dir` holds at least one `.pretty` folder.
fn holds_a_library(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|e| {
            e.file_name().to_string_lossy().ends_with(".pretty")
                && e.file_type().is_ok_and(|t| t.is_dir())
        })
    })
}

/// Which table a row came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Global,
    Project,
}

/// A library row as KiCad would list it, with whether it loads and why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRow {
    pub name: String,
    pub scope: Scope,
    /// The row's `type`, such as `KiCad`. `Table` for a table that couldn't be read.
    pub kind: String,
    /// The URI as the table has it, with its variables.
    pub uri: String,
    /// The library's folder with the variables expanded, for a row of type `KiCad` whose
    /// variables are all defined.
    pub path: Option<PathBuf>,
    pub description: String,
    pub disabled: bool,
    pub hidden: bool,
    pub loads: bool,
    /// Why the row doesn't load, in KiCad's words where it has them.
    pub error: Option<String>,
}

/// The footprint library tables of one KiCad configuration.
#[derive(Debug, Clone)]
pub struct Libraries {
    config: LibraryConfig,
    /// The catalogs read so far, by library folder.
    pub(crate) cache: crate::catalog::LibraryCache,
}

impl Libraries {
    pub fn new(config: LibraryConfig) -> Libraries {
        Libraries {
            config,
            cache: Default::default(),
        }
    }

    pub fn config(&self) -> &LibraryConfig {
        &self.config
    }

    /// The libraries KiCad would list for a board in `board_dir`: the global table's rows in
    /// table order, then the project table's, a project row replacing the global row of the same
    /// name where that sits. Nested tables are followed in place. `text_vars` are the project's
    /// text variables.
    pub fn rows(
        &self,
        board_dir: Option<&Path>,
        text_vars: &BTreeMap<String, String>,
    ) -> Vec<ResolvedRow> {
        let lookup = self.lookup(board_dir, text_vars);

        let mut walk = Walk {
            vars: &lookup,
            out: Vec::new(),
        };

        // The global table, or KiCad's first-run table when there is none.
        let global_file = self
            .config
            .settings_dir
            .as_ref()
            .map(|d| d.join(TABLE_FILE_NAME));
        match global_file.as_ref().filter(|f| f.is_file()) {
            Some(file) => walk.root(file, Scope::Global),
            None => {
                if let Some(table) = self.first_run_table() {
                    walk.table(
                        Path::new(TABLE_FILE_NAME),
                        &table,
                        Scope::Global,
                        false,
                        true,
                        &mut HashSet::new(),
                    );
                }
            }
        }

        if let Some(dir) = board_dir {
            let file = dir.join(TABLE_FILE_NAME);
            if file.is_file() {
                walk.root(&file, Scope::Project);
            }
        }

        // `LIBRARY_MANAGER::Rows`: a later row of the same name replaces the earlier one, which
        // keeps its place in the order.
        let mut order: Vec<ResolvedRow> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for row in walk.out {
            let table_error = row.kind == "Table";
            match index.get(&row.name) {
                Some(&at) if !table_error => order[at] = row,
                _ => {
                    index.insert(row.name.clone(), order.len());
                    order.push(row);
                }
            }
        }
        order
    }

    /// A variable's value as a library path of the board in `board_dir` reads it: `KIPRJMOD`,
    /// the project's text variables, the environment, the settings' variables, then KiCad's
    /// install.
    fn lookup<'a>(
        &'a self,
        board_dir: Option<&Path>,
        text_vars: &'a BTreeMap<String, String>,
    ) -> impl Fn(&str) -> Option<String> + 'a {
        let settings_vars = self
            .config
            .settings_dir
            .as_deref()
            .map(environment_vars)
            .unwrap_or_default();
        let defaults = self.install_defaults();
        let kiprjmod = board_dir.map(|d| d.to_string_lossy().into_owned());
        move |name: &str| -> Option<String> {
            if name == "KIPRJMOD"
                && let Some(dir) = &kiprjmod
            {
                return Some(dir.clone());
            }
            text_vars
                .get(name)
                .or_else(|| self.config.env.get(name))
                .or_else(|| settings_vars.get(name))
                .or_else(|| defaults.get(name))
                .cloned()
        }
    }

    /// One table's own rows, as KiCad's Manage Footprint Libraries shows a tab: a `Table` row
    /// as it stands and not the rows of the table it names, and disabled rows too. A missing
    /// table is what [`Libraries::table_for_edit`] starts from.
    pub fn table_rows(
        &self,
        scope: Scope,
        board_dir: Option<&Path>,
        text_vars: &BTreeMap<String, String>,
    ) -> Result<Vec<ResolvedRow>, String> {
        let dir = match scope {
            Scope::Global => self.config.settings_dir.as_deref(),
            Scope::Project => board_dir,
        };
        let (file, table) = match dir.map(|d| d.join(TABLE_FILE_NAME)) {
            Some(file) if file.exists() => {
                let file = resolve_symlinks(&file);
                let table = read_table_file(&file)?;
                (file, table)
            }
            _ => {
                let first_run = (scope == Scope::Global)
                    .then(|| self.first_run_table())
                    .flatten();
                (
                    PathBuf::from(TABLE_FILE_NAME),
                    first_run.unwrap_or_default(),
                )
            }
        };
        let lookup = self.lookup(board_dir, text_vars);
        let walk = Walk {
            vars: &lookup,
            out: Vec::new(),
        };
        Ok(table
            .rows
            .iter()
            .map(|row| {
                if row.kind != "Table" {
                    return walk.resolve(row, scope, row.hidden);
                }
                let read = read_table_file(&walk.nested_table(&file, &row.uri));
                ResolvedRow {
                    description: row.description.clone(),
                    disabled: row.disabled,
                    hidden: row.hidden,
                    loads: !row.disabled && read.is_ok(),
                    error: read.err().filter(|_| !row.disabled),
                    ..unreadable_table(&row.name, &row.uri, scope, String::new())
                }
            })
            .collect())
    }

    /// The variables the table editor lists under "Available path substitutions", by name: each
    /// one a URI of `uris` names, with `KIPRJMOD` and KiCad's footprint and 3D model folders,
    /// and its value, empty when nothing defines it.
    pub fn path_variables<'u>(
        &self,
        board_dir: Option<&Path>,
        uris: impl IntoIterator<Item = &'u str>,
    ) -> Vec<(String, String)> {
        let mut names: BTreeSet<String> = [
            "KIPRJMOD".to_string(),
            versioned_env_var_name("FOOTPRINT_DIR"),
            versioned_env_var_name("3DMODEL_DIR"),
        ]
        .into();
        for uri in uris {
            names.extend(referenced_variables(uri));
        }
        let no_text_vars = BTreeMap::new();
        let lookup = self.lookup(board_dir, &no_text_vars);
        names
            .into_iter()
            .map(|name| {
                let value = lookup(&name).unwrap_or_default();
                (name, value)
            })
            .collect()
    }

    /// The file of the table an edit of `scope` writes: `fp-lib-table` in the settings
    /// directory for the global table, beside the board for the project's. `None` for the
    /// global table when the settings directory doesn't exist, and for the project's without a
    /// board folder.
    pub fn table_file(&self, scope: Scope, board_dir: Option<&Path>) -> Option<PathBuf> {
        match scope {
            Scope::Global => self
                .config
                .settings_dir
                .as_ref()
                .filter(|d| d.is_dir())
                .map(|d| d.join(TABLE_FILE_NAME)),
            Scope::Project => board_dir.map(|d| d.join(TABLE_FILE_NAME)),
        }
    }

    /// The rows of the table file `file` of `scope`, as an edit starts from them: the file's own
    /// rows, a `Table` row as it stands and not the rows of the table it names. A missing
    /// project table is a new empty one; a missing global table is the first-run table KiCad
    /// would have written at start-up. A file that is there but can't be read is refused, as
    /// `LIBRARY_TABLE::Save` refuses to overwrite it.
    pub fn table_for_edit(&self, file: &Path, scope: Scope) -> Result<LibraryTable, String> {
        if !file.exists() {
            return Ok(match scope {
                Scope::Global => self.first_run_table().unwrap_or_default(),
                Scope::Project => LibraryTable::default(),
            });
        }
        read_table_file(file).map_err(|_| {
            format!(
                "Library table '{}' cannot be read, so it was not overwritten. Fix or remove \
                 the file by hand.",
                file.display()
            )
        })
    }

    /// The variables KiCad defines itself, at their install defaults.
    fn install_defaults(&self) -> BTreeMap<String, String> {
        let mut defaults = BTreeMap::new();
        if let Some(dir) = &self.config.install_footprint_dir {
            defaults.insert(
                versioned_env_var_name("FOOTPRINT_DIR"),
                dir.to_string_lossy().into_owned(),
            );
        }
        if let Some(dir) = &self.config.template_dir {
            defaults.insert(
                versioned_env_var_name("TEMPLATE_DIR"),
                dir.to_string_lossy().into_owned(),
            );
        }
        defaults
    }

    /// `CreateGlobalTable` with the default libraries: one `Table` row named KiCad that points at
    /// the stock table, when there is one.
    fn first_run_table(&self) -> Option<LibraryTable> {
        let stock = self.config.template_dir.as_ref()?.join(TABLE_FILE_NAME);
        if !stock.is_file() {
            return None;
        }
        Some(LibraryTable {
            version: Some(7),
            rows: vec![TableRow {
                name: "KiCad".to_string(),
                kind: "Table".to_string(),
                uri: stock.to_string_lossy().into_owned(),
                description: "KiCad Default Libraries".to_string(),
                ..TableRow::default()
            }],
        })
    }
}

/// `LIBRARY_TABLE::LIBRARY_TABLE(wxFileName)`: a missing file is an error, an empty one is a new
/// empty table, anything else parses. A parse error names the file.
pub fn read_table_file(path: &Path) -> Result<LibraryTable, String> {
    let text = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "The library table path '{}' does not exist",
                path.display()
            ));
        }
        Err(e) => return Err(format!("{e} reading library table {}", path.display())),
    };
    if text.is_empty() {
        return Ok(LibraryTable::default());
    }
    let text = String::from_utf8(text).map_err(|_| {
        format!(
            "An unexpected error occurred while reading library table {}",
            path.display()
        )
    })?;
    parse_table(&text).map_err(|e| {
        if e.message.ends_with("reading library table") {
            format!("{} {}", e.message, path.display())
        } else {
            format!("{} in {}", e.message, path.display())
        }
    })
}

/// `LIBRARY_TABLE::Save`: writes `table` to `file` in KiCad's format. A read-only file is
/// refused. The file it replaces is kept beside it as `<file>.bak`, as best it can be. The
/// table goes to a temporary file beside the target, a symbolic link followed, which is then
/// renamed over it, so a failed write leaves the old file whole.
///
/// Nothing is cached to drop: tables are read again each time rows are asked for, and a
/// library's catalog is cached by its folder, which a row's name or a table doesn't change.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_table_file(file: &Path, table: &LibraryTable) -> Result<(), String> {
    if std::fs::metadata(file).is_ok_and(|m| m.permissions().readonly()) {
        return Err(format!("Library table '{}' is read-only", file.display()));
    }
    // Non-fatal, as in KiCad: the old file is still there, and the write below is atomic.
    if let Ok(old) = std::fs::read(file) {
        let mut bak = file.as_os_str().to_owned();
        bak.push(".bak");
        let _ = lf_pcb_io::save_atomic(Path::new(&bak), &String::from_utf8_lossy(&old));
    }
    let target = resolve_symlinks(file);
    lf_pcb_io::save_atomic(&target, &crate::table::format_table(table))
        .map_err(|e| format!("Write failed to '{}': {e}", target.display()))
}

/// [`write_table_file`] where there is no file system.
#[cfg(target_arch = "wasm32")]
pub fn write_table_file(file: &Path, _table: &LibraryTable) -> Result<(), String> {
    Err(format!(
        "Library table '{}' can't be written: this build has no file system",
        file.display()
    ))
}

struct Walk<'a> {
    vars: &'a dyn Fn(&str) -> Option<String>,
    out: Vec<ResolvedRow>,
}

impl Walk<'_> {
    /// A root table file: read, and walked with its own seen-set.
    fn root(&mut self, file: &Path, scope: Scope) {
        let file = resolve_symlinks(file);
        match read_table_file(&file) {
            Ok(table) => {
                let mut seen = HashSet::new();
                self.table(&file, &table, scope, false, true, &mut seen);
            }
            Err(error) => self.out.push(unreadable_table(
                &file.file_name().map_or_else(
                    || TABLE_FILE_NAME.to_string(),
                    |n| n.to_string_lossy().into(),
                ),
                "",
                scope,
                error,
            )),
        }
    }

    /// `loadNestedTables`' `processOneTable` and `Rows`' `processTable` in one pass. `emit` is
    /// false under a disabled row: the tables are still read, for the seen-set.
    fn table(
        &mut self,
        path: &Path,
        table: &LibraryTable,
        scope: Scope,
        parent_hidden: bool,
        emit: bool,
        seen: &mut HashSet<PathBuf>,
    ) {
        seen.insert(path.to_path_buf());
        for row in &table.rows {
            let hidden = row.hidden || parent_hidden;
            if row.kind == "Table" {
                let file = self.nested_table(path, &row.uri);
                let listed = emit && !row.disabled;
                if seen.contains(&file) {
                    if listed {
                        self.out.push(unreadable_table(
                            &row.name,
                            &row.uri,
                            scope,
                            "A reference to this library table already exists".to_string(),
                        ));
                    }
                    continue;
                }
                match read_table_file(&file) {
                    Ok(child) => self.table(&file, &child, scope, hidden, listed, seen),
                    Err(error) => {
                        seen.insert(file);
                        if listed {
                            self.out
                                .push(unreadable_table(&row.name, &row.uri, scope, error));
                        }
                    }
                }
            } else if emit {
                let resolved = self.resolve(row, scope, hidden);
                self.out.push(resolved);
            }
        }
    }

    /// The file a `Table` row of the table at `path` names, a relative one beside it.
    fn nested_table(&self, path: &Path, uri: &str) -> PathBuf {
        let mut file = PathBuf::from(expand(uri, self.vars));
        if file.is_relative()
            && let Some(dir) = path.parent()
        {
            file = dir.join(file);
        }
        resolve_symlinks(&file)
    }

    fn resolve(&self, row: &TableRow, scope: Scope, hidden: bool) -> ResolvedRow {
        let mut resolved = ResolvedRow {
            name: row.name.clone(),
            scope,
            kind: row.kind.clone(),
            uri: row.uri.clone(),
            path: None,
            description: row.description.clone(),
            disabled: row.disabled,
            hidden,
            loads: false,
            error: None,
        };

        if row.kind != "KiCad" {
            if !row.disabled {
                resolved.error = Some(format!(
                    "Library type '{}' is not supported; only KiCad's .pretty folders are read",
                    row.kind
                ));
            }
            return resolved;
        }

        let expanded = expand(&row.uri, self.vars);
        if let Some(name) = undefined_variable(&expanded) {
            if !row.disabled {
                resolved.error = Some(format!(
                    "The variable {name} is not defined, so the library path '{expanded}' \
                     can't be found"
                ));
            }
            return resolved;
        }

        let mut path = PathBuf::from(&expanded);
        if path.is_relative()
            && let Ok(cwd) = std::env::current_dir()
        {
            path = cwd.join(path);
        }
        resolved.path = Some(path.clone());
        if row.disabled {
            return resolved;
        }
        if path.is_dir() {
            resolved.loads = true;
        } else {
            resolved.error = Some(format!("Footprint library '{}' not found.", path.display()));
        }
        resolved
    }
}

fn unreadable_table(name: &str, uri: &str, scope: Scope, error: String) -> ResolvedRow {
    ResolvedRow {
        name: name.to_string(),
        scope,
        kind: "Table".to_string(),
        uri: uri.to_string(),
        path: None,
        description: String::new(),
        disabled: false,
        hidden: false,
        loads: false,
        error: Some(error),
    }
}

/// The names of the `${NAME}` and `$(NAME)` references in `text`, in order.
fn referenced_variables(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut names = Vec::new();
    let mut i = 0;
    while i + 2 < chars.len() {
        if chars[i] == '$' && (chars[i + 1] == '{' || chars[i + 1] == '(') {
            let closer = if chars[i + 1] == '{' { '}' } else { ')' };
            let rest = &chars[i + 2..];
            if let Some(end) = rest.iter().position(|&c| c == closer) {
                let name: String = rest[..end].iter().collect();
                if !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == ':')
                {
                    names.push(name);
                }
            }
        }
        i += 1;
    }
    names
}

/// The name of a reference that expansion left in `text`.
fn undefined_variable(text: &str) -> Option<String> {
    referenced_variables(text).into_iter().next()
}

/// `WX_FILENAME::ResolvePossibleSymlinks`, where the file exists.
fn resolve_symlinks(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
