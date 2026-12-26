// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The live protocol at `/ws`: JSON text frames.
//!
//! From the client:
//!
//! - `{"type":"subscribe","board":"<path>"}` opens the board if it isn't open and sends a
//!   `snapshot`, then every change to it. Subscribing again sends a fresh snapshot.
//! - `{"type":"command","id":<u64>,"envelope":{...}}` runs a command and answers with
//!   `result` or `error` carrying the same `id`. The envelope is an [`lf_api::Envelope`], as
//!   `schemas/v0/envelope.json` describes it. It sits in its own object because commands
//!   have an `id` of their own (the item's). A key the envelope doesn't know is refused with
//!   `invalid_argument`, so a misspelt `expected_revision` can't silently drop the guard.
//! - `{"type":"reload","board":"<path>"}` reads the board's file again, discarding unsaved
//!   edits: the way out of a `conflict` other than `save` with `force`.
//!
//! From the server:
//!
//! - `{"type":"snapshot","board","revision","text","text_variables","net_settings",
//!   "project_classes","nets"}`
//! - `{"type":"result","id","result"}` or `{"type":"error","id","error"}`; `id` is null for a
//!   frame that couldn't be read or a failed `subscribe` or `reload`
//! - `{"type":"change_set","board",...change set}` to every subscriber, the sender included
//! - `{"type":"board_reloaded","board","revision","lossless_save","lossy_reason","warnings"}`,
//!   after the snapshot of the reloaded board; `lossy_reason` is present only when
//!   `lossless_save` is false
//! - `{"type":"conflict","board","file"}`, naming the board or project file that changed
//!
//! A client that reads too slowly to keep up loses the frames it missed and gets a fresh
//! `snapshot` instead, so it never holds up the board or other clients.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::Ordering;

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{Request, State};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use lf_api::{ApiError, Envelope};
use lf_commit::Origin;
use serde_json::{Map, Value, json};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

use crate::AppState;
use crate::guard::{forbidden, request_host};
use crate::session::{Frame, SessionHandle, Subscription};

/// How many frames may wait for a client's socket before the board's frames are held back
/// (and the client resynced if it falls further behind).
const OUTGOING_CAPACITY: usize = 64;

/// The largest message a client may send, in bytes.
pub const MAX_INCOMING: usize = 1 << 20;

/// Upgrades a request to a WebSocket, if its origin is the server's own.
pub async fn upgrade(
    State(state): State<AppState>,
    ws: WebSocketUpgrade,
    request: Request,
) -> Response {
    let host = request_host(&request).unwrap_or_default();
    if !state.guard.allows_origin(request.headers(), &host) {
        return forbidden("WebSocket connections are only taken from this server's own pages");
    }
    // A frame from the browser is one command; a megabyte is far more than any needs, and
    // stops a client from making the server hold the default 64 MiB per message.
    let ws = ws
        .max_message_size(MAX_INCOMING)
        .max_frame_size(MAX_INCOMING);
    let n = state.connections.fetch_add(1, Ordering::Relaxed) + 1;
    ws.on_upgrade(move |socket| connection(socket, state, format!("ws-{n}")))
}

/// One client, from upgrade to close.
async fn connection(socket: WebSocket, state: AppState, client: String) {
    let (mut sink, mut stream) = socket.split();
    let (outgoing, mut queue) = mpsc::channel::<Frame>(OUTGOING_CAPACITY);
    let mut shutdown = state.shutdown.clone();

    // The writer: frames to the socket, and a close frame when the server stops.
    let mut stopping = shutdown.clone();
    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                frame = queue.recv() => match frame {
                    Some(frame) => {
                        if sink.send(Message::Text(frame)).await.is_err() {
                            return;
                        }
                    }
                    None => break,
                },
                () = stopped(&mut stopping) => break,
            }
        }
        let close = CloseFrame {
            code: close_code::AWAY,
            reason: Utf8Bytes::from_static("the server is stopping"),
        };
        let _ = sink.send(Message::Close(Some(close))).await;
    });

    let mut client = Client {
        state: &state,
        origin: Origin::Browser { client },
        outgoing,
        forwarders: HashMap::new(),
    };
    loop {
        tokio::select! {
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    if !client.handle(text.as_str()).await {
                        break;
                    }
                }
                Some(Ok(Message::Binary(_))) => {
                    let error = ApiError::invalid("frames are JSON text, not binary");
                    if !client.send(error_frame(None, &error)).await {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            () = stopped(&mut shutdown) => break,
        }
    }
    for (_, forwarder) in client.forwarders.drain() {
        forwarder.abort();
    }
    drop(client);
    let _ = writer.await;
}

