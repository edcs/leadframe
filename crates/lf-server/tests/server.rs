// Ported from KiCad: none (tests of Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The server on an ephemeral port, driven over real WebSockets, with the demo project
//! copied into `target/tmp/`.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use lf_server::{Config, Server};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const DEMO: &str = "pic_programmer";
const BOARD: &str = "pic_programmer.kicad_pcb";

/// A WebSocket client, with the frames a helper read past and put back.
struct Client {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    held: VecDeque<Value>,
}

impl Client {
    async fn send(&mut self, message: Message) -> Result<(), WsError> {
        self.ws.send(message).await
    }

    async fn next(&mut self) -> Option<Result<Message, WsError>> {
        self.ws.next().await
    }
}

/// A fresh directory under `target/tmp` holding a copy of the demo board and its project.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-server")
        .join(name);
    if dir.exists() {
        make_writable(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(dir.join("project")).unwrap();
    let demo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos")
        .join(DEMO);
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("{DEMO}.{ext}");
        std::fs::copy(demo.join(&file), dir.join("project").join(&file)).unwrap();
    }
    dir
}

#[cfg(unix)]
fn make_writable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(dir.join("project"), std::fs::Permissions::from_mode(0o755));
}

#[cfg(not(unix))]
fn make_writable(_dir: &Path) {}

async fn start(dir: &Path) -> Server {
    lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
        preload_libraries: false,
    })
    .await
    .unwrap()
}

async fn connect(addr: SocketAddr) -> Client {
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .unwrap();
    Client {
        ws,
        held: VecDeque::new(),
    }
}

/// Connects with these headers set, and gives the HTTP status of a refusal.
async fn connect_with(addr: SocketAddr, headers: &[(&str, &str)]) -> Result<Client, u16> {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    for (name, value) in headers {
        request.headers_mut().insert(
            HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_str(value).unwrap(),
        );
    }
    match tokio_tungstenite::connect_async(request).await {
        Ok((ws, _)) => Ok(Client {
            ws,
            held: VecDeque::new(),
        }),
        Err(WsError::Http(response)) => Err(response.status().as_u16()),
        Err(e) => panic!("connect failed: {e}"),
    }
}

async fn send(ws: &mut Client, frame: Value) {
    ws.send(Message::text(frame.to_string())).await.unwrap();
}

/// The next frame, within two seconds.
async fn next(ws: &mut Client) -> Value {
    next_within(ws, Duration::from_secs(2)).await
}

async fn next_within(ws: &mut Client, limit: Duration) -> Value {
    if let Some(frame) = ws.held.pop_front() {
        return frame;
    }
    let deadline = Instant::now() + limit;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let message = timeout(left, ws.next())
            .await
            .expect("no frame in time")
            .expect("connection closed")
            .unwrap();
        match message {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Ping(_) | Message::Pong(_) => continue,
            other => panic!("unexpected message {other:?}"),
        }
    }
}

/// Frames until one of type `kind`, which it gives; the others are returned too.
async fn until(ws: &mut Client, kind: &str) -> (Value, Vec<Value>) {
    let mut skipped = Vec::new();
    loop {
        let frame = next(ws).await;
        if frame["type"] == kind {
            return (frame, skipped);
        }
        skipped.push(frame);
    }
}

/// The reply to the command with this `id`, skipping broadcasts.
/// Broadcasts read past on the way are kept for the next read.
async fn reply(ws: &mut Client, id: u64) -> Value {
    let mut passed = Vec::new();
    loop {
        let frame = next(ws).await;
        if (frame["type"] == "result" || frame["type"] == "error") && frame["id"] == id {
            for frame in passed.into_iter().rev() {
                ws.held.push_front(frame);
            }
            return frame;
        }
        passed.push(frame);
    }
}

async fn subscribe(ws: &mut Client, board: &str) -> Value {
    send(ws, json!({"type": "subscribe", "board": board})).await;
    let (snapshot, _) = until(ws, "snapshot").await;
    snapshot
}

async fn command(ws: &mut Client, id: u64, envelope: Value) -> Value {
    send(
        ws,
        json!({"type": "command", "id": id, "envelope": envelope}),
    )
    .await;
    reply(ws, id).await
}

