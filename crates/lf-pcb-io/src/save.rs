// Ported from KiCad: none (Leadframe's save; KiCad's PRETTIFIED_FILE_OUTPUTFORMATTER writes the target file in place)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saving a board file without ever leaving a half-written one behind.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Suffix of the temporary file written next to the board.
pub const TEMP_SUFFIX: &str = ".leadframe-tmp";

/// Writes `text` to `path` atomically: into `<path>.leadframe-tmp` in the same directory, then
/// flushed to disk, renamed over `path`, and the directory flushed so the rename survives a
/// crash. On any error the original file is untouched and the temporary file is removed.
pub fn save_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = temp_path(path);
    let result = write_and_sync(&tmp, text).and_then(|()| fs::rename(&tmp, path));
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    sync_dir(path)
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(TEMP_SUFFIX);
    PathBuf::from(name)
}

fn write_and_sync(tmp: &Path, text: &str) -> io::Result<()> {
    let mut file = File::create(tmp)?;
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
