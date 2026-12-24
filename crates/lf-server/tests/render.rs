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
        focus: None,
        highlight: None,
        active_layer: None,
        high_contrast: None,
        from_back: None,
        zone_display: None,
        net_names: None,
        overlay: None,
        ratsnest: None,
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
                    focus: None,
                    highlight: None,
                    active_layer: None,
                    high_contrast: None,
                    from_back: None,
                    zone_display: None,
                    net_names: None,
                    overlay: None,
                    ratsnest: None,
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
                focus: None,
                highlight: None,
                active_layer: None,
                high_contrast: None,
                from_back: None,
                zone_display: None,
                net_names: None,
                overlay: None,
                ratsnest: None,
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
        preload_libraries: false,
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
        preload_libraries: false,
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

// --- focus, highlight, view options and overlays ---

/// A `render_png` envelope read from JSON, as a client sends it.
fn envelope(value: Value) -> Envelope {
    serde_json::from_value(value).expect("an envelope")
}

async fn run(project: &Project, value: Value) -> Result<Value, ApiError> {
    project.execute(envelope(value), Origin::Server).await
}

/// How far apart two pictures of one size are: the sum of their channel differences.
fn difference(a: &Picture, b: &Picture) -> u64 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    a.rgba
        .iter()
        .zip(&b.rgba)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum()
}

/// The picture turned left to right.
fn mirrored(p: &Picture) -> Picture {
    let mut rgba = Vec::with_capacity(p.rgba.len());
    for row in p.rgba.chunks(4 * p.width as usize) {
        for px in row.chunks(4).rev() {
            rgba.extend_from_slice(px);
        }
    }
    Picture {
        width: p.width,
        height: p.height,
        rgba,
    }
}

fn pixel(p: &Picture, x: i64, y: i64) -> Option<[u8; 3]> {
    if x < 0 || y < 0 || x >= i64::from(p.width) || y >= i64::from(p.height) {
        return None;
    }
    let i = 4 * (y as usize * p.width as usize + x as usize);
    Some([p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]])
}

#[tokio::test]
async fn focus_fits_items() {
    let project = project("focus_fits_items").await;
    let Some(whole) = rendered(run(&project, json!({"command": "render_png", "px": 256})).await)
    else {
        return;
    };
    let u1 = run(&project, json!({"command": "get_item", "id": "U1"}))
        .await
        .unwrap();
    let bbox = &u1["footprint"]["bbox_mm"];
    let (x0, y0, x1, y1) = (
        bbox["x_min"].as_f64().unwrap(),
        bbox["y_min"].as_f64().unwrap(),
        bbox["x_max"].as_f64().unwrap(),
        bbox["y_max"].as_f64().unwrap(),
    );
    let focused = run(
        &project,
        json!({"command": "render_png", "px": 256, "focus": ["U1"]}),
    )
    .await
    .unwrap();
    let width = focused["width_mm"].as_f64().unwrap();
    let height = focused["height_mm"].as_f64().unwrap();
    assert!(
        width < whole["width_mm"].as_f64().unwrap() / 3.0,
        "zoomed in on U1: {focused}"
    );
    assert!(width >= x1 - x0 && height >= y1 - y0, "U1 fits: {focused}");
    let [cx, cy] = [0, 1].map(|i| focused["center"][i].as_f64().unwrap());
    assert!(
        cx > x0 && cx < x1 && cy > y0 && cy < y1,
        "centred on U1: {focused}"
    );

    // A footprint and a pad: the view covers both.
    let pad = u1["footprint"]["pads"][0]["id"].as_str().unwrap();
    let both = run(
        &project,
        json!({"command": "render_png", "px": 256, "focus": ["U1", "U2"]}),
    )
    .await
    .unwrap();
    assert!(both["width_mm"].as_f64().unwrap() > width);
    let one_pad = run(
        &project,
        json!({"command": "render_png", "px": 256, "focus": [pad]}),
    )
    .await
    .unwrap();
    assert!(one_pad["width_mm"].as_f64().unwrap() < width);

    // `width_mm` given with `focus` wins; `center` stays on the focus.
    let wide = run(
        &project,
        json!({"command": "render_png", "px": 256, "focus": ["U1"], "width_mm": 40}),
    )
    .await
    .unwrap();
    assert_eq!(wide["width_mm"], 40.0);
    assert_eq!(wide["center"], focused["center"]);

    for (id, code) in [
        ("NOPE99", ErrorCode::NotFound),
        ("00000000-0000-0000-0000-000000000001", ErrorCode::NotFound),
    ] {
        let error = run(
            &project,
            json!({"command": "render_png", "px": 64, "focus": [id]}),
        )
        .await
        .expect_err("refused");
        assert_eq!(error.code, code, "{error}");
    }
    let empty = run(
        &project,
        json!({"command": "render_png", "px": 64, "focus": []}),
    )
    .await
    .expect_err("refused");
    assert_eq!(empty.code, ErrorCode::InvalidArgument, "{empty}");
}

