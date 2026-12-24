// Ported from KiCad: pcbnew/footprint_info_impl.cpp (FOOTPRINT_INFO_IMPL::load, FOOTPRINT_LIST_IMPL::loadFootprints), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (FP_CACHE::Load, PCB_IO_KICAD_SEXPR::FootprintLoad), pcbnew/footprint.cpp (FOOTPRINT::GetNumberedPadCount, FOOTPRINT::GetUniquePadNumbers) @ 717864d
// Deliberate differences: KiCad sorts one footprint list over every library, and a library with a file that doesn't read fails to load as a whole; here each library keeps the footprints that read, in name order, and the files that didn't are listed in `Catalog::errors`; a library is read again when its folder's modification time changes, where KiCad also hashes its files' times; the files are read on up to eight threads, and a thread that wants a folder another thread is reading waits for that read, as a chooser waits for KiCad's shared preload; `preload` reads the libraries of a board without its project's text variables, which only warms the cache; the pad counts are `GetNumberedPadCount` and the size of `GetUniquePadNumbers`, which is what the pinned `FOOTPRINT_INFO_IMPL::load` records
// SPDX-License-Identifier: GPL-3.0-or-later

//! The footprints of the libraries a board sees: a catalog of what each holds, read in the
//! background of a command and cached, and the text of one footprint file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use lf_board::{Board, BoardItem, Footprint, LayerSet, Pad, PadAttrib};
use lf_pcb_io::read_footprint;

use crate::manager::{Libraries, ResolvedRow};

/// The most threads that read footprint files at once.
const MAX_THREADS: usize = 8;

/// The extension of a footprint file.
const FOOTPRINT_EXTENSION: &str = "kicad_mod";

/// What the footprint chooser knows about a footprint without placing it: the fields of
/// `FOOTPRINT_INFO_IMPL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    /// The library's nickname.
    pub library: String,
    /// The footprint's name: its file's name without `.kicad_mod`.
    pub name: String,
    /// `GetLibDescription`.
    pub description: String,
    /// `GetKeywords`.
    pub keywords: String,
    /// `GetNumberedPadCount`: the pads that map to a schematic pin. A pad counts when it is on
    /// copper, isn't a non-plated hole and its number is digits, up to two letters then digits,
    /// or two such numbers joined by an underscore (which count as two). Pads that share a
    /// number count once.
    pub pad_count: usize,
    /// `GetUniquePadNumbers().size()`: the distinct numbers of the pads on copper, whatever
    /// they look like. Pads with no number don't count.
    pub unique_pad_count: usize,
}

/// A footprint file that didn't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError {
    pub library: String,
    /// The footprint's name; empty when the library's folder itself couldn't be read.
    pub name: String,
    pub message: String,
}

/// The footprints of the libraries asked for, library by library in the order of the rows,
/// each library's footprints in name order.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub entries: Vec<CatalogEntry>,
    pub errors: Vec<CatalogError>,
}

/// Why a footprint's text couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryError {
    /// The library doesn't load, so nothing in it can be read.
    NotLoaded { library: String, reason: String },
    /// The library has no footprint of that name.
    NotFound { library: String, name: String },
    /// The file is there and can't be read.
    Io(String),
}

impl std::fmt::Display for LibraryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LibraryError::NotLoaded { library, reason } => {
                write!(f, "Library '{library}' does not load: {reason}")
            }
            LibraryError::NotFound { library, name } => {
                write!(f, "Footprint '{name}' not found in library '{library}'")
            }
            LibraryError::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for LibraryError {}

impl ResolvedRow {
    /// The error of reading from this row when it doesn't load: its reason, or that it is
    /// disabled.
    pub fn not_loaded(&self) -> LibraryError {
        LibraryError::NotLoaded {
            library: self.name.clone(),
            reason: self.error.clone().unwrap_or_else(|| {
                if self.disabled {
                    "The library is disabled".to_string()
                } else {
                    "The library does not load".to_string()
                }
            }),
        }
    }
}

