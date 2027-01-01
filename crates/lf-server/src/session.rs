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
use std::time::Duration;

use axum::extract::ws::Utf8Bytes;
use lf_api::{ApiError, BoardInfo, Command, Document, Envelope, board_info};
use lf_board::net_settings::NetSettings;
use lf_commit::Origin;
use lf_render::Ratsnest;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc::{UnboundedSender, WeakUnboundedSender};
use tokio::sync::{Semaphore, broadcast, mpsc, oneshot};

use crate::render::{self, RenderInput, RenderRequest};
use crate::save::{DiskState, disk_state, project_disk_state};

/// A JSON text frame, shared by every subscriber it goes to: cloning it shares the bytes, so
/// a snapshot is held once however many clients it goes to.
pub type Frame = Utf8Bytes;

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
        envelope: Box<Envelope>,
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
        /// Whether the picture draws the ratsnest, whose lines are then taken too.
        ratsnest: bool,
        reply: oneshot::Sender<Result<RenderInput, ApiError>>,
    },
    Reload {
        reply: oneshot::Sender<Result<(), ApiError>>,
    },
    /// Look at the file on disk. `retry` is true when the session's own timer asked, after a
    /// check that couldn't read the file, and false for a file event.
    DiskChanged {
        retry: bool,
    },
}

/// How long to wait before looking again at a file that couldn't be read.
const RETRY_AFTER: Duration = Duration::from_millis(500);
/// How many times in a row a file that couldn't be read is looked at again.
const MAX_RETRIES: u8 = 3;