#[tokio::test]
async fn highlight_net_render() {
    let project = project("highlight_net_render").await;
    let Some(plain) = rendered(run(&project, json!({"command": "render_png", "px": 256})).await)
    else {
        return;
    };
    let plain = decode(plain["png"].as_str().unwrap());
    let gnd = run(
        &project,
        json!({"command": "render_png", "px": 256, "highlight": {"net": "GND"}}),
    )
    .await
    .unwrap();
    let gnd = decode(gnd["png"].as_str().unwrap());
    let ids = run(
        &project,
        json!({"command": "render_png", "px": 256, "highlight": {"ids": ["U1"]}}),
    )
    .await
    .unwrap();
    let ids = decode(ids["png"].as_str().unwrap());
    assert!(plain.rgba != gnd.rgba, "the net highlight shows");
    assert!(plain.rgba != ids.rgba, "the item highlight shows");
    assert!(gnd.rgba != ids.rgba, "the pictures differ");
    // Everything off the net is darkened: the picture gets darker overall.
    let sum = |p: &Picture| p.rgba.iter().map(|v| u64::from(*v)).sum::<u64>();
    assert!(sum(&gnd) < sum(&plain));

    let unknown = run(
        &project,
        json!({"command": "render_png", "px": 64, "highlight": {"net": "NO_SUCH_NET"}}),
    )
    .await
    .expect_err("refused");
    assert_eq!(unknown.code, ErrorCode::InvalidArgument, "{unknown}");
    assert!(unknown.message.contains("NO_SUCH_NET"), "{unknown}");
    let missing = run(
        &project,
        json!({"command": "render_png", "px": 64, "highlight": {"ids": ["NOPE99"]}}),
    )
    .await
    .expect_err("refused");
    assert_eq!(missing.code, ErrorCode::NotFound, "{missing}");
}

#[tokio::test]
async fn view_options_change_the_picture() {
    let project = project("view_options_change_the_picture").await;
    let Some(plain) = rendered(run(&project, json!({"command": "render_png", "px": 256})).await)
    else {
        return;
    };
    let plain = decode(plain["png"].as_str().unwrap());
    for options in [
        json!({"high_contrast": true, "active_layer": "B.Cu"}),
        json!({"high_contrast": "hidden", "active_layer": "B.Cu"}),
        json!({"zone_display": "hidden"}),
        json!({"zone_display": "outline"}),
    ] {
        let mut command = json!({"command": "render_png", "px": 256});
        command
            .as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        let result = run(&project, command).await.unwrap();
        assert!(
            decode(result["png"].as_str().unwrap()).rgba != plain.rgba,
            "{options} changes the picture"
        );
    }
    // `hidden` is its own mode: not the picture `dimmed` (and so `true`) gives.
    let mode = |m: &str| json!({"command": "render_png", "px": 256, "active_layer": "B.Cu", "high_contrast": m});
    let dimmed = run(&project, mode("dimmed")).await.unwrap();
    let hidden = run(&project, mode("hidden")).await.unwrap();
    assert!(
        dimmed["png"] != hidden["png"],
        "hidden draws other layers not at all"
    );
    // Net names show only zoomed in: compare close views of U1.
    let close = |names: bool| json!({"command": "render_png", "px": 512, "focus": ["U1"], "net_names": names});
    let on = run(&project, close(true)).await.unwrap();
    let off = run(&project, close(false)).await.unwrap();
    assert!(on["png"] != off["png"], "net_names hides the names");

    let bad = run(
        &project,
        json!({"command": "render_png", "px": 64, "active_layer": "Nope.Cu"}),
    )
    .await
    .expect_err("refused");
    assert_eq!(bad.code, ErrorCode::InvalidArgument);
    assert!(bad.message.contains("Nope.Cu"), "{bad}");
}