struct Client<'a> {
    state: &'a AppState,
    origin: Origin,
    outgoing: mpsc::Sender<Frame>,
    /// One task per subscribed board, by handle, forwarding its broadcasts to this client.
    forwarders: HashMap<String, JoinHandle<()>>,
}

/// A frame from the client, read.
enum Incoming {
    Subscribe { board: String },
    Reload { board: String },
    Command { id: u64, envelope: Box<Envelope> },
}

impl Client<'_> {
    /// Handles one frame. False when the client has gone.
    async fn handle(&mut self, text: &str) -> bool {
        let incoming = match decode(text) {
            Ok(incoming) => incoming,
            Err((id, error)) => return self.send(error_frame(id, &error)).await,
        };
        match incoming {
            Incoming::Command { id, envelope } => {
                let frame = match self
                    .state
                    .project
                    .execute(*envelope, self.origin.clone())
                    .await
                {
                    Ok(result) => json!({"type": "result", "id": id, "result": result}),
                    Err(error) => error_frame(Some(id), &error),
                };
                self.send(frame).await
            }
            Incoming::Subscribe { board } => match self.resubscribe(&board).await {
                Ok(alive) => alive,
                Err(error) => self.send(error_frame(None, &error)).await,
            },
            Incoming::Reload { board } => {
                let result = match self.state.project.find(Some(&board)) {
                    Ok(board) => board.reload().await,
                    Err(e) => Err(e),
                };
                match result {
                    // Every subscriber, this client included, gets the snapshot.
                    Ok(()) => true,
                    Err(error) => self.send(error_frame(None, &error)).await,
                }
            }
        }
    }

    /// Subscribes to a board, replacing any subscription this client has to it. See
    /// [`hand_over`]. Ok(false) when the client has gone.
    async fn resubscribe(&mut self, name: &str) -> Result<bool, ApiError> {
        let board = self.state.project.board(name).await?;
        let asking = board.clone();
        hand_over(&mut self.forwarders, &self.outgoing, &board, || {
            asking.subscribe()
        })
        .await
    }

    async fn send(&self, frame: Value) -> bool {
        self.outgoing
            .send(Frame::from(frame.to_string()))
            .await
            .is_ok()
    }
}

/// Replaces a client's subscription to `board`. The new subscription is made first, so a
/// failure leaves the old one running. Then the old forwarder is stopped and waited for, so
/// nothing it held can follow the new snapshot, and the snapshot's frames are sent and a new
/// forwarder started.
///
/// Changes made while the subscription is being made reach the client twice. If the board is
/// at N when the snapshot is taken, the old forwarder may pass on N+1 before it is stopped, so
/// the client sees N+1, then snapshot N, then N+1 from the new forwarder. The snapshot resets
/// the client's view to N, and the repeat brings it back to N+1. If the old forwarder was in
/// the middle of a resync of its own, the client sees its snapshot M (M >= N), then snapshot
/// N, then N+1 up to M again. Nothing is lost, and every snapshot resets the viewer.
/// Ok(false) when the client has gone.
async fn hand_over<F, Fut>(
    forwarders: &mut HashMap<String, JoinHandle<()>>,
    outgoing: &mpsc::Sender<Frame>,
    board: &SessionHandle,
    subscribe: F,
) -> Result<bool, ApiError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Subscription, ApiError>>,
{
    let subscription = subscribe().await?;
    if let Some(old) = forwarders.remove(board.key()) {
        old.abort();
        // Cancelled or finished, it has stopped sending either way.
        let _ = old.await;
    }
    for frame in subscription.frames {
        if outgoing.send(frame).await.is_err() {
            return Ok(false);
        }
    }
    let forwarder = tokio::spawn(forward(
        board.clone(),
        subscription.events,
        outgoing.clone(),
    ));
    forwarders.insert(board.key().to_string(), forwarder);
    Ok(true)
}

/// Passes a board's broadcasts to one client. If the client fell so far behind that frames
/// were dropped, it is sent a fresh snapshot and carries on from there.
async fn forward(
    board: SessionHandle,
    events: broadcast::Receiver<Frame>,
    outgoing: mpsc::Sender<Frame>,
) {
    let key = board.key().to_string();
    forward_with(&key, events, outgoing, || board.subscribe()).await;
}

