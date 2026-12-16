// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! One open board: a session thread that owns its [`Document`].
//!
//! Everything that touches the board goes through the session's request channel and runs
//! there one step at a time: commands, subscriptions, reloads and checks of the file on disk.
//! What the board's clients must hear (change sets, reloads, conflicts) goes out on a
//! broadcast channel as ready-made JSON frames. Sending never waits for a client: a client
//! that falls behind loses frames from its receiver and is sent a fresh snapshot instead (see
//! [`crate::ws`]).
//!
//! The session runs on its own thread because commands are CPU work (a reload parses the
//! whole file) that mustn't hold up the async runtime. It ends when the last handle goes.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lf_api::{ApiError, BoardInfo, Command, Document, Envelope, board_info};
use lf_commit::Origin;
use serde_json::{Map, Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::render::{self, RenderInput, RenderRequest};
use crate::save::{DiskState, disk_state};

/// A JSON text frame, shared by every subscriber it goes to.
pub type Frame = Arc<str>;

/// How many frames a subscriber may fall behind before it is resynced.
pub(crate) const BROADCAST_CAPACITY: usize = 256;

/// What a new subscriber gets: the frames that bring it up to date (a snapshot, and a
/// conflict if there is one), and the receiver for everything after them.
pub struct Subscription {
    pub frames: Vec<Frame>,
    pub events: broadcast::Receiver<Frame>,
}

enum Request {
    Execute {
        envelope: Envelope,
        origin: Origin,
        reply: oneshot::Sender<Result<Value, ApiError>>,
    },
    Subscribe {
        reply: oneshot::Sender<Result<Subscription, ApiError>>,
    },
    Info {
        reply: oneshot::Sender<BoardInfo>,
    },
    RenderInput {
        expected_revision: Option<u64>,
        reply: oneshot::Sender<Result<RenderInput, ApiError>>,
    },
    Reload {
        reply: oneshot::Sender<Result<(), ApiError>>,
    },
    DiskChanged,
}

/// A handle to a board's session. Cloning it is cheap; the session ends when every handle is
/// dropped.
#[derive(Clone)]
pub struct SessionHandle {
    key: Arc<str>,
    path: Arc<PathBuf>,
    requests: mpsc::UnboundedSender<Request>,
    /// A disk check is queued and hasn't started, so another event needn't queue one.
    disk_check_queued: Arc<AtomicBool>,
}

impl SessionHandle {
    /// Starts the session thread for an open document.
    pub fn spawn(doc: Document) -> std::io::Result<SessionHandle> {
        let (requests, receiver) = mpsc::unbounded_channel();
        let disk_check_queued = Arc::new(AtomicBool::new(false));
        let handle = SessionHandle {
            key: Arc::from(doc.key.as_str()),
            path: Arc::new(doc.path.clone()),
            requests,
            disk_check_queued: disk_check_queued.clone(),
        };
        let session = Session {
            doc,
            events: broadcast::channel(BROADCAST_CAPACITY).0,
            conflict: None,
            disk_check_queued,
        };
        std::thread::Builder::new()
            .name(format!("board {}", handle.key))
            .spawn(move || session.run(receiver))?;
        Ok(handle)
    }

    /// The board's handle: its path relative to the project directory.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The board file, canonical.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Runs one command on the board. Change sets go to every subscriber.
    pub async fn execute(&self, envelope: Envelope, origin: Origin) -> Result<Value, ApiError> {
        if let Command::RenderPng {
            center,
            width_mm,
            layers,
            px,
        } = envelope.command
        {
            let request = RenderRequest {
                center,
                width_mm,
                layers,
                px,
            };
            return self.render(request, envelope.expected_revision).await;
        }
        let (reply, answer) = oneshot::channel();
        self.ask(Request::Execute {
            envelope,
            origin,
            reply,
        })?;
        answer.await.map_err(|_| gone())?
    }

    /// Draws the board as it is now. The session thread only copies what the picture needs;
    /// the drawing runs on the blocking pool, so commands and other boards carry on.
    async fn render(
        &self,
        request: RenderRequest,
        expected_revision: Option<u64>,
    ) -> Result<Value, ApiError> {
        render::check(&request)?;
        let (reply, answer) = oneshot::channel();
        self.ask(Request::RenderInput {
            expected_revision,
            reply,
        })?;
        let input = answer.await.map_err(|_| gone())??;
        let picture = tokio::task::spawn_blocking(move || render::render(input, &request))
            .await
            .map_err(|e| ApiError::internal(format!("rendering failed: {e}")))??;
        serde_json::to_value(picture)
            .map_err(|e| ApiError::internal(format!("the picture can't be sent: {e}")))
    }

    /// Subscribes to the board: a snapshot now and every change after it.
    pub async fn subscribe(&self) -> Result<Subscription, ApiError> {
        let (reply, answer) = oneshot::channel();
        self.ask(Request::Subscribe { reply })?;
        answer.await.map_err(|_| gone())?
    }

    /// What `list_open` says about the board.
    pub async fn info(&self) -> Result<BoardInfo, ApiError> {
        let (reply, answer) = oneshot::channel();
        self.ask(Request::Info { reply })?;
        answer.await.map_err(|_| gone())
    }

    /// Reads the board's file again, discarding unsaved edits.
    pub async fn reload(&self) -> Result<(), ApiError> {
        let (reply, answer) = oneshot::channel();
        self.ask(Request::Reload { reply })?;
        answer.await.map_err(|_| gone())?
    }

    /// Asks the session to look at the board's file, which may have changed. Never blocks;
    /// several calls before the session gets to it make one check.
    pub fn disk_changed(&self) {
        if !self.disk_check_queued.swap(true, Ordering::AcqRel) {
            let _ = self.requests.send(Request::DiskChanged);
        }
    }

    fn ask(&self, request: Request) -> Result<(), ApiError> {
        self.requests.send(request).map_err(|_| gone())
    }
}

fn gone() -> ApiError {
    ApiError::internal("the board's session has ended")
}

struct Session {
    doc: Document,
    events: broadcast::Sender<Frame>,
    /// The hash of a file on disk that differs from the document's while it has unsaved
    /// edits. Clients were told; `save` is refused until a forced save or a reload.
    conflict: Option<[u8; 32]>,
    disk_check_queued: Arc<AtomicBool>,
}

impl Session {
    fn run(mut self, mut requests: mpsc::UnboundedReceiver<Request>) {
        while let Some(request) = requests.blocking_recv() {
            match request {
                Request::Execute {
                    envelope,
                    origin,
                    reply,
                } => {
                    let _ = reply.send(self.execute(envelope, origin));
                }
                Request::Subscribe { reply } => {
                    let _ = reply.send(self.subscribe());
                }
                Request::Info { reply } => {
                    let _ = reply.send(board_info(&self.doc));
                }
                Request::RenderInput {
                    expected_revision,
                    reply,
                } => {
                    let revision = self.doc.revision();
                    let result = match expected_revision {
                        Some(expected) if expected != revision => {
                            Err(ApiError::revision_mismatch(expected, revision))
                        }
                        _ => Ok(RenderInput {
                            board: self.doc.board.clone(),
                            text_variables: self
                                .doc
                                .project
                                .as_ref()
                                .map(|p| p.text_variables.clone())
                                .unwrap_or_default(),
                            revision,
                        }),
                    };
                    let _ = reply.send(result);
                }
                Request::Reload { reply } => {
                    let result = self.doc.reload().map(|()| self.reloaded());
                    let _ = reply.send(result);
                }
                Request::DiskChanged => {
                    self.disk_check_queued.store(false, Ordering::Release);
                    self.check_disk();
                }
            }
        }
    }

    fn execute(&mut self, envelope: Envelope, origin: Origin) -> Result<Value, ApiError> {
        let is_save = matches!(envelope.command, Command::Save { .. });
        let (result, change_set) = self.doc.execute(envelope, origin)?;
        if is_save {
            // The file is now ours; a conflict about the one it replaced is over.
            self.conflict = None;
        }
        if let Some(change_set) = change_set {
            match serde_json::to_value(&change_set) {
                Ok(Value::Object(fields)) => self.broadcast(self.frame("change_set", fields)),
                _ => tracing::error!("a change set of {} can't be written", self.doc.key),
            }
        }
        Ok(result)
    }

    fn subscribe(&self) -> Result<Subscription, ApiError> {
        let mut frames = vec![self.snapshot()?];
        if self.conflict.is_some() {
            frames.push(self.frame("conflict", Map::new()));
        }
        Ok(Subscription {
            frames,
            events: self.events.subscribe(),
        })
    }

    /// Looks at the board's file after the watcher saw it change.
    fn check_disk(&mut self) {
        match disk_state(&self.doc) {
            DiskState::Unchanged => {
                // Back to the file the document knows, such as after the session's own save.
                self.conflict = None;
            }
            DiskState::Missing => {
                tracing::debug!("{} is missing; waiting for it to return", self.doc.key);
            }
            DiskState::Unreadable(e) => {
                tracing::warn!("{} can't be read now: {e}", self.doc.key);
            }
            DiskState::Changed { hash, .. } if self.doc.dirty => {
                if self.conflict != Some(hash) {
                    self.conflict = Some(hash);
                    tracing::info!(
                        "{} changed on disk while it has unsaved edits",
                        self.doc.key
                    );
                    self.broadcast(self.frame("conflict", Map::new()));
                }
            }
            DiskState::Changed { bytes, .. } => match self.doc.reload_from(bytes) {
                Ok(()) => {
                    tracing::info!("{} changed on disk; reloaded", self.doc.key);
                    self.reloaded();
                }
                // Perhaps half written: the next change event tries again.
                Err(e) => tracing::info!("{} changed on disk but not reloaded: {e}", self.doc.key),
            },
        }
    }

    /// Tells every subscriber the board was read again: a snapshot, then `board_reloaded`.
    fn reloaded(&mut self) {
        self.conflict = None;
        match self.snapshot() {
            Ok(snapshot) => self.broadcast(snapshot),
            Err(e) => tracing::error!("{}: no snapshot after the reload: {e}", self.doc.key),
        }
        let mut fields = Map::new();
        fields.insert("revision".into(), json!(self.doc.revision()));
        self.broadcast(self.frame("board_reloaded", fields));
    }

    /// The whole board as the file would hold it, with the project's text variables.
    fn snapshot(&self) -> Result<Frame, ApiError> {
        let text = lf_pcb_io::write_board_transport(&self.doc.board)
            .map_err(|e| ApiError::unsupported(format!("the board can't be sent as text: {e}")))?;
        let text_variables = self
            .doc
            .project
            .as_ref()
            .map(|p| json!(p.text_variables))
            .unwrap_or_else(|| json!({}));
        let mut fields = Map::new();
        fields.insert("revision".into(), json!(self.doc.revision()));
        fields.insert("text".into(), Value::String(text));
        fields.insert("text_variables".into(), text_variables);
        Ok(self.frame("snapshot", fields))
    }

    /// A frame of this type about this board, with these fields after `type` and `board`.
    fn frame(&self, kind: &str, fields: Map<String, Value>) -> Frame {
        let mut frame = Map::new();
        frame.insert("type".into(), Value::String(kind.into()));
        frame.insert("board".into(), Value::String(self.doc.key.clone()));
        frame.extend(fields);
        Arc::from(Value::Object(frame).to_string())
    }

    fn broadcast(&self, frame: Frame) {
        // No subscribers is fine: the frame has nowhere to go.
        let _ = self.events.send(frame);
    }
}