/// One footprint of a library, without the library's name, which a row gives it.
#[derive(Debug)]
struct Item {
    name: String,
    description: String,
    keywords: String,
    pad_count: usize,
    unique_pad_count: usize,
}

/// A library folder as it was read.
#[derive(Debug)]
struct Loaded {
    /// The folder's modification time when it was read.
    modified: Option<SystemTime>,
    items: Vec<Item>,
    /// `(name, message)` of each file that didn't read.
    errors: Vec<(String, String)>,
}

/// What the cache holds: the libraries read so far, by folder, and the folders being read now.
#[derive(Debug, Default)]
struct CacheState {
    loaded: HashMap<PathBuf, Arc<Loaded>>,
    /// Folders a thread is reading; another thread that wants one waits for it.
    loading: HashSet<PathBuf>,
    /// How many times a folder has been read.
    reads: usize,
}

/// The libraries read so far, by folder, shared by the clones of one [`Libraries`]. A folder
/// is read by one thread at a time: a second thread that wants it while it is being read waits
/// for that read.
#[derive(Debug, Default, Clone)]
pub(crate) struct LibraryCache(Arc<(Mutex<CacheState>, Condvar)>);

impl LibraryCache {
    fn lock(&self) -> MutexGuard<'_, CacheState> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until no folder of `folders` is being read.
    fn wait_for<'a>(
        &'a self,
        mut state: MutexGuard<'a, CacheState>,
        folders: &[PathBuf],
    ) -> MutexGuard<'a, CacheState> {
        while folders.iter().any(|f| state.loading.contains(f)) {
            state = self.0.1.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        state
    }
}

/// The folders one thread is reading. Dropping it takes them off the cache's list and wakes
/// the threads waiting for them, whether the read finished or panicked.
struct Reading<'a> {
    cache: &'a LibraryCache,
    folders: Vec<PathBuf>,
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        let mut state = self.cache.lock();
        for folder in &self.folders {
            state.loading.remove(folder);
        }
        drop(state);
        self.cache.0.1.notify_all();
    }
}

impl Libraries {
    /// The footprints of every enabled library in `rows` that loads. A library's folder is read
    /// the first time and again when its modification time has changed since; the files of the
    /// libraries to read go to up to eight threads. A folder another thread is reading is
    /// waited for, not read twice.
    pub fn catalog(&self, rows: &[ResolvedRow]) -> Arc<Catalog> {
        let folders: Vec<(&ResolvedRow, &Path)> = rows
            .iter()
            .filter(|r| r.loads)
            .filter_map(|r| r.path.as_deref().map(|p| (r, p)))
            .collect();

        let times: Vec<Option<SystemTime>> = folders.iter().map(|(_, p)| folder_time(p)).collect();
        let mut stale: Vec<(PathBuf, Option<SystemTime>)> = Vec::new();
        let mut elsewhere: Vec<PathBuf> = Vec::new();
        {
            let mut state = self.cache.lock();
            for ((_, path), modified) in folders.iter().zip(&times) {
                if stale.iter().any(|(p, _)| p == path) || elsewhere.iter().any(|p| p == path) {
                    continue;
                }
                let current = state
                    .loaded
                    .get(*path)
                    .is_some_and(|c| modified.is_some() && c.modified == *modified);
                if current {
                    continue;
                }
                if state.loading.contains(*path) {
                    elsewhere.push(path.to_path_buf());
                } else {
                    state.loading.insert(path.to_path_buf());
                    stale.push((path.to_path_buf(), *modified));
                }
            }
        }
        if !stale.is_empty() {
            let reading = Reading {
                cache: &self.cache,
                folders: stale.iter().map(|(p, _)| p.clone()).collect(),
            };
            let read = read_folders(&stale);
            let mut state = self.cache.lock();
            state.reads += stale.len();
            for ((path, _), loaded) in stale.into_iter().zip(read) {
                state.loaded.insert(path, Arc::new(loaded));
            }
            drop(state);
            drop(reading);
        }

        let loaded: Vec<Option<Arc<Loaded>>> = {
            let state = self.cache.wait_for(self.cache.lock(), &elsewhere);
            folders
                .iter()
                .map(|(_, path)| state.loaded.get(*path).cloned())
                .collect()
        };
        let mut catalog = Catalog::default();
        for ((row, _), loaded) in folders.iter().zip(loaded) {
            let Some(loaded) = loaded else { continue };
            for item in &loaded.items {
                catalog.entries.push(CatalogEntry {
                    library: row.name.clone(),
                    name: item.name.clone(),
                    description: item.description.clone(),
                    keywords: item.keywords.clone(),
                    pad_count: item.pad_count,
                    unique_pad_count: item.unique_pad_count,
                });
            }
            for (name, message) in &loaded.errors {
                catalog.errors.push(CatalogError {
                    library: row.name.clone(),
                    name: name.clone(),
                    message: message.clone(),
                });
            }
        }
        Arc::new(catalog)
    }