/// [`forward`], with the way to subscribe again given.
async fn forward_with<F, Fut>(
    key: &str,
    mut events: broadcast::Receiver<Frame>,
    outgoing: mpsc::Sender<Frame>,
    mut subscribe: F,
) where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Subscription, ApiError>>,
{
    loop {
        match events.recv().await {
            Ok(frame) => {
                if outgoing.send(frame).await.is_err() {
                    return;
                }
            }
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::info!("a client of {key} missed {missed} frames; sending a snapshot");
                let subscription = match subscribe().await {
                    Ok(subscription) => subscription,
                    Err(e) => {
                        // Tell the client, which would otherwise wait on a board that has
                        // gone quiet; an error with no id answers no command.
                        let frame = error_frame(None, &e);
                        let _ = outgoing.send(Frame::from(frame.to_string())).await;
                        return;
                    }
                };
                for frame in subscription.frames {
                    if outgoing.send(frame).await.is_err() {
                        return;
                    }
                }
                events = subscription.events;
            }
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

/// Reads a client frame. An error carries the command's `id` when it could be read.
fn decode(text: &str) -> Result<Incoming, (Option<u64>, ApiError)> {
    let value: Value = serde_json::from_str(text).map_err(|e| {
        (
            None,
            ApiError::invalid(format!("the frame isn't JSON: {e}")),
        )
    })?;
    let Value::Object(mut frame) = value else {
        return Err((None, ApiError::invalid("the frame isn't a JSON object")));
    };
    let kind = match frame.remove("type") {
        Some(Value::String(kind)) => kind,
        _ => {
            return Err((None, ApiError::invalid("the frame has no `type` string")));
        }
    };
    match kind.as_str() {
        "subscribe" => Ok(Incoming::Subscribe {
            board: board_only(frame, "subscribe")?,
        }),
        "reload" => Ok(Incoming::Reload {
            board: board_only(frame, "reload")?,
        }),
        "command" => {
            let id = match frame.remove("id") {
                Some(Value::Number(n)) => n.as_u64(),
                _ => None,
            };
            let Some(id) = id else {
                return Err((
                    None,
                    ApiError::invalid("a command frame needs an `id`: a whole number, 0 or more"),
                ));
            };
            let given = frame.remove("envelope").ok_or_else(|| {
                (
                    Some(id),
                    ApiError::invalid("a command frame needs an `envelope` object"),
                )
            })?;
            if let Some(key) = frame.keys().next() {
                return Err((
                    Some(id),
                    ApiError::invalid(format!(
                        "unknown key {key:?} in a command frame; the command goes in `envelope`"
                    )),
                ));
            }
            let envelope = envelope_from(&given).map_err(|e| (Some(id), e))?;
            Ok(Incoming::Command {
                id,
                envelope: Box::new(envelope),
            })
        }
        other => Err((
            None,
            ApiError::invalid(format!(
                "unknown frame type {other:?}; expected subscribe, command or reload"
            )),
        )),
    }
}

/// The `board` of a frame that has nothing else.
fn board_only(
    mut frame: Map<String, Value>,
    kind: &str,
) -> Result<String, (Option<u64>, ApiError)> {
    let board = match frame.remove("board") {
        Some(Value::String(board)) => board,
        _ => {
            return Err((
                None,
                ApiError::invalid(format!("a {kind} frame needs a `board` string")),
            ));
        }
    };
    if let Some(key) = frame.keys().next() {
        return Err((
            None,
            ApiError::invalid(format!("unknown key {key:?} in a {kind} frame")),
        ));
    }
    Ok(board)
}

/// Reads an envelope from JSON, refusing a key it doesn't know (at any depth, a batch's
/// commands included) so a misspelt `expected_revision` can't silently drop the guard.
pub(crate) fn envelope_from(given: &Value) -> Result<Envelope, ApiError> {
    let envelope: Envelope = serde_json::from_value(given.clone())
        .map_err(|e| ApiError::invalid(format!("the command can't be read: {e}")))?;
    let read = serde_json::to_value(&envelope)
        .map_err(|e| ApiError::internal(format!("the command can't be written: {e}")))?;
    let mut unknown = Vec::new();
    unknown_keys(given, &read, "", &mut unknown);
    if !unknown.is_empty() {
        return Err(ApiError::invalid(format!(
            "unknown keys in the command: {}",
            unknown.join(", ")
        )));
    }
    Ok(envelope)
}

/// The keys of `given` that reading it as a command dropped: those not in `read`, the same
/// value written back. Objects in arrays (a batch's commands) are checked too. A key whose
/// value is null says nothing, so it isn't counted.
fn unknown_keys(given: &Value, read: &Value, at: &str, unknown: &mut Vec<String>) {
    match (given, read) {
        (Value::Object(given), Value::Object(read)) => {
            for (key, value) in given {
                let path = if at.is_empty() {
                    key.clone()
                } else {
                    format!("{at}.{key}")
                };
                match read.get(key) {
                    Some(inner) => unknown_keys(value, inner, &path, unknown),
                    None if value.is_null() => {}
                    None => unknown.push(path),
                }
            }
        }
        (Value::Array(given), Value::Array(read)) => {
            for (i, (value, inner)) in given.iter().zip(read).enumerate() {
                unknown_keys(value, inner, &format!("{at}[{i}]"), unknown);
            }
        }
        _ => {}
    }
}

/// Waits until the server starts to stop.
async fn stopped(shutdown: &mut tokio::sync::watch::Receiver<bool>) {
    // An error means the server is gone, which is stopping too.
    let _ = shutdown.wait_for(|stop| *stop).await;
}

fn error_frame(id: Option<u64>, error: &ApiError) -> Value {
    json!({"type": "error", "id": id, "error": error})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unknown(text: &str) -> Option<String> {
        match decode(text) {
            Ok(_) => None,
            Err((_, e)) => Some(e.message),
        }
    }

    /// A subscriber that misses frames is sent a snapshot of the board as it is now, and
    /// carries on from there.
    #[tokio::test]
    async fn a_client_that_falls_behind_gets_a_snapshot() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb")
            .canonicalize()
            .unwrap();
        let doc = lf_api::Document::open(&path, "pic_programmer.kicad_pcb".into()).unwrap();
        let board = SessionHandle::spawn(doc).unwrap();
        let behind = board.subscribe().await.unwrap().events;
        let moves = crate::session::BROADCAST_CAPACITY as u64 + 10;
        for i in 0..moves {
            let command = lf_api::Command::MoveFootprint {
                id: "U3".into(),
                x: 10.0 + i as f64 / 100.0,
                y: 20.0,
            };
            board
                .execute(Envelope::new(command), Origin::Server)
                .await
                .unwrap();
        }
        let (outgoing, mut queue) = mpsc::channel(OUTGOING_CAPACITY);
        let forwarder = tokio::spawn(forward(board.clone(), behind, outgoing));
        let first: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
        assert_eq!(first["type"], "snapshot");
        assert_eq!(first["revision"], moves);

        board
            .execute(Envelope::new(lf_api::Command::Undo), Origin::Server)
            .await
            .unwrap();
        let next: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
        assert_eq!(next["type"], "change_set");
        assert_eq!(next["revision"], moves + 1);
        forwarder.abort();
    }

    /// Re-subscribing while the old forwarder still holds frames the client hasn't taken:
    /// nothing at or below the new snapshot's revision may follow it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn resubscribing_drops_what_the_old_subscription_held() {
        const BOARD: &str = "pic_programmer.kicad_pcb";
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/pic_programmer");
        let (_stop, shutdown) = tokio::sync::watch::channel(false);
        let state = AppState {
            project: std::sync::Arc::new(crate::project::Project::new(&root).unwrap()),
            guard: std::sync::Arc::new(crate::guard::HostGuard::new(
                "127.0.0.1:1".parse().unwrap(),
            )),
            web_dist: std::sync::Arc::new(root.join("no-dist")),
            shutdown,
            connections: std::sync::Arc::default(),
            mcp: std::sync::Arc::default(),
        };
        let (outgoing, mut queue) = mpsc::channel(OUTGOING_CAPACITY);
        let mut client = Client {
            state: &state,
            origin: Origin::Server,
            outgoing,
            forwarders: HashMap::new(),
        };
        let subscribe = format!(r#"{{"type":"subscribe","board":"{BOARD}"}}"#);
        assert!(client.handle(&subscribe).await);

        // More change sets than the queue holds, short of a lag: the forwarder is left
        // holding the rest, more than the slow reader below takes while the snapshot is made.
        let moves = crate::session::BROADCAST_CAPACITY as u64 - 6;
        for i in 0..moves {
            let command = lf_api::Command::MoveFootprint {
                id: "U3".into(),
                x: 10.0 + i as f64 / 100.0,
                y: 20.0,
            };
            state
                .project
                .execute(Envelope::new(command).on_board(BOARD), Origin::Server)
                .await
                .unwrap();
        }

        let drain = async {
            let mut snapshot = None;
            let mut after = Vec::new();
            while let Ok(Some(frame)) =
                tokio::time::timeout(std::time::Duration::from_millis(500), queue.recv()).await
            {
                // A slow reader, so the old backlog is still there when the snapshot is ready.
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                let frame: Value = serde_json::from_str(&frame).unwrap();
                let revision = frame["revision"].as_u64().unwrap();
                if frame["type"] == "snapshot" && revision == moves {
                    snapshot = Some(revision);
                } else if snapshot.is_some() {
                    after.push(revision);
                }
            }
            (snapshot, after)
        };
        let (handled, (snapshot, after)) = tokio::join!(client.handle(&subscribe), drain);
        assert!(handled);
        assert_eq!(snapshot, Some(moves), "the new snapshot arrived");
        assert!(after.is_empty(), "frames after the snapshot: {after:?}");
        for (_, forwarder) in client.forwarders.drain() {
            forwarder.abort();
        }
    }

    /// A subscription that can't be made leaves the client's old one running.
    #[tokio::test]
    async fn a_failed_subscribe_keeps_the_old_subscription() {
        let board = demo_board();
        let (outgoing, mut queue) = mpsc::channel(OUTGOING_CAPACITY);
        let mut forwarders = HashMap::new();
        assert!(
            hand_over(&mut forwarders, &outgoing, &board, || board.subscribe())
                .await
                .unwrap()
        );
        let snapshot: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
        assert_eq!(snapshot["type"], "snapshot");

        let failed = hand_over(&mut forwarders, &outgoing, &board, || async {
            Err(ApiError::internal("no subscription today"))
        })
        .await;
        assert_eq!(failed.unwrap_err().message, "no subscription today");
        assert!(!forwarders[board.key()].is_finished());

        move_footprint(&board, 1.0).await;
        let next: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
        assert_eq!(next["type"], "change_set");
        assert_eq!(next["revision"], 1);
        forwarders.drain().for_each(|(_, f)| f.abort());
    }

    /// The handover at known revisions: the old forwarder has passed on revisions 1 to 5, the
    /// new snapshot is revision 5, and the next change arrives once, as revision 6.
    #[tokio::test]
    async fn a_handover_sends_the_snapshot_then_each_change_once() {
        let board = demo_board();
        let (outgoing, mut queue) = mpsc::channel(OUTGOING_CAPACITY);
        let mut forwarders = HashMap::new();
        assert!(
            hand_over(&mut forwarders, &outgoing, &board, || board.subscribe())
                .await
                .unwrap()
        );
        queue.recv().await.unwrap();
        for i in 1..=5 {
            move_footprint(&board, f64::from(i)).await;
        }
        for revision in 1..=5 {
            let frame: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
            assert_eq!(frame["revision"], revision);
        }

        assert!(
            hand_over(&mut forwarders, &outgoing, &board, || board.subscribe())
                .await
                .unwrap()
        );
        let snapshot: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
        assert_eq!(
            (snapshot["type"].as_str(), snapshot["revision"].as_u64()),
            (Some("snapshot"), Some(5))
        );
        assert!(
            queue.try_recv().is_err(),
            "nothing follows the snapshot yet"
        );

        move_footprint(&board, 6.0).await;
        let next: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
        assert_eq!(
            (next["type"].as_str(), next["revision"].as_u64()),
            (Some("change_set"), Some(6))
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(queue.try_recv().is_err(), "the change came once");
        assert_eq!(forwarders.len(), 1);
        forwarders.drain().for_each(|(_, f)| f.abort());
    }

    /// A change that lands while the new subscription is being made, and that the old forwarder
    /// passes on before it is stopped: the client gets it, the snapshot, and it again.
    #[tokio::test]
    async fn a_change_during_the_handover_is_not_lost() {
        let board = demo_board();
        let (outgoing, mut queue) = mpsc::channel(OUTGOING_CAPACITY);
        let mut forwarders = HashMap::new();
        assert!(
            hand_over(&mut forwarders, &outgoing, &board, || board.subscribe())
                .await
                .unwrap()
        );
        queue.recv().await.unwrap();
        for i in 1..=5 {
            move_footprint(&board, f64::from(i)).await;
        }
        for _ in 1..=5 {
            queue.recv().await.unwrap();
        }

        let probe = &outgoing;
        assert!(
            hand_over(&mut forwarders, &outgoing, &board, || async {
                let subscription = board.subscribe().await?;
                move_footprint(&board, 6.0).await;
                // Wait for the old forwarder to put revision 6 on the client's queue.
                while probe.capacity() == OUTGOING_CAPACITY {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
                Ok(subscription)
            })
            .await
            .unwrap()
        );
        let mut seen = Vec::new();
        for _ in 0..3 {
            let frame: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
            seen.push((
                frame["type"].as_str().unwrap().to_string(),
                frame["revision"].as_u64().unwrap(),
            ));
        }
        assert_eq!(
            seen,
            [
                ("change_set".to_string(), 6),
                ("snapshot".to_string(), 5),
                ("change_set".to_string(), 6),
            ]
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(queue.try_recv().is_err(), "nothing more follows");
        forwarders.drain().for_each(|(_, f)| f.abort());
    }

    /// A client that lagged and then can't be resynced is told, with an error that answers
    /// no command.
    #[tokio::test]
    async fn a_lag_then_a_failed_subscribe_sends_an_error_frame() {
        let (events, receiver) = broadcast::channel::<Frame>(2);
        for i in 0..5 {
            events.send(Frame::from(format!("{i}"))).unwrap();
        }
        let (outgoing, mut queue) = mpsc::channel(OUTGOING_CAPACITY);
        forward_with("board", receiver, outgoing, || async {
            Err(ApiError::internal("the session has ended"))
        })
        .await;
        let frame: Value = serde_json::from_str(&queue.recv().await.unwrap()).unwrap();
        assert_eq!(frame["type"], "error");
        assert!(frame["id"].is_null());
        assert_eq!(frame["error"]["message"], "the session has ended");
        assert!(queue.recv().await.is_none(), "the forwarder ended");
    }

    fn demo_board() -> SessionHandle {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb")
            .canonicalize()
            .unwrap();
        let doc = lf_api::Document::open(&path, "pic_programmer.kicad_pcb".into()).unwrap();
        SessionHandle::spawn(doc).unwrap()
    }

    async fn move_footprint(board: &SessionHandle, x: f64) {
        let command = lf_api::Command::MoveFootprint {
            id: "U3".into(),
            x,
            y: 20.0,
        };
        board
            .execute(Envelope::new(command), Origin::Server)
            .await
            .unwrap();
    }

    #[test]
    fn known_keys_pass() {
        for ok in [
            r#"{"type":"command","id":1,"envelope":{"command":"list_open"}}"#,
            r#"{"type":"command","id":1,"envelope":{"board":"a.kicad_pcb","expected_revision":3,"command":"move_footprint","note":null,"x":1,"y":2,"id":"U1"}}"#,
            r#"{"type":"command","id":1,"envelope":{"command":"list_footprints","filter":null}}"#,
            r#"{"type":"command","id":1,"envelope":{"command":"save"}}"#,
            r#"{"type":"command","id":1,"envelope":{"expected_revision":2,"command":"batch","commands":[{"command":"rotate_footprint","id":"U1","angle":90}]}}"#,
        ] {
            assert_eq!(unknown(ok), None, "{ok}");
        }
    }

    #[test]
    fn unknown_keys_are_named() {
        let message = unknown(
            r#"{"type":"command","id":1,"envelope":{"expected_revison":3,"command":"undo"}}"#,
        )
        .unwrap();
        assert!(message.contains("expected_revison"), "{message}");
        let message = unknown(
            r#"{"type":"command","id":1,"envelope":{"command":"batch","commands":[{"command":"rotate_footprint","id":"U1","angle":90,"spin":1}]}}"#,
        )
        .unwrap();
        assert!(message.contains("commands[0].spin"), "{message}");
        assert!(unknown(r#"{"type":"subscribe","board":"a","extra":1}"#).is_some());
        assert!(unknown(r#"{"type":"command","id":1,"command":"undo"}"#).is_some());
        assert!(
            unknown(r#"{"type":"command","id":1,"envelope":{"command":"undo"},"board":"a"}"#)
                .is_some()
        );
    }
}
