// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Watching open boards' files for edits made outside the server.
//!
//! Desktop KiCad, kicad-yaml and most editors save by writing a temp file and renaming it over
//! the board, which replaces the file the name points at. So the watcher watches each board's
//! directory, not the file, and picks out events by file name: the board's and its project
//! file's. Events are debounced: a burst
//! of writes and renames becomes one check once the directory has been quiet for
//! [`DEBOUNCE`]. The check runs in the board's session (see [`crate::session`]), which
//! compares the file's hash with the one it last read or wrote, so its own saves are ignored
//! and a file that is caught half written is tried again on the next event.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};

use crate::session::SessionHandle;

/// How long a directory must be quiet before its changes are looked at.
pub const DEBOUNCE: Duration = Duration::from_millis(150);

/// The boards being watched, shared with the watcher's thread.
type Targets = Arc<Mutex<Vec<SessionHandle>>>;

/// Watches the directories of open boards and tells their sessions when their files change.
pub struct Watcher {
    debouncer: Mutex<Debouncer<RecommendedWatcher, RecommendedCache>>,
    targets: Targets,
    directories: Mutex<HashSet<PathBuf>>,
}

impl Watcher {
    pub fn new() -> io::Result<Watcher> {
        let targets: Targets = Arc::default();
        let seen = targets.clone();
        let debouncer =
            new_debouncer(
                DEBOUNCE,
                None,
                move |result: DebounceEventResult| match result {
                    Ok(events) => {
                        let boards = lock(&seen).clone();
                        for board in boards {
                            let (path, project) = (board.path(), board.project_path());
                            if events.iter().any(|e| {
                                e.paths
                                    .iter()
                                    .any(|p| names_file(p, path) || names_file(p, project))
                            }) {
                                board.disk_changed();
                            }
                        }
                    }
                    Err(errors) => {
                        for e in errors {
                            tracing::warn!("watching files: {e}");
                        }
                    }
                },
            )
            .map_err(io::Error::other)?;
        Ok(Watcher {
            debouncer: Mutex::new(debouncer),
            targets,
            directories: Mutex::default(),
        })
    }

    /// Starts watching a board's file, then asks its session to check the file once. The
    /// board is a target before the directory is watched, and the check comes after, so an
    /// edit made between the board being read and the watch starting isn't lost.
    pub fn add(&self, board: &SessionHandle) -> io::Result<()> {
        let dir = board
            .path()
            .parent()
            .ok_or_else(|| io::Error::other("the board file has no directory"))?
            .to_path_buf();
        let mut directories = lock(&self.directories);
        lock(&self.targets).push(board.clone());
        if !directories.contains(&dir) {
            let watched = lock(&self.debouncer)
                .watch(&dir, RecursiveMode::NonRecursive)
                .map_err(io::Error::other);
            if let Err(e) = watched {
                lock(&self.targets).pop();
                return Err(e);
            }
            directories.insert(dir);
        }
        board.disk_changed();
        Ok(())
    }
}

/// Whether an event's path is the file `board` (a board or its project). The watcher reports paths under the directory
/// it was given, which is canonical; some platforms resolve links in it differently, so a
/// path whose directory canonicalises to the board's directory counts too.
fn names_file(event_path: &Path, board: &Path) -> bool {
    if event_path == board {
        return true;
    }
    event_path.file_name() == board.file_name()
        && event_path
            .parent()
            .and_then(|dir| dir.canonicalize().ok())
            .is_some_and(|dir| Some(dir.as_path()) == board.parent())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board edited after it was read and before it was watched is looked at once the
    /// watch starts: the session reloads it and says so.
    #[tokio::test]
    async fn adding_a_board_queues_a_disk_check() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-watch/add");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let demo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
        let file = dir.join("pic_programmer.kicad_pcb");
        std::fs::copy(demo, &file).unwrap();
        let doc = lf_api::Document::open(
            &file.canonicalize().unwrap(),
            "pic_programmer.kicad_pcb".into(),
        )
        .unwrap();
        let board = SessionHandle::spawn(doc).unwrap();
        let mut events = board.subscribe().await.unwrap().events;

        let mut text = std::fs::read(&file).unwrap();
        text.push(b'\n');
        std::fs::write(&file, text).unwrap();

        Watcher::new().unwrap().add(&board).unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("the session checked the file")
            .unwrap();
        assert!(
            frame.contains("board_reloaded") || frame.contains("snapshot"),
            "{frame}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