/// `ratsnest: true` draws the lines `list_unconnected` lists; left out, or false, the picture is
/// the plain one.
#[tokio::test]
async fn render_png_draws_the_ratsnest_when_asked() {
    let project = project("render_png_draws_the_ratsnest_when_asked").await;
    // A moved footprint leaves its pads' connections missing.
    run(
        &project,
        json!({"command": "move_footprint", "id": "U1", "x": 100, "y": 60}),
    )
    .await
    .unwrap();
    let lines = run(&project, json!({"command": "list_unconnected"}))
        .await
        .unwrap();
    assert!(lines["total"].as_u64().unwrap() > 0, "{lines}");
    let view = |ratsnest: Option<bool>| {
        let mut command = json!({"command": "render_png", "px": 256});
        if let Some(on) = ratsnest {
            command["ratsnest"] = json!(on);
        }
        command
    };
    let Some(plain) = rendered(run(&project, view(None)).await) else {
        return;
    };
    let off = run(&project, view(Some(false))).await.unwrap();
    let on = run(&project, view(Some(true))).await.unwrap();
    assert_eq!(off["png"], plain["png"], "false is the default");
    assert!(on["png"] != plain["png"], "the lines draw");
}

#[tokio::test]
async fn from_back_render() {
    let project = project("from_back_render").await;
    let view = |back: bool| {
        json!({"command": "render_png", "px": 256, "layers": ["Edge.Cuts", "F.Cu", "B.Cu"],
            "from_back": back})
    };
    let Some(front) = rendered(run(&project, view(false)).await) else {
        return;
    };
    let back = run(&project, view(true)).await.unwrap();
    assert_eq!(
        back["center"], front["center"],
        "the same view, turned over"
    );
    assert_eq!(back["width_mm"], front["width_mm"]);
    let front = decode(front["png"].as_str().unwrap());
    let back = decode(back["png"].as_str().unwrap());
    assert!(front.rgba != back.rgba, "the pictures differ");
    // Seen from the back, the board is the front's mirror image (B.Cu now drawn on top).
    assert!(
        difference(&back, &mirrored(&front)) < difference(&back, &front),
        "the back view is mirrored"
    );
}

#[tokio::test]
async fn overlay_circle_lands_on_pad() {
    let project = project("overlay_circle_lands_on_pad").await;
    let aux = json!({"origin": "aux", "y_up": true});
    let u1 = run(
        &project,
        json!({"command": "get_item", "id": "U1", "frame": aux}),
    )
    .await
    .unwrap();
    let pad = &u1["footprint"]["pads"][0]["position_mm"];
    let (px, py) = (pad["x"].as_f64().unwrap(), pad["y"].as_f64().unwrap());
    let radius = 0.5;
    let view = |overlay: Value| {
        json!({"command": "render_png", "px": 512, "focus": ["U1"], "frame": aux,
            "overlay": overlay})
    };
    let Some(plain) = rendered(run(&project, view(json!([]))).await) else {
        return;
    };
    let ringed = run(
        &project,
        view(
            json!([{"type": "circle", "center": [px, py], "radius": radius,
            "color": "cyan", "label": "pad 1"}]),
        ),
    )
    .await
    .unwrap();
    assert_eq!(ringed["frame"], aux, "the frame is echoed");
    assert_eq!(ringed["center"], plain["center"]);
    let picture = decode(ringed["png"].as_str().unwrap());
    let plain = decode(plain["png"].as_str().unwrap());
    // Where a frame point lands in the picture, Y up.
    let [cx, cy] = [0, 1].map(|i| ringed["center"][i].as_f64().unwrap());
    let per_px = ringed["width_mm"].as_f64().unwrap() / f64::from(picture.width);
    let to_px = |x: f64, y: f64| {
        (
            (x - cx) / per_px + f64::from(picture.width) / 2.0,
            -(y - cy) / per_px + f64::from(picture.height) / 2.0,
        )
    };
    let cyan = |p: [u8; 3]| p[0] < 60 && p[1] > 200 && p[2] > 200;
    // The ring passes through the four points a radius from the pad's centre, each of which
    // turns cyan; the pad's centre stays as it was.
    for (dx, dy) in [(radius, 0.0), (-radius, 0.0), (0.0, radius), (0.0, -radius)] {
        let (x, y) = to_px(px + dx, py + dy);
        let near: Vec<[u8; 3]> = (-1..=1)
            .flat_map(|i| (-1..=1).map(move |j| (i, j)))
            .filter_map(|(i, j)| pixel(&picture, x.round() as i64 + i, y.round() as i64 + j))
            .collect();
        assert!(
            near.iter().any(|p| cyan(*p)),
            "the ring at ({dx}, {dy}) mm from the pad: {near:?}"
        );
    }
    let (x, y) = to_px(px, py);
    assert_eq!(
        pixel(&picture, x.round() as i64, y.round() as i64),
        pixel(&plain, x.round() as i64, y.round() as i64),
        "the pad's centre is untouched"
    );

    // Every kind of shape draws, in the default colour too.
    let all = run(
        &project,
        view(json!([
            {"type": "polyline", "points": [[px, py], [px + 2.0, py + 1.0]]},
            {"type": "polygon", "points": [[px, py], [px + 1.0, py], [px, py + 1.0]], "color": "yellow"},
            {"type": "point", "at": [px, py], "label": "here", "color": "white"}
        ])),
    )
    .await
    .unwrap();
    assert!(
        decode(all["png"].as_str().unwrap()).rgba != plain.rgba,
        "the pictures differ"
    );

    // A shape that can't be drawn is refused.
    for bad in [
        json!([{"type": "circle", "center": [px, py], "radius": 0.0}]),
        json!([{"type": "circle", "center": [px, py], "radius": -1.0}]),
        json!([{"type": "polyline", "points": [[px, py]]}]),
        json!([{"type": "polygon", "points": [[px, py], [px, py + 1.0]]}]),
        json!([{"type": "point", "at": [1e7, 0.0]}]),
    ] {
        let error = run(&project, view(bad.clone())).await.expect_err("refused");
        assert_eq!(error.code, ErrorCode::InvalidArgument, "{bad}: {error}");
    }
}

