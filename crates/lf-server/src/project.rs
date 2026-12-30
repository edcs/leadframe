// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The project directory and its open boards.
//!
//! A board opens on its first `open_board` or `subscribe`, or when `new_board` makes it, and
//! stays open until the server stops. Board names are matched as [`lf_api::Workspace`] matches them (the handle, the path,
//! the file name, or the only open board), except that a path is canonicalised first, so a
//! path through a symbolic link finds the board it leads to.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lf_api::{ApiError, Command, Document, Envelope, ErrorCode, OpenBoards, locate_board};
use lf_board::FontResolver;
use lf_commit::Origin;
use serde::Serialize;
use serde_json::Value;

use crate::session::SessionHandle;
use crate::watch::Watcher;

/// The project directory and the sessions of its open boards.
pub struct Project {
    root: PathBuf,
    boards: Mutex<Vec<SessionHandle>>,
    /// Held while a board is being opened, so two requests don't open it twice.
    opening: tokio::sync::Mutex<()>,
    watcher: Watcher,
    /// Read each board's library catalog in the background when the board opens.
    preload_libraries: bool,
    /// The font lookup each board lays outline-font text out with.
    fonts: Option<Arc<dyn FontResolver>>,
}

impl Project {
    /// The project in directory `root`, with no boards open.
    pub fn new(root: &Path) -> io::Result<Project> {
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a directory", root.display()),
            ));
        }
        Ok(Project {
            root,
            boards: Mutex::new(Vec::new()),
            opening: tokio::sync::Mutex::new(()),
            watcher: Watcher::new()?,
            preload_libraries: false,
            fonts: None,
        })
    }

    /// This project, reading each board's library catalog in the background when the board
    /// opens if `on`.
    pub fn with_library_preload(mut self, on: bool) -> Project {
        self.preload_libraries = on;
        self
    }

    /// This project, finding outline fonts for its boards with `fonts`.
    pub fn with_fonts(mut self, fonts: Arc<dyn FontResolver>) -> Project {
        self.fonts = Some(fonts);
        self
    }

    /// The project directory, canonical.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Runs one command: `open_board`, `new_board` and `list_open` here, the rest in the board's
    /// session.
    pub async fn execute(&self, envelope: Envelope, origin: Origin) -> Result<Value, ApiError> {
        match &envelope.command {
            Command::OpenBoard { path } => {
                let board = self.open(path).await?;
                to_json(&board.info().await?)
            }
            Command::NewBoard {
                path,
                copper_layers,
            } => {
                let board = self.new_board(path, *copper_layers, origin).await?;
                to_json(&board.info().await?)
            }
            Command::ListOpen => {
                let mut boards = Vec::new();
                for board in self.sessions() {
                    boards.push(board.info().await?);
                }
                to_json(&OpenBoards { boards })
            }
            _ => {
                let board = self.find(envelope.board.as_deref())?;
                board.execute(envelope, origin).await
            }
        }
    }

    /// The board `name` names, opened if it is a board file that isn't open yet.
    pub async fn board(&self, name: &str) -> Result<SessionHandle, ApiError> {
        match self.open(name).await {
            Ok(board) => Ok(board),
            Err(e) => self.find(Some(name)).map_err(|_| e),
        }
    }

    /// The session of the board at `path`, relative to the project directory or absolute,
    /// opened if it isn't open yet.
    pub async fn open(&self, path: &str) -> Result<SessionHandle, ApiError> {
        let (full, key) = locate_board(&self.root, path)?;
        // An open board needs no turn at the lock, which another board's slow open may hold.
        if let Some(board) = self.sessions().into_iter().find(|b| b.path() == full) {
            return Ok(board);
        }
        let _opening = self.opening.lock().await;
        // Someone may have opened it while this waited for the lock.
        if let Some(board) = self.sessions().into_iter().find(|b| b.path() == full) {
            return Ok(board);
        }
        let doc = {
            let full = full.clone();
            let fonts = self.fonts.clone();
            tokio::task::spawn_blocking(move || {
                Document::open(&full, key).map(|doc| with_fonts(doc, fonts))
            })
            .await
            .map_err(|e| ApiError::internal(format!("opening the board failed: {e}")))??
        };
        self.adopt(doc)
    }

    /// Writes the new board at `path` and its project as KiCad's New Project does, and opens it
    /// with its copper layer count set, as [`lf_api::new_board`] does.
    pub async fn new_board(
        &self,
        path: &str,
        copper_layers: Option<u32>,
        origin: Origin,
    ) -> Result<SessionHandle, ApiError> {
        let _opening = self.opening.lock().await;
        let root = self.root.clone();
        let path = path.to_string();
        let open: Vec<PathBuf> = self
            .sessions()
            .iter()
            .map(|b| b.path().to_path_buf())
            .collect();
        let fonts = self.fonts.clone();
        let doc = tokio::task::spawn_blocking(move || {
            lf_api::new_board(&root, &path, copper_layers, origin, |p| {
                open.iter().any(|o| o == p)
            })
            .map(|doc| with_fonts(doc, fonts))
        })
        .await
        .map_err(|e| ApiError::internal(format!("making the board failed: {e}")))??;
        self.adopt(doc)
    }

    /// Starts a session for `doc`, just read and given the project's fonts, watches its files
    /// and lists it with the open boards.
    fn adopt(&self, doc: Document) -> Result<SessionHandle, ApiError> {
        let full = doc.path.clone();
        if self.preload_libraries {
            // The catalog is read off the request's path: the open answers now, and a search
            // that comes before the read is done waits for it.
            let libraries = doc.libraries();
            let dir = full.parent().map(Path::to_path_buf);
            if let Err(e) = std::thread::Builder::new()
                .name("library-preload".into())
                .spawn(move || libraries.preload(dir.as_deref()))
            {
                tracing::warn!("the footprint libraries can't be read in the background: {e}");
            }
        }
        let board = SessionHandle::spawn(doc)
            .map_err(|e| ApiError::internal(format!("the board's session can't start: {e}")))?;
        if let Err(e) = self.watcher.add(&board) {
            // The board still works; edits made outside the server just aren't seen.
            tracing::warn!("{} can't be watched for changes: {e}", board.key());
        }
        self.lock().push(board.clone());
        Ok(board)
    }

    /// The board a command goes to: the one with this handle, path or file name, or the only
    /// one open.
    pub fn find(&self, name: Option<&str>) -> Result<SessionHandle, ApiError> {
        let boards = self.sessions();
        let Some(name) = name else {
            return match boards.as_slice() {
                [] => Err(ApiError::not_found(
                    "no board is open; use open_board first",
                )),
                [only] => Ok(only.clone()),
                _ => Err(ApiError::new(
                    ErrorCode::AmbiguousBoard,
                    format!("{} boards are open; say which with `board`", boards.len()),
                )),
            };
        };
        if let Some(board) = boards.iter().find(|b| b.key() == name) {
            return Ok(board.clone());
        }
        if let Ok((full, _)) = locate_board(&self.root, name)
            && let Some(board) = boards.iter().find(|b| b.path() == full)
        {
            return Ok(board.clone());
        }
        let by_file: Vec<&SessionHandle> = boards
            .iter()
            .filter(|b| b.path().file_name().is_some_and(|f| f == name))
            .collect();
        match by_file.as_slice() {
            [board] => Ok((*board).clone()),
            [] => Err(ApiError::not_found(format!("no open board is {name:?}"))),
            _ => Err(ApiError::new(
                ErrorCode::AmbiguousBoard,
                format!("several open boards are called {name:?}; give the path"),
            )),
        }
    }

    /// The open boards, in the order they were opened.
    pub fn sessions(&self) -> Vec<SessionHandle> {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<SessionHandle>> {
        // A panic elsewhere while the list was held leaves it as it was: still usable.
        self.boards
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// `doc` with the font lookup `fonts`, if any. Setting it lays the board's outline-font text
/// out again, and the first lookup starts fontconfig, so this runs off the async workers, with
/// the read.
fn with_fonts(mut doc: Document, fonts: Option<Arc<dyn FontResolver>>) -> Document {
    if let Some(fonts) = fonts {
        doc.set_fonts(fonts);
    }
    doc
}

fn to_json<T: Serialize>(value: &T) -> Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|e| ApiError::internal(format!("result: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open board answers at once while another board's slow open holds the opening
    /// lock; a board that isn't open yet waits its turn.
    #[tokio::test]
    async fn an_open_board_answers_while_another_is_opening() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-project/opening");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let demos = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos");
        std::fs::copy(
            demos.join("pic_programmer/pic_programmer.kicad_pcb"),
            dir.join("small.kicad_pcb"),
        )
        .unwrap();
        std::fs::copy(
            demos.join("pic_programmer/pic_programmer.kicad_pcb"),
            dir.join("big.kicad_pcb"),
        )
        .unwrap();
        let project = std::sync::Arc::new(Project::new(&dir).unwrap());
        project.open("small.kicad_pcb").await.unwrap();

        // What a slow open of another board holds for as long as it takes.
        let slow_open = project.opening.lock().await;
        let answered = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            project.open("small.kicad_pcb"),
        )
        .await;
        assert!(answered.is_ok(), "an open board waited for another's open");

        let waiting = tokio::spawn({
            let project = project.clone();
            async move {
                project
                    .open("big.kicad_pcb")
                    .await
                    .map(|b| b.key().to_string())
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(
            !waiting.is_finished(),
            "a board not yet open waits its turn"
        );
        drop(slow_open);
        assert_eq!(waiting.await.unwrap().unwrap(), "big.kicad_pcb");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A board opened in a project with fonts has its outline-font text laid out as it is
    /// read: a text the file caches no glyphs for isn't `approximate`, as it is without fonts.
    #[tokio::test]
    async fn a_board_opened_with_fonts_is_laid_out() {
        if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
            eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
            return;
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-project/fonts");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/text/outline-fonts.kicad_pcb"),
            dir.join("outline.kicad_pcb"),
        )
        .unwrap();
        // "Lato Regular Agy", which the file caches no glyphs for.
        let text = "7e7e0000-0000-4000-8000-000000000002";
        let approximate = |project: Project| async move {
            let origin = Origin::Agent {
                client: "test".into(),
            };
            let open: Command = serde_json::from_value(
                serde_json::json!({"command": "open_board", "path": "outline.kicad_pcb"}),
            )
            .unwrap();
            project
                .execute(Envelope::new(open), origin.clone())
                .await
                .unwrap();
            let get: Command =
                serde_json::from_value(serde_json::json!({"command": "get_item", "id": text}))
                    .unwrap();
            let item = project.execute(Envelope::new(get), origin).await.unwrap();
            item["approximate"] == serde_json::json!(true)
        };
        assert!(
            approximate(Project::new(&dir).unwrap()).await,
            "without fonts"
        );
        let fonts: Arc<dyn FontResolver> = Arc::new(lf_font::SystemFonts::new());
        let project = Project::new(&dir).unwrap().with_fonts(fonts);
        assert!(!approximate(project).await, "laid out as the board opened");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