    /// Reads the catalog of the libraries a board in `board_dir` sees, so that a search after it
    /// finds them read. The server calls it on a background thread when a board opens; a
    /// search that comes while it runs waits for the libraries it is reading. The rows are
    /// those without the project's text variables: a row that needs one is read by the first
    /// search instead.
    pub fn preload(&self, board_dir: Option<&Path>) {
        let rows = self.rows(board_dir, &BTreeMap::new());
        self.catalog(&rows);
    }

    /// How many times a library folder has been read since these libraries were made.
    pub fn folder_reads(&self) -> usize {
        self.cache.lock().reads
    }

    /// The text of the footprint `name` in the library `row`, as its `.kicad_mod` file has it.
    pub fn footprint_text(&self, row: &ResolvedRow, name: &str) -> Result<String, LibraryError> {
        let not_found = || LibraryError::NotFound {
            library: row.name.clone(),
            name: name.to_string(),
        };
        let folder = match (&row.path, row.loads) {
            (Some(path), true) => path,
            _ => return Err(row.not_loaded()),
        };
        // A name is a file's name in the folder, never a path out of it.
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
            return Err(not_found());
        }
        let file = folder.join(format!("{name}.{FOOTPRINT_EXTENSION}"));
        let bytes = std::fs::read(&file).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => not_found(),
            _ => LibraryError::Io(format!("Unable to read file '{}': {e}", file.display())),
        })?;
        String::from_utf8(bytes).map_err(|_| {
            LibraryError::Io(format!(
                "Unable to read file '{}': it is not UTF-8 text",
                file.display()
            ))
        })
    }
}

fn folder_time(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Reads every footprint file of each folder, the files shared among the threads. The result
/// is one [`Loaded`] per folder, in the order given.
fn read_folders(folders: &[(PathBuf, Option<SystemTime>)]) -> Vec<Loaded> {
    let mut loaded: Vec<Loaded> = folders
        .iter()
        .map(|(_, modified)| Loaded {
            modified: *modified,
            items: Vec::new(),
            errors: Vec::new(),
        })
        .collect();

    // `(folder, name, file)` of every footprint file.
    let mut files: Vec<(usize, String, PathBuf)> = Vec::new();
    for (index, (folder, _)) in folders.iter().enumerate() {
        match std::fs::read_dir(folder) {
            Ok(dir) => {
                for entry in dir.flatten() {
                    let path = entry.path();
                    if path.extension().is_some_and(|e| e == FOOTPRINT_EXTENSION)
                        && let Some(name) = path.file_stem()
                    {
                        files.push((index, name.to_string_lossy().into_owned(), path));
                    }
                }
            }
            Err(e) => loaded[index].errors.push((
                String::new(),
                format!("Unable to read library '{}': {e}", folder.display()),
            )),
        }
    }

    let threads = if cfg!(target_arch = "wasm32") {
        1
    } else {
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .clamp(1, MAX_THREADS)
            .min(files.len().max(1))
    };
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done: Vec<(usize, Result<Item, String>)> = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some((_, name, path)) = files.get(at) else {
                break;
            };
            done.push((at, read_item(name, path)));
        }
        done
    };
    let mut results: Vec<(usize, Result<Item, String>)> = if threads == 1 {
        work()
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().expect("a footprint reader panicked"))
                .collect()
        })
    };
    results.sort_by_key(|(at, _)| *at);
    for (at, result) in results {
        let (folder, name, _) = &files[at];
        match result {
            Ok(item) => loaded[*folder].items.push(item),
            Err(message) => loaded[*folder].errors.push((name.clone(), message)),
        }
    }
    for library in &mut loaded {
        library.items.sort_by(|a, b| a.name.cmp(&b.name));
        library.errors.sort();
    }
    loaded
}