fn move_u3(x: f64) -> Value {
    json!({"board": BOARD, "command": "move_footprint", "id": "U3", "x": x, "y": 20.0})
}

/// Writes `text` over the board the way editors do: a temp file renamed over it.
fn rewrite_by_rename(path: &Path, text: &str) {
    let tmp = path.with_extension("kicad_pcb.editor-tmp");
    std::fs::write(&tmp, text).unwrap();
    std::fs::rename(&tmp, path).unwrap();
}

fn edited_on_disk(path: &Path) -> String {
    let mut text = std::fs::read_to_string(path).unwrap();
    text.push_str("\n\n");
    text
}

#[tokio::test]
async fn two_clients_see_change_set() {
    let dir = scratch("two_clients_see_change_set");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    let mut b = connect(server.local_addr()).await;
    let snap_a = subscribe(&mut a, BOARD).await;
    let snap_b = subscribe(&mut b, BOARD).await;
    assert_eq!(snap_a["revision"], 0);
    assert_eq!(snap_a["board"], BOARD);
    assert!(snap_a["text"].as_str().unwrap().starts_with("(kicad_pcb"));
    assert!(snap_a["text_variables"].is_object());
    assert_eq!(snap_a, snap_b);

    let result = command(&mut a, 1, move_u3(10.0)).await;
    assert_eq!(result["type"], "result", "{result}");
    assert_eq!(result["result"]["revision"], 1);

    let (seen_a, _) = until(&mut a, "change_set").await;
    let (seen_b, _) = until(&mut b, "change_set").await;
    assert_eq!(seen_a, seen_b);
    assert_eq!(seen_a["board"], BOARD);
    assert_eq!(seen_a["revision"], 1);
    assert_eq!(seen_a["origin"]["kind"], "browser");
    assert!(!seen_a["items"].as_array().unwrap().is_empty());
    server.shutdown().await;
}

#[tokio::test]
async fn external_edit_reloads_when_clean() {
    let dir = scratch("external_edit_reloads_when_clean");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    let mut b = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;
    subscribe(&mut b, BOARD).await;

    let path = dir.join("project").join(BOARD);
    let text = edited_on_disk(&path);
    rewrite_by_rename(&path, &text);

    for ws in [&mut a, &mut b] {
        let (reloaded, before) = until(ws, "board_reloaded").await;
        assert_eq!(reloaded["board"], BOARD);
        assert_eq!(reloaded["revision"], 1, "a reload is a new revision");
        let snapshot = before
            .iter()
            .find(|f| f["type"] == "snapshot")
            .expect("a snapshot comes before board_reloaded");
        assert_eq!(snapshot["revision"], 1);
    }

    // An edit written in place, not by rename, is seen as well, and revisions go on rising.
    let text = edited_on_disk(&path);
    std::fs::write(&path, &text).unwrap();
    let (reloaded, _) = until(&mut a, "board_reloaded").await;
    assert_eq!(reloaded["revision"], 2);

    // Commands carry on from the reloaded revision.
    let result = command(&mut a, 7, move_u3(10.0)).await;
    assert_eq!(result["result"]["revision"], 3, "{result}");
    server.shutdown().await;
}

/// The demo's project with a class `Power` added, as another program would write it.
fn project_with_power_class(path: &Path) -> String {
    let mut project: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    project["net_settings"]["classes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Power", "priority": 0, "track_width": 0.5}));
    serde_json::to_string_pretty(&project).unwrap()
}

