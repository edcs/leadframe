// Ported from KiCad: none (Leadframe's footprint library download)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `leadframe libraries fetch`: KiCad's footprint library at the pinned commit, for a machine that
//! has no KiCad installed. The archive is downloaded, checked against its SHA-256, unpacked into
//! Leadframe's data directory and listed in a global table there. KiCad's own settings directory
//! is never written. Everything is made in a scratch folder in the data directory and moved into
//! place at the end, so a fetch that fails leaves nothing behind.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use flate2::read::GzDecoder;
use lf_library::{
    FOOTPRINTS_PIN, LibraryTable, TABLE_FILE_NAME, TableRow, format_table, read_table_file,
};
use sha2::{Digest, Sha256};

/// The GitLab archive of a `kicad-footprints` commit.
pub fn archive_url(commit: &str) -> String {
    format!(
        "https://gitlab.com/kicad/libraries/kicad-footprints/-/archive/{commit}/kicad-footprints-{commit}.tar.gz"
    )
}

/// What a fetch did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// The archive was downloaded and unpacked into `footprints`.
    Downloaded {
        footprints: PathBuf,
        libraries: usize,
    },
    /// `footprints` was already there and `--force` wasn't given.
    AlreadyThere {
        footprints: PathBuf,
        libraries: usize,
    },
}

impl Fetched {
    pub fn footprints(&self) -> &Path {
        match self {
            Fetched::Downloaded { footprints, .. } | Fetched::AlreadyThere { footprints, .. } => {
                footprints
            }
        }
    }

    pub fn libraries(&self) -> usize {
        match self {
            Fetched::Downloaded { libraries, .. } | Fetched::AlreadyThere { libraries, .. } => {
                *libraries
            }
        }
    }
}

/// Why a fetch failed.
#[derive(Debug)]
pub struct FetchError(String);

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FetchError {}

fn fail<T>(message: impl Into<String>) -> Result<T, FetchError> {
    Err(FetchError(message.into()))
}

fn io_error(what: &str, path: &Path, e: io::Error) -> FetchError {
    FetchError(format!("{what} {}: {e}", path.display()))
}

/// Fetches the library at [`FOOTPRINTS_PIN`] into `data_dir`.
pub fn fetch_pinned(data_dir: &Path, force: bool) -> Result<Fetched, FetchError> {
    fetch_archive(
        &archive_url(FOOTPRINTS_PIN.commit),
        FOOTPRINTS_PIN.sha256,
        FOOTPRINTS_PIN.commit,
        data_dir,
        force,
    )
}

/// Downloads `url`, checks it has the SHA-256 `sha256`, unpacks the `.pretty` folders in it into
/// `data_dir/footprints/<commit>`, and writes `data_dir/fp-lib-table` with a `KiCad` row for each.
/// Without `force`, a folder already there is kept and nothing is downloaded.
pub fn fetch_archive(
    url: &str,
    sha256: &str,
    commit: &str,
    data_dir: &Path,
    force: bool,
) -> Result<Fetched, FetchError> {
    let data_dir = std::path::absolute(data_dir).map_err(|e| io_error("resolving", data_dir, e))?;
    let destination = data_dir.join("footprints").join(commit);
    if pretty_folders(&destination) > 0 && !force {
        // Nothing is downloaded, and a table that is there stays as it is: it is the global
        // table once the fetched library stands in for KiCad's, and may hold the user's rows.
        let table = data_dir.join(TABLE_FILE_NAME);
        let libraries = if table.is_file() {
            pretty_folders(&destination)
        } else {
            write_table(&data_dir, &destination)?
        };
        return Ok(Fetched::AlreadyThere {
            footprints: destination,
            libraries,
        });
    }

    fs::create_dir_all(&data_dir).map_err(|e| io_error("creating", &data_dir, e))?;
    let scratch = Scratch::new(&data_dir)?;
    let archive = scratch.path().join("archive.tar.gz");
    download(url, sha256, &archive)?;
    let unpacked = scratch.path().join("unpacked");
    let count = unpack(&archive, &unpacked)?;
    if count == 0 {
        return fail(format!("{url} holds no .pretty folders"));
    }

    // In place: the old copy, if any, is moved aside first and removed once the new one is there.
    let footprints_parent = data_dir.join("footprints");
    fs::create_dir_all(&footprints_parent)
        .map_err(|e| io_error("creating", &footprints_parent, e))?;
    let aside = scratch.path().join("previous");
    let had_previous = destination.exists();
    if had_previous {
        fs::rename(&destination, &aside).map_err(|e| io_error("replacing", &destination, e))?;
    }
    if let Err(e) = fs::rename(&unpacked, &destination) {
        if had_previous {
            let _ = fs::rename(&aside, &destination);
        }
        return Err(io_error("moving the library to", &destination, e));
    }
    let libraries = write_table(&data_dir, &destination)?;
    Ok(Fetched::Downloaded {
        footprints: destination,
        libraries,
    })
}