/// The numbered and the unique pad counts of a footprint, as a [`CatalogEntry`] has them.
pub fn pad_counts(board: &Board, footprint: &Footprint) -> (usize, usize) {
    let pads = pads_of(board, footprint);
    (numbered_pad_count(&pads), unique_pad_numbers(&pads).len())
}

fn pads_of<'a>(board: &'a Board, footprint: &Footprint) -> Vec<&'a Pad> {
    footprint
        .pads
        .iter()
        .filter_map(|key| match board.item(key) {
            Some(BoardItem::Pad(pad)) => Some(&**pad),
            _ => None,
        })
        .collect()
}

/// `FOOTPRINT_INFO_IMPL::load` for one file.
fn read_item(name: &str, path: &Path) -> Result<Item, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Unable to read file '{}': {e}", path.display()))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("Unable to read file '{}': not UTF-8 text", path.display()))?;
    let board = read_footprint(&text)
        .map_err(|e| format!("Unable to read file '{}': {e}", path.display()))?;
    let footprint = board
        .items()
        .find_map(|(_, item)| match item {
            BoardItem::Footprint(fp) => Some(fp),
            _ => None,
        })
        .ok_or_else(|| format!("Unable to read file '{}': no footprint", path.display()))?;
    let (pad_count, unique_pad_count) = pad_counts(&board, footprint);
    Ok(Item {
        name: name.to_string(),
        description: footprint.lib_description.clone(),
        keywords: footprint.keywords.clone(),
        pad_count,
        unique_pad_count,
    })
}

fn on_copper(pad: &Pad) -> bool {
    pad.layer_set().0 & LayerSet::all_cu_mask().0 != 0
}

/// `FOOTPRINT::GetUniquePadNumbers`.
fn unique_pad_numbers(pads: &[&Pad]) -> BTreeSet<String> {
    pads.iter()
        .filter(|pad| on_copper(pad) && !pad.number.is_empty())
        .map(|pad| pad.number.clone())
        .collect()
}

/// `FOOTPRINT::GetNumberedPadCount`.
fn numbered_pad_count(pads: &[&Pad]) -> usize {
    // A number that maps to a schematic pin: up to two letters, then digits only.
    let electrical = |number: &str| -> bool {
        let chars: Vec<char> = number.chars().collect();
        let letters = chars.iter().take_while(|c| c.is_alphabetic()).count();
        letters <= 2 && letters < chars.len() && chars[letters..].iter().all(char::is_ascii_digit)
    };
    let mut counted: BTreeSet<&str> = BTreeSet::new();
    for pad in pads {
        if !on_copper(pad) || pad.attribute() == PadAttrib::Npth {
            continue;
        }
        let number = pad.number.as_str();
        if electrical(number) {
            counted.insert(number);
        } else if let Some((first, second)) = number.split_once('_')
            && electrical(first)
            && electrical(second)
        {
            counted.insert(first);
            counted.insert(second);
        }
    }
    counted.len()
}
