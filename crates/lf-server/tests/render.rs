// Ported from KiCad: none (tests of Leadframe's picture of a board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `render_png` through the project (as the WebSocket and raw `execute` reach it) and through
//! MCP, on the demo board. Without a graphics adapter, even a software one, each test says so
//! and passes; CI installs a software Vulkan driver so they really run there.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use lf_api::{ApiError, Command, Envelope, ErrorCode};
use lf_commit::Origin;
use lf_server::project::Project;
use lf_server::{Config, Server};
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";
const BOARD: &str = "pic_programmer.kicad_pcb";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-render")
        .join(name);
    if dir.exists() {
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

async fn project(name: &str) -> Project {
    let project = Project::new(&scratch(name).join("project")).unwrap();
    project.open(BOARD).await.unwrap();
    project
}

fn render_command(layers: Option<&[&str]>, px: Option<u32>) -> Envelope {
    Envelope::new(Command::RenderPng {
        center: None,
        width_mm: None,
        layers: layers.map(|l| l.iter().map(|n| n.to_string()).collect()),
        px,
    })
}

/// The result of a render, or `None` (after saying why) when this machine has no adapter.
fn rendered(outcome: Result<Value, ApiError>) -> Option<Value> {
    match outcome {
        Ok(result) => Some(result),
        Err(e) if e.code == ErrorCode::Unsupported && e.message.contains("no graphics adapter") => {
            require_render_or_skip(&e.message);
            None
        }
        Err(e) => panic!("render_png failed: {e}"),
    }
}

/// Fails when `LEADFRAME_REQUIRE_RENDER` is set (as on CI), and otherwise says why the test
/// is skipping.
fn require_render_or_skip(why: &str) {
    let required =
        std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
    assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
    println!("skipping the render test: {why}");
}

struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn decode(png_base64: &str) -> Picture {
    let bytes = STANDARD.decode(png_base64).expect("base64");
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .expect("a PNG");
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buffer).expect("a frame");
    assert_eq!(info.color_type, png::ColorType::Rgb);
    let rgba = buffer[..info.buffer_size()]
        .chunks(3)
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    Picture {
        width: info.width,
        height: info.height,
        rgba,
    }
}

fn distinct_colours(picture: &Picture) -> usize {
    let mut seen = std::collections::HashSet::new();
    for p in picture.rgba.chunks(4) {
        seen.insert([p[0], p[1], p[2]]);
    }
    seen.len()
}