#[tokio::test]
async fn external_project_edit_reloads_when_clean() {
    let dir = scratch("external_project_edit_reloads_when_clean");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    let first = subscribe(&mut a, BOARD).await;
    let classes = |snapshot: &Value| -> Vec<String> {
        snapshot["net_settings"]["classes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(!classes(&first).contains(&"Power".to_string()));

    let path = dir.join("project").join(format!("{DEMO}.kicad_pro"));
    let text = project_with_power_class(&path);
    let tmp = path.with_extension("kicad_pro.editor-tmp");
    std::fs::write(&tmp, text).unwrap();
    std::fs::rename(&tmp, &path).unwrap();

    let (reloaded, before) = until(&mut a, "board_reloaded").await;
    assert_eq!(reloaded["revision"], 1, "a reload is a new revision");
    let snapshot = before
        .iter()
        .find(|f| f["type"] == "snapshot")
        .expect("a snapshot comes before board_reloaded");
    assert!(
        classes(snapshot).contains(&"Power".to_string()),
        "{snapshot}"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn external_project_edit_conflicts_when_dirty() {
    let dir = scratch("external_project_edit_conflicts_when_dirty");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;
    let moved = command(&mut a, 1, move_u3(10.0)).await;
    assert_eq!(moved["result"]["revision"], 1);

    let path = dir.join("project").join(format!("{DEMO}.kicad_pro"));
    std::fs::write(&path, project_with_power_class(&path)).unwrap();

    let (conflict, before) = until(&mut a, "conflict").await;
    assert_eq!(conflict["board"], BOARD);
    assert_eq!(conflict["file"], format!("{DEMO}.kicad_pro"));
    assert!(before.iter().all(|f| f["type"] != "board_reloaded"));
    // A client that subscribes now hears of it too.
    let mut b = connect(server.local_addr()).await;
    let snapshot = subscribe(&mut b, BOARD).await;
    assert_eq!(snapshot["revision"], 1, "the edits are kept");
    let (conflict, _) = until(&mut b, "conflict").await;
    assert_eq!(conflict["file"], format!("{DEMO}.kicad_pro"));
    server.shutdown().await;
}

#[tokio::test]
async fn board_reloaded_carries_the_warnings_of_the_new_file() {
    let dir = scratch("board_reloaded_carries_the_warnings");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;

    // A track on a silkscreen layer is left out by the reader.
    let path = dir.join("project").join(BOARD);
    let mut text = std::fs::read_to_string(&path).unwrap();
    let end = text.rfind(')').unwrap();
    text.insert_str(
        end,
        "(segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n",
    );
    rewrite_by_rename(&path, &text);

    let (reloaded, _) = until(&mut a, "board_reloaded").await;
    assert_eq!(reloaded["lossless_save"], true, "{reloaded}");
    assert_eq!(
        reloaded["warnings"],
        json!([{"kind": "track_on_non_copper_layer", "count": 1}]),
        "{reloaded}"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn own_save_does_not_reload() {
    let dir = scratch("own_save_does_not_reload");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;
    command(&mut a, 1, move_u3(10.0)).await;
    let saved = command(&mut a, 2, json!({"board": BOARD, "command": "save"})).await;
    assert_eq!(saved["type"], "result", "{saved}");

    // Nothing but the change set arrives: no reload, no conflict.
    let deadline = Instant::now() + Duration::from_millis(1500);
    while let Ok(Some(Ok(Message::Text(text)))) =
        timeout(deadline.saturating_duration_since(Instant::now()), a.next()).await
    {
        let frame: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(frame["type"], "change_set", "{frame}");
    }
    let next = command(&mut a, 3, move_u3(11.0)).await;
    assert_eq!(next["result"]["revision"], 2, "{next}");
    server.shutdown().await;
}

#[tokio::test]
async fn external_edit_conflicts_when_dirty() {
    let dir = scratch("external_edit_conflicts_when_dirty");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    let mut b = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;
    subscribe(&mut b, BOARD).await;
    let moved = command(&mut a, 1, move_u3(10.0)).await;
    assert_eq!(moved["result"]["revision"], 1);

    let path = dir.join("project").join(BOARD);
    let theirs = edited_on_disk(&path);
    rewrite_by_rename(&path, &theirs);

    for ws in [&mut a, &mut b] {
        let (conflict, before) = until(ws, "conflict").await;
        assert_eq!(conflict["board"], BOARD);
        assert_eq!(conflict["file"], BOARD);
        assert!(before.iter().all(|f| f["type"] != "board_reloaded"));
    }
    // A client that subscribes now hears of the conflict too.
    let mut c = connect(server.local_addr()).await;
    let snapshot = subscribe(&mut c, BOARD).await;
    assert_eq!(snapshot["revision"], 1, "the edits are kept");
    until(&mut c, "conflict").await;

    let refused = command(&mut a, 2, json!({"board": BOARD, "command": "save"})).await;
    assert_eq!(refused["type"], "error");
    assert_eq!(refused["error"]["code"], "save_conflict");
    assert_eq!(refused["error"]["file"], BOARD);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);

    let forced = command(
        &mut a,
        3,
        json!({"board": BOARD, "command": "save", "force": true}),
    )
    .await;
    assert_eq!(forced["type"], "result", "{forced}");
    assert_ne!(std::fs::read_to_string(&path).unwrap(), theirs);
    server.shutdown().await;
}

#[tokio::test]
async fn reload_discards_edits_after_a_conflict() {
    let dir = scratch("reload_discards_edits_after_a_conflict");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;
    command(&mut a, 1, move_u3(10.0)).await;
    let path = dir.join("project").join(BOARD);
    rewrite_by_rename(&path, &edited_on_disk(&path));
    until(&mut a, "conflict").await;

    send(&mut a, json!({"type": "reload", "board": BOARD})).await;
    let (reloaded, before) = until(&mut a, "board_reloaded").await;
    assert_eq!(reloaded["revision"], 2);
    assert!(before.iter().any(|f| f["type"] == "snapshot"));
    let saved = command(&mut a, 2, json!({"board": BOARD, "command": "save"})).await;
    assert_eq!(
        saved["type"], "result",
        "no conflict after a reload: {saved}"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn unreadable_file_is_retried_not_fatal() {
    let dir = scratch("unreadable_file_is_retried_not_fatal");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;
    let path = dir.join("project").join(BOARD);
    let good = edited_on_disk(&path);

    // Half a file: no reload, and the session carries on.
    std::fs::write(&path, &good[..good.len() / 2]).unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let alive = command(&mut a, 1, json!({"board": BOARD, "command": "list_open"})).await;
    assert_eq!(alive["type"], "result", "{alive}");
    assert_eq!(alive["result"]["boards"][0]["revision"], 0);

    // The rest arrives: now it reloads.
    std::fs::write(&path, &good).unwrap();
    let (reloaded, _) = until(&mut a, "board_reloaded").await;
    assert_eq!(reloaded["revision"], 1);
    server.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn failed_save_keeps_the_file_and_the_session() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("failed_save_keeps_the_file_and_the_session");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;
    let path = dir.join("project").join(BOARD);
    let original = std::fs::read(&path).unwrap();
    command(&mut a, 1, move_u3(10.0)).await;

    let project = dir.join("project");
    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o555)).unwrap();
    let failed = command(&mut a, 2, json!({"board": BOARD, "command": "save"})).await;
    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(failed["type"], "error", "{failed}");
    assert_eq!(failed["error"]["code"], "io");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        original,
        "the file is untouched"
    );

    let open = command(&mut a, 3, json!({"command": "list_open"})).await;
    assert_eq!(open["result"]["boards"][0]["dirty"], true, "{open}");
    let moved = command(&mut a, 4, move_u3(12.0)).await;
    assert_eq!(moved["result"]["revision"], 2, "{moved}");
    let saved = command(&mut a, 5, json!({"board": BOARD, "command": "save"})).await;
    assert_eq!(saved["type"], "result", "{saved}");
    server.shutdown().await;
}

#[tokio::test]
async fn foreign_origin_refused() {
    let dir = scratch("foreign_origin_refused");
    let server = start(&dir).await;
    let addr = server.local_addr();
    let port = addr.port();
    assert_eq!(
        connect_with(addr, &[("Origin", "http://evil.example")])
            .await
            .err(),
        Some(403)
    );
    assert_eq!(
        connect_with(addr, &[("Origin", "null")]).await.err(),
        Some(403)
    );
    // The server's own origin, and no origin at all (a non-browser client), are let in.
    let own = format!("http://127.0.0.1:{port}");
    assert!(connect_with(addr, &[("Origin", &own)]).await.is_ok());
    let localhost = format!("localhost:{port}");
    let own = format!("http://localhost:{port}");
    assert!(
        connect_with(addr, &[("Host", &localhost), ("Origin", &own)])
            .await
            .is_ok()
    );
    assert!(connect_with(addr, &[]).await.is_ok());
    server.shutdown().await;
}

#[tokio::test]
async fn foreign_host_refused() {
    let dir = scratch("foreign_host_refused");
    let server = start(&dir).await;
    let addr = server.local_addr();
    let port = addr.port();
    // A name that resolves to this machine through someone else's DNS: rebinding.
    let rebound = format!("evil.example:{port}");
    assert_eq!(
        connect_with(addr, &[("Host", &rebound)]).await.err(),
        Some(403)
    );
    let wrong_port = format!("127.0.0.1:{}", port.wrapping_add(1));
    assert_eq!(
        connect_with(addr, &[("Host", &wrong_port)]).await.err(),
        Some(403)
    );
    let v6 = format!("[::1]:{port}");
    assert!(connect_with(addr, &[("Host", &v6)]).await.is_ok());

    // Pages are refused to a foreign host too.
    let page = http_get(addr, "/", &rebound).await;
    assert!(page.starts_with("HTTP/1.1 403"), "{page}");
    server.shutdown().await;
}

#[tokio::test]
async fn allowed_proxy_host_is_answered() {
    let dir = scratch("allowed_proxy_host_is_answered");
    let refused = start(&dir).await;
    let page = http_get(refused.local_addr(), "/", "leadframe.test").await;
    assert!(page.starts_with("HTTP/1.1 403"), "{page}");
    refused.shutdown().await;

    let server = lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: vec!["leadframe.test".to_string()],
        preload_libraries: false,
    })
    .await
    .unwrap();
    let addr = server.local_addr();
    // A proxy on 443 sends the name without the server's port.
    let page = http_get(addr, "/boards.json", "leadframe.test").await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(
        connect_with(
            addr,
            &[
                ("Host", "leadframe.test"),
                ("Origin", "https://leadframe.test")
            ]
        )
        .await
        .is_ok()
    );
    assert_eq!(
        connect_with(
            addr,
            &[
                ("Host", "leadframe.test"),
                ("Origin", "https://evil.example")
            ]
        )
        .await
        .err(),
        Some(403)
    );
    let page = http_get(addr, "/", "evil.test").await;
    assert!(page.starts_with("HTTP/1.1 403"), "{page}");
    server.shutdown().await;
}

/// A bare HTTP/1.1 GET, giving the whole response.
async fn http_get(addr: SocketAddr, path: &str, host: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    timeout(Duration::from_secs(2), stream.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    response
}

#[tokio::test]
async fn web_app_or_placeholder_is_served() {
    let dir = scratch("web_app_or_placeholder_is_served");
    let server = start(&dir).await;
    let host = server.local_addr().to_string();
    let page = http_get(server.local_addr(), "/", &host).await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(
        page.contains("pnpm"),
        "the placeholder says how to build: {page}"
    );

    std::fs::create_dir_all(dir.join("dist/assets")).unwrap();
    std::fs::write(dir.join("dist/index.html"), "<p>the app</p>").unwrap();
    std::fs::write(dir.join("dist/assets/app.js"), "let app;").unwrap();
    let page = http_get(server.local_addr(), "/", &host).await;
    assert!(page.contains("<p>the app</p>"), "{page}");
    let asset = http_get(server.local_addr(), "/assets/app.js", &host).await;
    assert!(asset.contains("let app;"), "{asset}");
    server.shutdown().await;
}

#[tokio::test]
async fn boards_json_lists_the_boards_in_the_project() {
    let dir = scratch("boards_json_lists_the_boards_in_the_project");
    std::fs::create_dir_all(dir.join("project/sub")).unwrap();
    std::fs::copy(
        dir.join("project").join(BOARD),
        dir.join("project/sub/other.kicad_pcb"),
    )
    .unwrap();
    std::fs::copy(
        dir.join("project").join(BOARD),
        dir.join("project/_autosave-pic_programmer.kicad_pcb"),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("project/old-backups")).unwrap();
    std::fs::copy(
        dir.join("project").join(BOARD),
        dir.join("project/old-backups/old.kicad_pcb"),
    )
    .unwrap();
    let server = start(&dir).await;
    let host = server.local_addr().to_string();
    let response = http_get(server.local_addr(), "/boards.json", &host).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let body: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(
        body,
        json!({"boards": ["pic_programmer.kicad_pcb", "sub/other.kicad_pcb"]})
    );
    server.shutdown().await;
}

#[tokio::test]
async fn unknown_envelope_keys_are_refused() {
    let dir = scratch("unknown_envelope_keys_are_refused");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;

    let mut misspelt = move_u3(10.0);
    misspelt["expected_revison"] = json!(5);
    let refused = command(&mut a, 1, misspelt).await;
    assert_eq!(refused["type"], "error");
    assert_eq!(refused["error"]["code"], "invalid_argument");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("expected_revison"),
        "{refused}"
    );

    let nested = json!({"board": BOARD, "command": "batch",
        "commands": [{"command": "move_footprint", "id": "U3", "x": 1.0, "y": 2.0, "z": 3.0}]});
    let refused = command(&mut a, 2, nested).await;
    assert_eq!(refused["error"]["code"], "invalid_argument", "{refused}");

    // Spelt right, the guard works.
    let mut guarded = move_u3(10.0);
    guarded["expected_revision"] = json!(5);
    let refused = command(&mut a, 3, guarded).await;
    assert_eq!(refused["error"]["code"], "revision_mismatch");

    // Nothing was applied.
    let open = command(&mut a, 4, json!({"command": "list_open"})).await;
    assert_eq!(open["result"]["boards"][0]["revision"], 0);
    server.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_board_path_finds_the_open_board() {
    let dir = scratch("symlinked_board_path_finds_the_open_board");
    let link = dir.join("link");
    std::os::unix::fs::symlink(dir.join("project"), &link).unwrap();
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;

    let through_link = link.join(BOARD).display().to_string();
    let mut envelope = move_u3(10.0);
    envelope["board"] = json!(through_link);
    let moved = command(&mut a, 1, envelope).await;
    assert_eq!(moved["result"]["revision"], 1, "{moved}");
    let (change, _) = until(&mut a, "change_set").await;
    assert_eq!(change["board"], BOARD);

    let snapshot = subscribe(&mut a, &through_link).await;
    assert_eq!(snapshot["board"], BOARD);
    assert_eq!(snapshot["revision"], 1);
    server.shutdown().await;
}

#[tokio::test]
async fn bad_frames_get_errors_not_disconnects() {
    let dir = scratch("bad_frames_get_errors_not_disconnects");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;

    for bad in [
        "not json",
        "[]",
        r#"{"type":"nonsense"}"#,
        r#"{"type":"command"}"#,
        r#"{"type":"command","id":-1,"envelope":{"command":"list_open"}}"#,
        r#"{"type":"command","id":9,"envelope":{"command":"teleport"}}"#,
        r#"{"type":"command","id":9,"command":"list_open"}"#,
        r#"{"type":"subscribe"}"#,
        r#"{"type":"subscribe","board":"../escape.kicad_pcb"}"#,
        r#"{"type":"subscribe","board":"missing.kicad_pcb"}"#,
    ] {
        a.send(Message::text(bad)).await.unwrap();
        let frame = next(&mut a).await;
        assert_eq!(frame["type"], "error", "{bad}: {frame}");
        assert!(frame["error"]["code"].is_string(), "{bad}: {frame}");
    }
    let frame = command(&mut a, 9, json!({"command": "list_open"})).await;
    assert_eq!(frame["type"], "result");
    server.shutdown().await;
}

#[tokio::test]
async fn shutdown_closes_clients() {
    let dir = scratch("shutdown_closes_clients");
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    subscribe(&mut a, BOARD).await;
    timeout(Duration::from_secs(5), server.shutdown())
        .await
        .expect("shutdown finishes with a client connected");
    let end = timeout(Duration::from_secs(2), async {
        loop {
            match a.next().await {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await;
    assert!(end.is_ok(), "the client is told the server went away");
}

/// Sends raw request bytes and gives the response up to the end of its headers.
async fn http_raw(addr: SocketAddr, request: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let mut buf = [0u8; 1024];
    while !response.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = timeout(Duration::from_secs(2), stream.read(&mut buf))
            .await
            .unwrap()
            .unwrap();
        if n == 0 {
            break;
        }
        response.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&response).into_owned()
}

#[tokio::test]
async fn missing_host_refused() {
    let dir = scratch("missing_host_refused");
    let server = start(&dir).await;
    for request in [
        "GET / HTTP/1.0\r\n\r\n",
        "GET / HTTP/1.1\r\nConnection: close\r\n\r\n",
        "GET /ws HTTP/1.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
    ] {
        let response = http_raw(server.local_addr(), request).await;
        assert!(response.contains(" 403 "), "{request:?}: {response}");
    }
    server.shutdown().await;
}

/// `subscribe` and `open_board` refuse a board outside the project, by `..`, by an absolute
/// path or through a link, alike whether or not the file exists.
#[tokio::test]
async fn boards_outside_the_project_refused() {
    let dir = scratch("boards_outside_the_project_refused");
    let outside = dir.join("elsewhere");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::copy(dir.join("project").join(BOARD), outside.join(BOARD)).unwrap();
    let mut paths = vec![
        format!("../elsewhere/{BOARD}"),
        "../elsewhere/missing.kicad_pcb".to_string(),
        outside
            .canonicalize()
            .unwrap()
            .join(BOARD)
            .display()
            .to_string(),
        outside
            .canonicalize()
            .unwrap()
            .join("missing.kicad_pcb")
            .display()
            .to_string(),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, dir.join("project/out")).unwrap();
        std::os::unix::fs::symlink(outside.join(BOARD), dir.join("project/linked.kicad_pcb"))
            .unwrap();
        paths.push(format!("out/{BOARD}"));
        paths.push("out/missing.kicad_pcb".to_string());
        paths.push("linked.kicad_pcb".to_string());
    }
    let server = start(&dir).await;
    let mut a = connect(server.local_addr()).await;
    for (n, path) in paths.iter().enumerate() {
        send(&mut a, json!({"type": "subscribe", "board": path})).await;
        let frame = next(&mut a).await;
        assert_eq!(frame["type"], "error", "{path}: {frame}");
        assert_eq!(
            frame["error"]["code"], "invalid_argument",
            "{path}: {frame}"
        );
        let message = frame["error"]["message"].as_str().unwrap();
        assert!(message.contains("is outside"), "{path}: {message}");

        let opened = command(
            &mut a,
            n as u64,
            json!({"command": "open_board", "path": path}),
        )
        .await;
        assert_eq!(
            opened["error"]["code"], "invalid_argument",
            "{path}: {opened}"
        );
        assert_eq!(opened["error"]["message"], message);
    }
    let open = command(&mut a, 99, json!({"command": "list_open"})).await;
    assert_eq!(open["result"]["boards"], json!([]));
    server.shutdown().await;
}

/// A message over a megabyte closes the connection instead of being read into memory.
#[tokio::test]
async fn an_oversized_message_closes_the_connection() {
    let dir = scratch("an_oversized_message_closes_the_connection");
    let server = start(&dir).await;
    let mut ws = connect(server.local_addr()).await;
    let huge = format!(
        "{{\"type\":\"subscribe\",\"board\":\"{}\"}}",
        "a".repeat(2 << 20)
    );
    let _ = ws.ws.send(Message::text(huge)).await;
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.ws.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return true,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await
    .unwrap_or(false);
    assert!(closed, "the connection stayed open");
    server.shutdown().await;
}

#[tokio::test]
async fn snapshot_carries_net_settings() {
    let dir = scratch("snapshot_carries_net_settings");
    let server = start(&dir).await;
    let mut client = connect(server.local_addr()).await;
    let snapshot = subscribe(&mut client, BOARD).await;
    let settings = &snapshot["net_settings"];
    assert!(settings.is_object(), "{snapshot}");
    let names: Vec<&str> = settings["classes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Default", "POWER"]);
    assert_eq!(
        settings["netclass_patterns"],
        json!([
            {"netclass": "POWER", "pattern": "GND"},
            {"netclass": "POWER", "pattern": "VCC"},
        ])
    );
    assert!(settings["netclass_assignments"].is_object());
}

#[tokio::test]
async fn the_snapshot_lists_the_nets() {
    let dir = scratch("the_snapshot_lists_the_nets");
    let server = start(&dir).await;
    let mut client = connect(server.local_addr()).await;
    let snapshot = subscribe(&mut client, BOARD).await;
    let nets: Vec<&str> = snapshot["nets"]
        .as_array()
        .unwrap_or_else(|| panic!("no nets: {}", snapshot["type"]))
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    // The nets in the order the server's board numbers them.
    let file = std::fs::read_to_string(dir.join("project").join(BOARD)).unwrap();
    let board = lf_pcb_io::read_board(&file).unwrap();
    let expected: Vec<&str> = board.nets.iter().map(|n| n.name.as_str()).collect();
    assert!(!nets.is_empty());
    assert_eq!(nets, expected);
    server.shutdown().await;
}