/// A handle to a board's session. Cloning it is cheap; the session ends when every handle is
/// dropped.
#[derive(Clone)]
pub struct SessionHandle {
    key: Arc<str>,
    path: Arc<PathBuf>,
    project_path: Arc<PathBuf>,
    // Unbounded, and bounded in practice: a WebSocket client awaits each command before it
    // reads the next frame (see `ws`), so it has one request in flight, and `disk_changed`
    // queues at most one check at a time. MCP calls are one request each.
    requests: UnboundedSender<Request>,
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
            project_path: Arc::new(doc.project_path()),
            requests,
            disk_check_queued: disk_check_queued.clone(),
        };
        let session = Session {
            doc,
            events: broadcast::channel(BROADCAST_CAPACITY).0,
            conflict: None,
            project_conflict: None,
            disk_check_queued,
            snapshot: None,
            retry: handle.requests.downgrade(),
            retries: 0,
            retry_after: RETRY_AFTER,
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

    /// The board's project file, beside it: it may not exist.
    pub fn project_path(&self) -> &Path {
        &self.project_path
    }

    /// Runs one command on the board. Change sets go to every subscriber.
    pub async fn execute(&self, envelope: Envelope, origin: Origin) -> Result<Value, ApiError> {
        if matches!(envelope.command, Command::RenderPng { .. }) {
            let Envelope {
                expected_revision,
                frame,
                command,
                ..
            } = envelope;
            let request = RenderRequest::from_command(command, frame)
                .expect("a render_png command makes a render request");
            return self.render(request, expected_revision).await;
        }
        let (reply, answer) = oneshot::channel();
        self.ask(Request::Execute {
            envelope: Box::new(envelope),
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
        self.render_with(request, expected_revision, render::render)
            .await
    }

    /// [`SessionHandle::render`], with the drawing given.
    async fn render_with<D>(
        &self,
        request: RenderRequest,
        expected_revision: Option<u64>,
        draw: D,
    ) -> Result<Value, ApiError>
    where
        D: FnOnce(RenderInput, &RenderRequest) -> Result<lf_api::RenderedPng, ApiError>
            + Send
            + 'static,
    {
        render::check(&request)?;
        // One render at a time across the server, taken before the board is copied: each
        // render holds a copy of the board and its scene, and the GPU draws one at a time
        // anyway.
        let turn = RENDERS
            .acquire()
            .await
            .map_err(|_| ApiError::internal("the renderer has shut down"))?;
        let (reply, answer) = oneshot::channel();
        self.ask(Request::RenderInput {
            expected_revision,
            ratsnest: request.ratsnest == Some(true),
            reply,
        })?;
        let input = answer.await.map_err(|_| gone())??;
        // The turn goes with the drawing: a caller that gives up, and drops this future, mustn't
        // free it while the blocking pool is still drawing.
        let picture = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            draw(input, &request)
        })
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

    /// Asks the session to look at the board's file and its project file, which may have
    /// changed. Never blocks;
    /// several calls before the session gets to it make one check.
    pub fn disk_changed(&self) {
        if !self.disk_check_queued.swap(true, Ordering::AcqRel) {
            let _ = self.requests.send(Request::DiskChanged { retry: false });
        }
    }

    fn ask(&self, request: Request) -> Result<(), ApiError> {
        self.requests.send(request).map_err(|_| gone())
    }
}

/// The render turn: see [`SessionHandle::render`].
static RENDERS: Semaphore = Semaphore::const_new(1);

fn gone() -> ApiError {
    ApiError::internal("the board's session has ended")
}

struct Session {
    doc: Document,
    events: broadcast::Sender<Frame>,
    /// The hash of a file on disk that differs from the document's while it has unsaved
    /// edits. Clients were told; `save` is refused until a forced save or a reload.
    conflict: Option<[u8; 32]>,
    /// The same for the project file: the hash of the file on disk, or `None` when it is gone.
    project_conflict: Option<Option<[u8; 32]>>,
    disk_check_queued: Arc<AtomicBool>,
    /// The last snapshot made and the revision it shows, for subscribers that come before
    /// the board changes again.
    snapshot: Option<(u64, Frame)>,
    /// How the session asks itself to look at the file again.
    retry: WeakUnboundedSender<Request>,
    /// How many looks in a row have failed to read the file.
    retries: u8,
    retry_after: Duration,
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
                    let _ = reply.send(self.execute(*envelope, origin));
                }
                Request::Subscribe { reply } => {
                    let _ = reply.send(self.subscribe());
                }
                Request::Info { reply } => {
                    let _ = reply.send(board_info(&self.doc));
                }
                Request::RenderInput {
                    expected_revision,
                    ratsnest,
                    reply,
                } => {
                    let revision = self.doc.revision();
                    let result = match expected_revision {
                        Some(expected) if expected != revision => {
                            Err(ApiError::revision_mismatch(expected, revision))
                        }
                        _ => self.render_input(ratsnest),
                    };
                    let _ = reply.send(result);
                }
                Request::Reload { reply } => {
                    let result = self.doc.reload().map(|()| self.reloaded());
                    let _ = reply.send(result);
                }
                Request::DiskChanged { retry } => self.disk_requested(retry),
            }
        }
    }

    /// What a render needs of the board as it is now. The missing connections that edits left
    /// are worked out first, whether or not the picture shows them.
    fn render_input(&mut self, ratsnest: bool) -> Result<RenderInput, ApiError> {
        self.doc.refresh_unconnected();
        let ratsnest = if ratsnest {
            Ratsnest::from_connectivity(&self.doc.board, self.doc.unconnected_engine()?)
        } else {
            Ratsnest::default()
        };
        Ok(RenderInput {
            board: self.doc.board.clone(),
            text_variables: self
                .doc
                .project_settings()
                .map(|p| p.text_variables.clone())
                .unwrap_or_default(),
            flashing: self.doc.connectivity().flashing().clone(),
            ratsnest,
            revision: self.doc.revision(),
        })
    }

    fn execute(&mut self, envelope: Envelope, origin: Origin) -> Result<Value, ApiError> {
        let is_save = matches!(envelope.command, Command::Save { .. });
        let (result, change_set) = self.doc.execute(envelope, origin)?;
        // A snapshot of an older revision will never be sent again.
        if self
            .snapshot
            .as_ref()
            .is_some_and(|(at, _)| *at != self.doc.revision())
        {
            self.snapshot = None;
        }
        if is_save {
            // The files are now ours; a conflict about those it replaced is over. A project the
            // save left alone is looked at again when the board's rename is seen.
            self.conflict = None;
            self.project_conflict = None;
        }
        if let Some(change_set) = change_set {
            match serde_json::to_value(&change_set) {
                Ok(Value::Object(fields)) => self.broadcast(self.frame("change_set", fields)),
                _ => tracing::error!("a change set of {} can't be written", self.doc.key),
            }
        }
        Ok(result)
    }

    fn subscribe(&mut self) -> Result<Subscription, ApiError> {
        let mut frames = vec![self.snapshot()?];
        if self.conflict.is_some() {
            frames.push(self.conflict_frame(self.doc.key.clone()));
        }
        if self.project_conflict.is_some() {
            frames.push(self.conflict_frame(self.doc.project_key()));
        }
        Ok(Subscription {
            frames,
            events: self.events.subscribe(),
        })
    }

    /// A queued check has come up. A file event (`retry` false) starts the count of failed
    /// looks afresh; the session's own timer does not.
    fn disk_requested(&mut self, retry: bool) {
        self.disk_check_queued.store(false, Ordering::Release);
        if !retry {
            self.retries = 0;
        }
        self.check_disk();
    }

    /// Looks at the board's file and its project file after the watcher saw one change. With
    /// no unsaved edits, a change to either reads the board again; with some, it is a
    /// conflict naming the file.
    fn check_disk(&mut self) {
        let board = disk_state(&self.doc);
        let project = project_disk_state(&self.doc);
        for (state, file) in [(&board, &self.doc.key), (&project, &self.doc.project_key())] {
            if let DiskState::Unreadable(e) = state {
                tracing::warn!("{file} can't be read now: {e}");
            }
        }
        if matches!(board, DiskState::Unreadable(_)) || matches!(project, DiskState::Unreadable(_))
        {
            self.retry_later();
            return;
        }
        if matches!(board, DiskState::Missing) {
            tracing::debug!("{} is missing; waiting for it to return", self.doc.key);
            self.retries = 0;
            return;
        }
        // A project file that is gone is a change too: a reload reads the board without it.
        let project_hash = match &project {
            DiskState::Changed { hash, .. } => Some(Some(*hash)),
            DiskState::Missing => Some(None),
            _ => None,
        };
        let board = match board {
            DiskState::Changed { hash, bytes } => Some((hash, bytes)),
            _ => None,
        };
        if board.is_none() {
            // Back to the file the document knows, such as after the session's own save.
            self.conflict = None;
        }
        if project_hash.is_none() {
            self.project_conflict = None;
        }
        if board.is_none() && project_hash.is_none() {
            self.retries = 0;
            return;
        }
        if self.doc.dirty {
            self.retries = 0;
            if let Some((hash, _)) = &board
                && self.conflict != Some(*hash)
            {
                self.conflict = Some(*hash);
                tracing::info!(
                    "{} changed on disk while it has unsaved edits",
                    self.doc.key
                );
                self.broadcast(self.conflict_frame(self.doc.key.clone()));
            }
            if let Some(hash) = project_hash
                && self.project_conflict != Some(hash)
            {
                self.project_conflict = Some(hash);
                let file = self.doc.project_key();
                tracing::info!("{file} changed on disk while the board has unsaved edits");
                self.broadcast(self.conflict_frame(file));
            }
            return;
        }
        let reloaded = match board {
            Some((_, bytes)) => self.doc.reload_from(bytes),
            None => self.doc.reload(),
        };
        match reloaded {
            Ok(()) => {
                self.retries = 0;
                tracing::info!("{} or its project changed on disk; reloaded", self.doc.key);
                self.reloaded();
            }
            // Perhaps half written: the next change event tries again, and so does a timer, in
            // case no event comes.
            Err(e) => {
                tracing::info!("{} changed on disk but not reloaded: {e}", self.doc.key);
                self.retry_later();
            }
        }
    }

    /// After a check that couldn't read the file: queues one more check after a delay, up to
    /// [`MAX_RETRIES`] in a row. The editor that wrote the file may send no further event.
    fn retry_later(&mut self) {
        if self.retries >= MAX_RETRIES {
            return;
        }
        self.retries += 1;
        let (retry, queued, after) = (
            self.retry.clone(),
            self.disk_check_queued.clone(),
            self.retry_after,
        );
        let spawned = std::thread::Builder::new()
            .name(format!("retry {}", self.doc.key))
            .spawn(move || {
                std::thread::sleep(after);
                // The session may have ended, or a file event queued a check already.
                if let Some(requests) = retry.upgrade()
                    && !queued.swap(true, Ordering::AcqRel)
                {
                    let _ = requests.send(Request::DiskChanged { retry: true });
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("{}: can't schedule another look: {e}", self.doc.key);
        }
    }

    /// Tells every subscriber the board was read again: a snapshot, then `board_reloaded`.
    /// With no subscribers there is no one to send the snapshot to, so none is made.
    fn reloaded(&mut self) {
        self.conflict = None;
        self.project_conflict = None;
        self.snapshot = None;
        if self.events.receiver_count() > 0 {
            match self.snapshot() {
                Ok(snapshot) => self.broadcast(snapshot),
                Err(e) => tracing::error!("{}: no snapshot after the reload: {e}", self.doc.key),
            }
        }
        let mut fields = Map::new();
        fields.insert("revision".into(), json!(self.doc.revision()));
        let info = board_info(&self.doc);
        fields.insert("lossless_save".into(), json!(info.lossless_save));
        if let Some(reason) = info.lossy_reason {
            fields.insert("lossy_reason".into(), json!(reason));
        }
        fields.insert("warnings".into(), json!(info.warnings));
        self.broadcast(self.frame("board_reloaded", fields));
    }

    /// The whole board as the file would hold it, with the project's text variables and the
    /// board's nets in its order, which a replica's connectivity numbers them by. It is written
    /// into the frame once, and kept until the revision moves on.
    fn snapshot(&mut self) -> Result<Frame, ApiError> {
        let revision = self.doc.revision();
        if let Some((at, frame)) = &self.snapshot
            && *at == revision
        {
            return Ok(frame.clone());
        }
        self.snapshot = None;
        let text = lf_pcb_io::write_board_transport(&self.doc.board)
            .map_err(|e| ApiError::unsupported(format!("the board can't be sent as text: {e}")))?;
        let empty = std::collections::BTreeMap::new();
        let no_net_settings = NetSettings::default();
        let frame = SnapshotFrame {
            kind: "snapshot",
            board: &self.doc.key,
            revision,
            text: &text,
            text_variables: self
                .doc
                .project_settings()
                .map_or(&empty, |p| &p.text_variables),
            net_settings: self
                .doc
                .project_settings()
                .map_or(&no_net_settings, |p| &p.net_settings),
            project_classes: self.doc.board.project_net_settings().is_some(),
            stale_fills: self.doc.stale_fills(),
            nets: self
                .doc
                .board
                .nets
                .iter()
                .map(|n| n.name.as_str())
                .collect(),
        };
        let json = serde_json::to_string(&frame)
            .map_err(|e| ApiError::internal(format!("the snapshot can't be written: {e}")))?;
        drop(text);
        let frame = Frame::from(json);
        self.snapshot = Some((revision, frame.clone()));
        Ok(frame)
    }

    /// A `conflict` frame naming the file that changed, as a path in the workspace.
    fn conflict_frame(&self, file: String) -> Frame {
        let mut fields = Map::new();
        fields.insert("file".into(), Value::String(file));
        self.frame("conflict", fields)
    }

    /// A frame of this type about this board, with these fields after `type` and `board`.
    fn frame(&self, kind: &str, fields: Map<String, Value>) -> Frame {
        let mut frame = Map::new();
        frame.insert("type".into(), Value::String(kind.into()));
        frame.insert("board".into(), Value::String(self.doc.key.clone()));
        frame.extend(fields);
        Frame::from(Value::Object(frame).to_string())
    }

    fn broadcast(&self, frame: Frame) {
        // No subscribers is fine: the frame has nowhere to go.
        let _ = self.events.send(frame);
    }
}

/// The `snapshot` frame, written straight from the board's text without copying it into a
/// JSON value first.
#[derive(serde::Serialize)]
struct SnapshotFrame<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    board: &'a str,
    revision: u64,
    text: &'a str,
    text_variables: &'a std::collections::BTreeMap<String, String>,
    net_settings: &'a NetSettings,
    /// Whether the board reads its nets' classes from `net_settings`, rather than from its own
    /// file's.
    project_classes: bool,
    /// The board's net names, in its order.
    nets: Vec<&'a str>,
    /// The zones whose fills are out of date, as a change set lists them.
    stale_fills: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> Document {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb")
            .canonicalize()
            .unwrap();
        Document::open(&path, "pic_programmer.kicad_pcb".into()).unwrap()
    }

    fn session() -> Session {
        Session {
            doc: demo(),
            events: broadcast::channel(BROADCAST_CAPACITY).0,
            conflict: None,
            project_conflict: None,
            disk_check_queued: Arc::default(),
            snapshot: None,
            retry: mpsc::unbounded_channel().0.downgrade(),
            retries: 0,
            retry_after: Duration::from_millis(10),
        }
    }

    #[test]
    fn subscribers_at_one_revision_share_one_snapshot() {
        let mut session = session();
        let a = session.subscribe().unwrap().frames.remove(0);
        let b = session.subscribe().unwrap().frames.remove(0);
        assert_eq!(a.as_str().as_ptr(), b.as_str().as_ptr());
        let frame: Value = serde_json::from_str(&a).unwrap();
        assert_eq!(frame["type"], "snapshot");
        assert_eq!(frame["board"], "pic_programmer.kicad_pcb");
        assert!(frame["text"].as_str().unwrap().starts_with("(kicad_pcb"));

        // A change moves the revision on and lets the old snapshot go.
        let command = Command::MoveFootprint {
            id: "U3".into(),
            x: 10.0,
            y: 20.0,
        };
        session
            .execute(Envelope::new(command), Origin::Server)
            .unwrap();
        assert!(session.snapshot.is_none());
        let c = session.subscribe().unwrap().frames.remove(0);
        assert_ne!(a.as_str().as_ptr(), c.as_str().as_ptr());
    }

    #[test]
    fn a_reload_with_no_subscribers_makes_no_snapshot() {
        let mut session = session();
        session.reloaded();
        assert!(session.snapshot.is_none());
        let _listening = session.events.subscribe();
        session.reloaded();
        assert!(session.snapshot.is_some());
    }

    /// A file that can't be read back (here, one cut off partway) is looked at again after a
    /// delay, up to three times, and a file event starts the count afresh.
    #[test]
    fn a_failed_check_schedules_a_retry() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-session/retry");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("pic_programmer.kicad_pcb");
        let demo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
        std::fs::copy(demo, &file).unwrap();
        let doc = Document::open(&file.canonicalize().unwrap(), "pic.kicad_pcb".into()).unwrap();
        let (requests, mut queue) = mpsc::unbounded_channel();
        let mut session = Session {
            doc,
            events: broadcast::channel(BROADCAST_CAPACITY).0,
            conflict: None,
            project_conflict: None,
            disk_check_queued: Arc::default(),
            snapshot: None,
            retry: requests.downgrade(),
            retries: 0,
            retry_after: Duration::from_millis(10),
        };
        std::fs::write(&file, "(kicad_pcb (version 2026").unwrap();

        let mut tries = 0;
        session.check_disk();
        loop {
            let waited = std::time::Instant::now();
            let got = loop {
                match queue.try_recv() {
                    Ok(request) => break Some(request),
                    Err(_) if waited.elapsed() < Duration::from_millis(300) => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break None,
                }
            };
            let Some(Request::DiskChanged { retry: true }) = got else {
                assert!(got.is_none(), "only retries are queued");
                break;
            };
            tries += 1;
            session.disk_requested(true);
        }
        assert_eq!(tries, MAX_RETRIES, "the first check and each retry fail");

        // A file event is a fresh start.
        session.disk_requested(false);
        let retry = queue.blocking_recv().unwrap();
        assert!(matches!(retry, Request::DiskChanged { retry: true }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A render whose caller gives up keeps its turn until the drawing ends.
    #[tokio::test]
    async fn an_abandoned_render_holds_its_turn_until_it_is_drawn() {
        let handle = SessionHandle::spawn(demo()).unwrap();
        let (started_tx, started) = std::sync::mpsc::channel();
        let (finish, finished) = std::sync::mpsc::channel::<()>();
        let request = RenderRequest {
            px: Some(16),
            ..RenderRequest::default()
        };
        let caller = {
            let handle = handle.clone();
            tokio::spawn(async move {
                handle
                    .render_with(request, None, move |_, _| {
                        started_tx.send(()).unwrap();
                        let _ = finished.recv();
                        Err(ApiError::internal("test draw"))
                    })
                    .await
            })
        };
        tokio::task::spawn_blocking(move || started.recv().unwrap())
            .await
            .unwrap();
        assert_eq!(RENDERS.available_permits(), 0, "drawing holds the turn");
        caller.abort();
        let _ = caller.await;
        assert_eq!(
            RENDERS.available_permits(),
            0,
            "an abandoned render still holds it"
        );

        finish.send(()).unwrap();
        for _ in 0..200 {
            if RENDERS.available_permits() == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the turn was never given back");
    }

    /// A render with the ratsnest straight after an edit, with no other question in between,
    /// has the lines of the revision: the session works out what the edit left.
    #[tokio::test]
    async fn a_render_right_after_an_edit_has_the_lines_of_its_revision() {
        let handle = SessionHandle::spawn(demo()).unwrap();
        let command = Command::MoveFootprint {
            id: "U3".into(),
            x: 10.0,
            y: 20.0,
        };
        handle
            .execute(Envelope::new(command), Origin::Server)
            .await
            .unwrap();
        let request = RenderRequest {
            px: Some(16),
            ratsnest: Some(true),
            ..RenderRequest::default()
        };
        let (given, taken) = std::sync::mpsc::channel();
        let drawn = handle
            .render_with(request, None, move |input, _| {
                given.send(input).unwrap();
                Err(ApiError::internal("test draw"))
            })
            .await;
        assert_eq!(drawn.unwrap_err().message, "test draw");
        let input = taken.recv().unwrap();
        let fresh = lf_connectivity::Connectivity::build(&input.board);
        assert!(!input.ratsnest.lines.is_empty());
        assert_eq!(
            input.ratsnest,
            Ratsnest::from_connectivity(&input.board, &fresh)
        );
    }
}