#[tokio::test]
async fn render_png_returns_image() {
    let project = project("render_png_returns_image").await;
    let start = Instant::now();
    let Some(result) = rendered(
        project
            .execute(render_command(None, None), Origin::Server)
            .await,
    ) else {
        return;
    };
    println!(
        "first render, 1024 px: {:.2} s",
        start.elapsed().as_secs_f64()
    );
    for px in [1024, 4096] {
        let start = Instant::now();
        project
            .execute(render_command(None, Some(px)), Origin::Server)
            .await
            .unwrap();
        println!("render, {px} px: {:.2} s", start.elapsed().as_secs_f64());
    }
    let picture = decode(result["png"].as_str().unwrap());
    assert_eq!(picture.width, 1024);
    assert_eq!(result["width"], 1024);
    assert_eq!(result["height"], picture.height);
    assert!(picture.height >= 256 && picture.height <= 1024);
    assert!(
        distinct_colours(&picture) > 8,
        "the picture is one colour or close to it"
    );
    assert!(result["width_mm"].as_f64().unwrap() > 10.0);
    assert!(
        result["layers"]
            .as_array()
            .unwrap()
            .contains(&json!("F.Cu"))
    );
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/render_png_sample.png");
    std::fs::write(
        out,
        STANDARD.decode(result["png"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn px_is_bounded() {
    let project = project("px_is_bounded").await;
    for px in [0, 4097, 100_000] {
        let error = project
            .execute(render_command(None, Some(px)), Origin::Server)
            .await
            .expect_err("refused");
        assert_eq!(error.code, ErrorCode::InvalidArgument, "px {px}: {error}");
    }
    let Some(result) = rendered(
        project
            .execute(render_command(None, Some(200)), Origin::Server)
            .await,
    ) else {
        return;
    };
    assert_eq!(result["width"], 200);
    assert_eq!(decode(result["png"].as_str().unwrap()).width, 200);
}

#[tokio::test]
async fn bad_views_are_refused() {
    let project = project("bad_views_are_refused").await;
    let bad_layer = project
        .execute(
            render_command(Some(&["F.Cu", "Nope.Cu"]), None),
            Origin::Server,
        )
        .await
        .expect_err("refused");
    assert_eq!(bad_layer.code, ErrorCode::InvalidArgument);
    assert!(bad_layer.message.contains("Nope.Cu"), "{bad_layer}");
    for (center, width_mm) in [
        (None, Some(0.0)),
        (None, Some(-3.0)),
        (None, Some(2000.5)),
        (Some((5000.0, 0.0)), None),
        (Some((f64::NAN, 0.0)), None),
    ] {
        let error = project
            .execute(
                Envelope::new(Command::RenderPng {
                    center,
                    width_mm,
                    layers: None,
                    px: None,
                }),
                Origin::Server,
            )
            .await
            .expect_err("refused");
        assert_eq!(error.code, ErrorCode::InvalidArgument, "{error}");
    }
}

#[tokio::test]
async fn a_layer_filter_changes_the_image() {
    let project = project("a_layer_filter_changes_the_image").await;
    let mut pictures = Vec::new();
    for layers in [
        None,
        Some(&["Edge.Cuts"][..]),
        Some(&["F.Cu"][..]),
        Some(&["B.Cu"][..]),
    ] {
        let Some(result) = rendered(
            project
                .execute(render_command(layers, Some(256)), Origin::Server)
                .await,
        ) else {
            return;
        };
        if let Some(l) = layers {
            assert_eq!(result["layers"], json!(l));
        }
        pictures.push(decode(result["png"].as_str().unwrap()));
    }
    for i in 0..pictures.len() {
        for j in i + 1..pictures.len() {
            assert_ne!(
                pictures[i].rgba, pictures[j].rgba,
                "views {i} and {j} match"
            );
        }
    }
    // Only an outline: far fewer colours than the whole board.
    assert!(distinct_colours(&pictures[1]) < distinct_colours(&pictures[0]));
}

#[tokio::test]
async fn zooming_in_follows_the_view() {
    let project = project("zooming_in_follows_the_view").await;
    let Some(whole) = rendered(
        project
            .execute(render_command(None, Some(256)), Origin::Server)
            .await,
    ) else {
        return;
    };
    let center = whole["center"].as_array().unwrap().clone();
    let zoomed = project
        .execute(
            Envelope::new(Command::RenderPng {
                center: Some((center[0].as_f64().unwrap(), center[1].as_f64().unwrap())),
                width_mm: Some(20.0),
                layers: None,
                px: Some(256),
            }),
            Origin::Server,
        )
        .await
        .unwrap();
    assert_eq!(zoomed["width_mm"], 20.0);
    assert_eq!(zoomed["center"], whole["center"]);
    assert_ne!(
        decode(zoomed["png"].as_str().unwrap()).rgba,
        decode(whole["png"].as_str().unwrap()).rgba
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_renders_at_once_do_not_deadlock() {
    let project = project("two_renders_at_once").await;
    let start = Instant::now();
    let both = tokio::time::timeout(Duration::from_secs(120), async {
        tokio::join!(
            project.execute(render_command(None, Some(512)), Origin::Server),
            project.execute(render_command(Some(&["F.Cu"]), Some(512)), Origin::Server),
            project.execute(render_command(None, Some(300)), Origin::Server),
        )
    })
    .await
    .expect("the renders finished");
    for outcome in [both.0, both.1, both.2] {
        if rendered(outcome).is_none() {
            return;
        }
    }
    println!(
        "three renders together: {:.2} s",
        start.elapsed().as_secs_f64()
    );
}

// --- MCP ---

async fn http(addr: SocketAddr, session: Option<&str>, body: &Value) -> (Option<String>, Value) {
    let client: Client<HttpConnector, Full<Bytes>> =
        Client::builder(TokioExecutor::new()).build_http();
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("http://{addr}/mcp"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream");
    if let Some(session) = session {
        request = request.header("mcp-session-id", session);
    }
    let response = client
        .request(
            request
                .body(Full::new(Bytes::from(body.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let session = response
        .headers()
        .get("mcp-session-id")
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        session,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn the_mcp_result_has_an_image_block() {
    let dir = scratch("the_mcp_result_has_an_image_block");
    let server: Server = lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
    })
    .await
    .unwrap();
    let addr = server.local_addr();
    let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "t", "version": "1"}}});
    let (session, _) = http(addr, None, &init).await;
    let session = session.expect("a session id");
    http(
        addr,
        Some(&session),
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await;
    let call = |id: u64, tool: &str, arguments: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}})
    };
    http(
        addr,
        Some(&session),
        &call(1, "open_board", json!({"path": BOARD})),
    )
    .await;
    let (_, reply) = http(
        addr,
        Some(&session),
        &call(2, "render_png", json!({"px": 320})),
    )
    .await;
    let result = &reply["result"];
    if result["isError"] == true {
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("no graphics adapter"), "{text}");
        require_render_or_skip(text);
        server.shutdown().await;
        return;
    }
    let content = result["content"].as_array().unwrap();
    let image = content
        .iter()
        .find(|b| b["type"] == "image")
        .expect("an image block");
    assert_eq!(image["mimeType"], "image/png");
    assert_eq!(decode(image["data"].as_str().unwrap()).width, 320);
    let text = content
        .iter()
        .find(|b| b["type"] == "text")
        .expect("a text block");
    let view: Value = serde_json::from_str(text["text"].as_str().unwrap()).unwrap();
    assert_eq!(view["width"], 320);
    assert!(view.get("png").is_none(), "the picture is sent once");
    server.shutdown().await;
}

#[tokio::test]
async fn render_png_works_over_the_websocket() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let dir = scratch("render_png_works_over_the_websocket");
    let server: Server = lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
    })
    .await
    .unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{}/ws", server.local_addr()))
        .await
        .unwrap();
    ws.send(Message::text(
        json!({"type": "subscribe", "board": BOARD}).to_string(),
    ))
    .await
    .unwrap();
    ws.send(Message::text(
        json!({"type": "command", "id": 7, "envelope": {
        "command": "render_png", "px": 240, "layers": ["Edge.Cuts"]}})
        .to_string(),
    ))
    .await
    .unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let Message::Text(text) = ws.next().await.unwrap().unwrap() else {
                continue;
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            if frame["id"] == 7 {
                return frame;
            }
        }
    })
    .await
    .expect("an answer");
    if reply["type"] == "error" {
        let message = reply["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(message.contains("no graphics adapter"), "{reply}");
        require_render_or_skip(&message);
    } else {
        assert_eq!(reply["type"], "result", "{reply}");
        assert_eq!(decode(reply["result"]["png"].as_str().unwrap()).width, 240);
        assert_eq!(reply["result"]["layers"], json!(["Edge.Cuts"]));
    }
    server.shutdown().await;
}
