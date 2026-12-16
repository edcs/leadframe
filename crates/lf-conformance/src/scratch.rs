// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Scratch directories for tests: unique per process and call, removed on drop.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::manifest::workspace_root;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A fresh, empty directory under `target/tmp` (never `/tmp`), named from `name`, the process id
/// and a counter, so concurrent runs and tests never share one. It is removed when dropped,
/// unless the thread is panicking.
#[derive(Debug)]
pub struct Scratch(PathBuf);

/// Creates the directory `target/tmp/<name>-<pid>-<n>`.
pub fn scratch_dir(name: &str) -> Scratch {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = workspace_root()
        .join("target/tmp")
        .join(format!("{name}-{}-{n}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("creating {dir:?}: {e}"));
    Scratch(dir)
}

impl Scratch {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A failing test keeps its files, so the saved board and KiCad's re-save can be read.
        if std::thread::panicking() {
            eprintln!(
                "scratch directory kept for inspection: {}",
                self.0.display()
            );
            return;
        }
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_directory_is_unique_and_removed_on_drop() {
        let a = scratch_dir("scratch-test");
        let b = scratch_dir("scratch-test");
        assert_ne!(a.path(), b.path());
        std::fs::write(a.join("f"), "x").unwrap();
        let gone = a.path().to_path_buf();
        drop(a);
        assert!(!gone.exists());
        assert!(b.exists());
    }
}
