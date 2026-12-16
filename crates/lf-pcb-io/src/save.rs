// Ported from KiCad: none (Leadframe's save; KiCad's PRETTIFIED_FILE_OUTPUTFORMATTER writes the target file in place)
// Deliberate differences: KiCad writes the board file in place; this writes a temporary file beside it and renames it over the board, so a failed save never leaves half a file. The new file takes the old one's permissions, and a read-only board is refused rather than replaced.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saving a board file without ever leaving a half-written one behind.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Suffix of the temporary file written next to the board.
pub const TEMP_SUFFIX: &str = ".leadframe-tmp";

/// Tells this process's temp files apart.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `text` to `path` atomically: into a new temporary file in the same directory,
/// `<path>.<pid>-<n>.leadframe-tmp`, then flushed to disk and renamed over `path`. If any of
/// that fails, the original file is untouched and the temporary file, which this call created
/// itself, is removed.
///
/// After the rename the directory is flushed too, so the rename survives a crash. That step is
/// best-effort: the new file is already in place, so a failure there doesn't fail the save.
///
/// A board that exists keeps its permissions: the new file gets them before the rename. A
/// read-only board is refused with [`io::ErrorKind::PermissionDenied`], as writing it in place
/// would be, though the rename itself could replace it.
pub fn save_atomic(path: &Path, text: &str) -> io::Result<()> {
    let permissions = match fs::metadata(path) {
        Ok(meta) if meta.permissions().readonly() => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} is read-only", path.display()),
            ));
        }
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let (tmp, file) = create_temp(path)?;
    let result = write_and_sync(file, text)
        .and_then(|()| match permissions {
            Some(p) => fs::set_permissions(&tmp, p),
            None => Ok(()),
        })
        .and_then(|()| fs::rename(&tmp, path));
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    let _ = sync_dir(path);
    Ok(())
}

/// The temporary files beside `path` that a save of it can leave behind when the process dies
/// mid-save: `<path>.<anything>.leadframe-tmp`, sorted. A save in progress has one too. They
/// are only listed: another process may still be writing one.
pub fn stray_temp_files(path: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Vec::new();
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let Some(name) = name.to_str() else {
        return Vec::new();
    };
    let prefix = format!("{name}.");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name().to_str().is_some_and(|n| {
                n.len() > prefix.len() + TEMP_SUFFIX.len()
                    && n.starts_with(&prefix)
                    && n.ends_with(TEMP_SUFFIX)
            })
        })
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

/// Creates a temp file that didn't exist before, so cleanup never removes someone else's.
fn create_temp(path: &Path) -> io::Result<(PathBuf, File)> {
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = OsString::from(path.as_os_str());
        name.push(format!(".{}-{n}{TEMP_SUFFIX}", std::process::id()));
        let tmp = PathBuf::from(name);
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn write_and_sync(mut file: File, text: &str) -> io::Result<()> {
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// Flushes the directory entry for the rename. Only Unix needs (and allows) this; Windows can't
/// open a directory as a file and makes renames durable itself.
#[cfg(unix)]
fn sync_dir(path: &Path) -> io::Result<()> {
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_path: &Path) -> io::Result<()> {
    Ok(())
}