#[tokio::test]
async fn overlay_labels_over_20000_characters_are_invalid() {
    let project = project("overlay_labels_over_20000_characters_are_invalid").await;
    let label = "x".repeat(200);
    let points = |n: usize| -> Value {
        (0..n)
            .map(|i| json!({"type": "point", "at": [100.0 + i as f64, 80.0], "label": label}))
            .collect()
    };
    let error = run(
        &project,
        json!({"command": "render_png", "px": 64, "overlay": points(101)}),
    )
    .await
    .expect_err("refused");
    assert_eq!(error.code, ErrorCode::InvalidArgument, "{error}");
    assert!(
        error.message.contains("20000") && error.message.contains("20200"),
        "{error}"
    );
    rendered(
        run(
            &project,
            json!({"command": "render_png", "px": 64, "overlay": points(100)}),
        )
        .await,
    );
}

#[tokio::test]
async fn overlay_over_2000_is_invalid() {
    let project = project("overlay_over_2000_is_invalid").await;
    let points = |n: usize| -> Value {
        (0..n)
            .map(|i| json!({"type": "point", "at": [100.0 + (i % 50) as f64, 80.0 + (i / 50) as f64]}))
            .collect()
    };
    let error = run(
        &project,
        json!({"command": "render_png", "px": 64, "overlay": points(2001)}),
    )
    .await
    .expect_err("refused");
    assert_eq!(error.code, ErrorCode::InvalidArgument, "{error}");
    assert!(error.message.contains("2000"), "{error}");
    rendered(
        run(
            &project,
            json!({"command": "render_png", "px": 64, "overlay": points(2000)}),
        )
        .await,
    );
}

#[tokio::test]
async fn unknown_overlay_color_is_invalid() {
    let dir = scratch("unknown_overlay_color_is_invalid");
    let server: Server = lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
        preload_libraries: false,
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
        &call(
            2,
            "render_png",
            json!({"px": 64, "overlay": [{"type": "point", "at": [100, 80], "color": "pink"}]}),
        ),
    )
    .await;
    let result = &reply["result"];
    assert_eq!(result["isError"], true, "{reply}");
    let error: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(error["code"], "invalid_argument", "{error}");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("pink") && message.contains("yellow"),
        "the message names the colours: {message}"
    );
    server.shutdown().await;
}