/// A scratch folder in the data directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(data_dir: &Path) -> Result<Scratch, FetchError> {
        let path = data_dir.join(format!(".fetch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).map_err(|e| io_error("creating", &path, e))?;
        Ok(Scratch(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Downloads `url` to `file`, hashing as it goes, and fails unless the hash is `sha256`.
fn download(url: &str, sha256: &str, file: &Path) -> Result<(), FetchError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(900)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| FetchError(format!("downloading {url}: {e}")))?;
    let mut body = response.body_mut().with_config().limit(1 << 30).reader();
    let mut out = File::create(file).map_err(|e| io_error("creating", file, e))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = body
            .read(&mut buffer)
            .map_err(|e| FetchError(format!("downloading {url}: {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        out.write_all(&buffer[..n])
            .map_err(|e| io_error("writing", file, e))?;
    }
    out.flush().map_err(|e| io_error("writing", file, e))?;
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(sha256) {
        return fail(format!(
            "the download from {url} has SHA-256 {actual}, not the pinned {sha256}; nothing was installed"
        ));
    }
    Ok(())
}

/// Unpacks the `.pretty` folders of a GitLab archive into `into`, dropping the archive's own
/// top folder. An entry with an absolute path or a `..` anywhere is refused, whether or not it
/// would be kept. Returns how many `.pretty` folders there are.
fn unpack(archive: &Path, into: &Path) -> Result<usize, FetchError> {
    let file = File::open(archive).map_err(|e| io_error("opening", archive, e))?;
    let mut tar = tar::Archive::new(GzDecoder::new(file));
    fs::create_dir_all(into).map_err(|e| io_error("creating", into, e))?;
    let bad = |e: io::Error| FetchError(format!("reading the archive: {e}"));
    for entry in tar.entries().map_err(bad)? {
        let mut entry = entry.map_err(bad)?;
        let path = entry.path().map_err(bad)?.into_owned();
        let mut parts = Vec::new();
        for component in path.components() {
            match component {
                Component::Normal(part) => parts.push(part.to_owned()),
                Component::CurDir => {}
                _ => {
                    return fail(format!(
                        "the archive has an entry with an unsafe path, {}",
                        path.display()
                    ));
                }
            }
        }
        // Drop the archive's top folder, then keep only what is inside a `.pretty` folder.
        let kept: PathBuf = parts.iter().skip(1).collect();
        let in_library = parts
            .get(1)
            .is_some_and(|p| p.to_string_lossy().ends_with(".pretty"));
        if !in_library
            || !(entry.header().entry_type().is_file() || entry.header().entry_type().is_dir())
        {
            continue;
        }
        let target = into.join(&kept);
        if entry.header().entry_type().is_dir() {
            fs::create_dir_all(&target).map_err(|e| io_error("creating", &target, e))?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| io_error("creating", parent, e))?;
            }
            let mut out = File::create(&target).map_err(|e| io_error("creating", &target, e))?;
            io::copy(&mut entry, &mut out).map_err(|e| io_error("writing", &target, e))?;
        }
    }
    Ok(pretty_folders(into))
}

/// The `.pretty` folders in `dir`, by name.
fn pretty_folders(dir: &Path) -> usize {
    pretty_names(dir).len()
}

fn pretty_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| n.ends_with(".pretty"))
        .collect();
    names.sort();
    names
}

/// Writes `data_dir/fp-lib-table`: one `KiCad` row per `.pretty` folder in `footprints`, named
/// after it, by its absolute path. Returns the number of rows.
fn write_table(data_dir: &Path, footprints: &Path) -> Result<usize, FetchError> {
    let rows: Vec<TableRow> = pretty_names(footprints)
        .into_iter()
        .map(|folder| TableRow {
            name: folder.trim_end_matches(".pretty").to_string(),
            kind: "KiCad".to_string(),
            uri: footprints.join(&folder).to_string_lossy().into_owned(),
            ..TableRow::default()
        })
        .collect();
    let count = rows.len();
    let table = data_dir.join(TABLE_FILE_NAME);
    // A table already there keeps the rows that don't point into the fetched folder, and any
    // row whose name a fetched library would take; the fetched rows are made again.
    let mut rows = rows;
    if table.is_file() {
        let old = read_table_file(&table).map_err(FetchError)?;
        let kept: Vec<TableRow> = old
            .rows
            .into_iter()
            .filter(|r| !Path::new(&r.uri).starts_with(footprints))
            .collect();
        rows.retain(|r| !kept.iter().any(|k| k.name == r.name));
        rows.extend(kept);
    }
    let text = format_table(&LibraryTable {
        version: Some(7),
        rows,
    });
    let partial = data_dir.join(format!(".{TABLE_FILE_NAME}.{}", std::process::id()));
    fs::write(&partial, text).map_err(|e| io_error("writing", &partial, e))?;
    fs::rename(&partial, &table).map_err(|e| {
        let _ = fs::remove_file(&partial);
        io_error("writing", &table, e)
    })?;
    Ok(count)
}
