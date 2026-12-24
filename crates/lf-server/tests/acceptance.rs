// Ported from KiCad: none (acceptance tests of Leadframe against KiCad as the oracle)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end acceptance over MCP:
//!
//! - a board edited by an agent and saved is a file KiCad accepts;
//! - the LED-matrix check: an agent finds a grid of LEDs in the drill/place origin's frame,
//!   measures each against a target point standing in for its enclosure drawing, and renders
//!   the LEDs with the targets overlaid;
//! - `board_outline` gives the Edge.Cuts outline and the NPTH holes each file holds;
//! - an agent moves a part, then finds what is still unconnected and what a pad is joined to.
//!
//! The browser half of the exit criteria is in `web/e2e`.
//!
//! `saved_file_passes_oracle` needs the oracle, `kicad-cli` (see
//! `lf_conformance::oracle::find_cli`). Without one it prints a message and passes, unless
//! `LEADFRAME_REQUIRE_ORACLE` is set. The render step of `led_matrix_check` needs a graphics
//! adapter, a software one will do; without one it says so and skips that step, unless
//! `LEADFRAME_REQUIRE_RENDER` is set.

use std::path::{Path, PathBuf};
use std::process::Command;

use axum::body::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use lf_conformance::oracle::{
    REQUIRE_ORACLE_VAR, cli_version, find_cli_from_env, require_oracle_from_env, upgrade_bytes,
};
use lf_server::{Config, Server};
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";
const BOARD: &str = "pic_programmer.kicad_pcb";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-acceptance")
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

/// Posts one JSON-RPC message to `/mcp`; returns the session id (if any) and the reply.
async fn post(server: &Server, session: Option<&str>, body: Value) -> (Option<String>, Value) {
    let client: Client<HttpConnector, Full<Bytes>> =
        Client::builder(TokioExecutor::new()).build_http();
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("http://{}/mcp", server.local_addr()))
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

/// An agent: initialises MCP, runs a batch that moves and rotates a footprint, then saves.
async fn agent_edits_and_saves(server: &Server) {
    let (session, reply) = post(
        server,
        None,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "acceptance", "version": "1.0"}}}),
    )
    .await;
    assert!(reply["result"].is_object(), "{reply}");
    let session = session.expect("a session id");
    post(
        server,
        Some(&session),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await;
    let mut id = 1;
    let mut call = async |tool: &str, arguments: Value| {
        id += 1;
        let (_, reply) = post(
            server,
            Some(&session),
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                   "params": {"name": tool, "arguments": arguments}}),
        )
        .await;
        assert_eq!(reply["result"]["isError"], false, "{tool}: {reply}");
        reply["result"]["structuredContent"].clone()
    };
    call("open_board", json!({"path": BOARD})).await;
    let batch = call(
        "batch",
        json!({"commands": [
            {"command": "move_footprint", "id": "U1", "x": 120.0, "y": 80.0},
            {"command": "rotate_footprint", "id": "U1", "angle": 90.0}
        ]}),
    )
    .await;
    assert_eq!(batch["revision"], 1, "{batch}");
    call("save", json!({})).await;
}

#[tokio::test]
async fn saved_file_passes_oracle() {
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!("skipped: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)");
        return;
    };
    println!("oracle: {}", cli_version(&cli).unwrap());

    let dir = scratch("saved_file_passes_oracle");
    let server = lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
        preload_libraries: false,
    })
    .await
    .unwrap();
    agent_edits_and_saves(&server).await;
    server.shutdown().await;

    let saved_path = dir.join("project").join(BOARD);
    let saved = std::fs::read(&saved_path).unwrap();
    let original = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos")
            .join(DEMO)
            .join(BOARD),
    )
    .unwrap();
    assert_ne!(saved, original, "the save wrote the edit");

    // kicad-cli reads it: a parse failure is a nonzero exit and no report. Violations are fine.
    let report = dir.join("drc.rpt");
    let drc = Command::new(&cli)
        .args(["pcb", "drc", "--output"])
        .arg(&report)
        .arg(&saved_path)
        .output()
        .unwrap();
    assert!(
        drc.status.success() && report.is_file(),
        "kicad-cli pcb drc failed ({}): {}{}",
        drc.status,
        String::from_utf8_lossy(&drc.stdout),
        String::from_utf8_lossy(&drc.stderr)
    );

    // Upgrading the saved file changes nothing.
    let copy = dir.join("upgrade").join(BOARD);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&copy, &saved).unwrap();
    let upgrade = Command::new(&cli)
        .args(["pcb", "upgrade", "--force"])
        .arg(&copy)
        .output()
        .unwrap();
    assert!(
        upgrade.status.success(),
        "kicad-cli pcb upgrade failed: {}",
        String::from_utf8_lossy(&upgrade.stderr)
    );
    let upgraded = std::fs::read(&copy).unwrap();
    assert!(
        upgraded == saved,
        "kicad-cli upgrade --force changed the saved file ({} -> {} bytes)",
        saved.len(),
        upgraded.len()
    );
}

/// A move that puts R1's pad on a loose track gives the track R1's net, and the saved file holds
/// it: KiCad, which spreads nets when it reads a board, changes nothing when it upgrades the file.
/// The same board saved with R1 moved but no net spread gets the same nets from KiCad.
#[tokio::test]
async fn saved_nets_pass_oracle() {
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!("skipped: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)");
        return;
    };
    println!("oracle: {}", cli_version(&cli).unwrap());
    let fixture = workspace("crates/lf-api/tests/fixtures/loose_track.kicad_pcb");
    let board = fixture.file_name().unwrap().to_str().unwrap();
    let dir = scratch_with("saved_nets_pass_oracle", &fixture);

    let server = serve(&dir).await;
    let mut mcp = Mcp::connect(&server).await;
    mcp.ok("open_board", json!({"path": board})).await;
    let moved = mcp
        .ok(
            "move_footprint",
            json!({"id": "R1", "x": 121.0, "y": 100.0}),
        )
        .await;
    assert_eq!(moved["changed"].as_array().unwrap().len(), 2, "{moved}");
    mcp.ok("save", json!({})).await;
    server.shutdown().await;

    let root = workspace("");
    let saved = std::fs::read_to_string(dir.join("project").join(board)).unwrap();
    let upgraded = upgrade_bytes(&root, saved.as_bytes(), &cli).unwrap();
    assert!(
        upgraded == saved,
        "kicad-cli upgrade --force changed the saved file ({} -> {} bytes)",
        saved.len(),
        upgraded.len()
    );

    // The move alone, with the nets as the file had them.
    let mut unspread = lf_pcb_io::read_board(&std::fs::read_to_string(&fixture).unwrap()).unwrap();
    let r1 = lf_api::resolve_footprint(&unspread, "R1").unwrap();
    unspread
        .set_footprint_position(&r1, lf_geom::Vector2I::new(121_000_000, 100_000_000))
        .unwrap();
    let unspread = lf_pcb_io::save_board(&unspread).unwrap();
    let ours = lf_pcb_io::read_board(&saved).unwrap();
    let theirs =
        lf_pcb_io::read_board(&upgrade_bytes(&root, unspread.as_bytes(), &cli).unwrap()).unwrap();
    let track = lf_board::Kiid::parse("00000000-0000-4000-8000-000000000020").unwrap();
    let net = |board: &lf_board::Board| board.item(&track).unwrap().net().map(str::to_string);
    assert_eq!(net(&lf_pcb_io::read_board(&unspread).unwrap()), None);
    assert_eq!(
        net(&ours).as_deref(),
        Some("A"),
        "the move gives the track a net"
    );
    let mut compared = 0;
    for (id, item) in ours.items() {
        let other = theirs
            .item(id)
            .unwrap_or_else(|| panic!("KiCad has no item {id}"));
        assert_eq!(item.net(), other.net(), "the net of item {id}");
        compared += 1;
    }
    assert_eq!(compared, theirs.items().count());
    // Opened again, the saved board has no nets left to spread.
    let (_, changes) = lf_connectivity::Connectivity::load(&mut ours.clone());
    assert_eq!(
        changes,
        [],
        "nets that spread when the saved file was loaded again"
    );
}

/// A project folder in `target/tmp/` holding a copy of `board`.
fn scratch_with(name: &str, board: &Path) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-acceptance")
        .join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(dir.join("project")).unwrap();
    std::fs::copy(board, dir.join("project").join(board.file_name().unwrap())).unwrap();
    dir
}

/// A project folder in `target/tmp/` holding copies of the given boards (and their project
/// files, where they have one), each by its path from the workspace root.
fn project_with(name: &str, boards: &[&str]) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-acceptance")
        .join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(dir.join("project")).unwrap();
    for board in boards {
        let from = workspace(board);
        let to = dir.join("project").join(from.file_name().unwrap());
        std::fs::copy(&from, &to).unwrap();
        let pro = from.with_extension("kicad_pro");
        if pro.is_file() {
            std::fs::copy(&pro, to.with_extension("kicad_pro")).unwrap();
        }
    }
    dir
}

fn workspace(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

async fn serve(dir: &Path) -> Server {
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

/// An MCP client in its own session.
struct Mcp<'a> {
    server: &'a Server,
    session: String,
    next: u64,
}

impl<'a> Mcp<'a> {
    async fn connect(server: &'a Server) -> Mcp<'a> {
        let (session, reply) = post(
            server,
            None,
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "acceptance", "version": "1.0"}}}),
        )
        .await;
        assert!(reply["result"].is_object(), "{reply}");
        let session = session.expect("a session id");
        post(
            server,
            Some(&session),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        )
        .await;
        Mcp {
            server,
            session,
            next: 0,
        }
    }

    /// A tool call's whole result: its content blocks and `isError`.
    async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.next += 1;
        let (_, reply) = post(
            self.server,
            Some(&self.session),
            json!({"jsonrpc": "2.0", "id": self.next, "method": "tools/call",
                   "params": {"name": tool, "arguments": arguments}}),
        )
        .await;
        assert!(reply.get("error").is_none(), "{tool}: {reply}");
        reply["result"].clone()
    }

    /// A tool call that must succeed: its result, from the text block.
    async fn ok(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.call(tool, arguments.clone()).await;
        assert_eq!(result["isError"], false, "{tool} {arguments}: {result}");
        serde_json::from_str(text_block(&result)).unwrap()
    }
}

fn text_block(result: &Value) -> &str {
    result["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "text")
        .and_then(|c| c["text"].as_str())
        .expect("a text block")
}

/// 1 nm, in millimetres.
const NM: f64 = 1e-6;

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"))
}

/// A point as a key, to the nanometre.
fn key(x: f64, y: f64) -> (i64, i64) {
    ((x * 1e6).round() as i64, (y * 1e6).round() as i64)
}

/// Every `(head ...)` list in a file's text whose body mentions `needle`.
fn lists<'t>(text: &'t str, head: &str, needle: &str) -> Vec<&'t str> {
    let mut out = Vec::new();
    let open = format!("({head}");
    let mut from = 0;
    while let Some(at) = text[from..].find(&open) {
        let start = from + at;
        from = start + open.len();
        if !text
            .as_bytes()
            .get(from)
            .is_some_and(u8::is_ascii_whitespace)
        {
            continue;
        }
        let mut depth = 0;
        let mut end = start;
        for (i, b) in text[start..].bytes().enumerate() {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let body = &text[start..end];
        if body.contains(needle) {
            out.push(body);
        }
    }
    out
}

/// The numbers after the first `(name ` in a list's body.
fn numbers(body: &str, name: &str) -> Vec<f64> {
    let open = format!("({name} ");
    let at = body
        .find(&open)
        .unwrap_or_else(|| panic!("no {name} in {body}"));
    let rest = &body[at + open.len()..];
    rest[..rest.find(')').unwrap()]
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect()
}

/// A footprint's position and angle in page millimetres and degrees, as its file gives them:
/// `(at x y angle)` in older files, `(transform (translate x y) (rotate angle))` in newer.
fn footprint_placement(body: &str) -> (f64, f64, f64) {
    if body.contains("(transform") {
        let at = numbers(body, "translate");
        let angle = numbers(body, "rotate").first().copied().unwrap_or(0.0);
        (at[0], at[1], angle)
    } else {
        let at = numbers(body, "at");
        (at[0], at[1], at.get(2).copied().unwrap_or(0.0))
    }
}

/// The NPTH pads in a file, each as its centre on the page and whether its footprint is a
/// mounting hole. A pad's `(at ...)` is in its footprint's frame before the footprint's
/// rotation, which turns it anticlockwise on screen (KiCad's `RotatePoint`, Y down).
fn npth_pads(text: &str) -> Vec<((i64, i64), bool)> {
    let mut out = Vec::new();
    for fp in lists(text, "footprint", "np_thru_hole") {
        let (fx, fy, angle) = footprint_placement(fp);
        let (s, c) = angle.to_radians().sin_cos();
        let mounting = fp.starts_with("(footprint \"MountingHole:");
        for pad in lists(fp, "pad", "np_thru_hole") {
            let at = numbers(pad, "at");
            let (lx, ly) = (at[0], at[1]);
            out.push((key(fx + lx * c + ly * s, fy - lx * s + ly * c), mounting));
        }
    }
    out.sort();
    out
}

/// The ends of every Edge.Cuts line drawn on the board itself, keyed to the nanometre.
fn edge_line_ends(text: &str) -> std::collections::BTreeSet<(i64, i64)> {
    let mut ends = std::collections::BTreeSet::new();
    for line in lists(text, "gr_line", "\"Edge.Cuts\"") {
        for name in ["start", "end"] {
            let n = numbers(line, name);
            ends.insert(key(n[0], n[1]));
        }
    }
    ends
}

const LED_GRID: &str = "crates/lf-server/tests/fixtures/led_grid/led_grid.kicad_pcb";
const PIC_PROGRAMMER: &str = "vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb";
const VCU118: &str = "vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb";

/// The fixture's drill/place origin, in page millimetres: the grid's lower-left LED.
const LED_GRID_AUX: (f64, f64) = (100.0, 115.0);

/// The 16 points an agent would take from the enclosure's SVG, in the drill/place origin's
/// frame with Y up: a 4×4 grid at a 5 mm pitch from the origin, D1 to D16 row by row upward.
fn led_targets() -> Vec<(String, f64, f64)> {
    (0..16)
        .map(|k| {
            let (i, j) = (f64::from(k % 4), f64::from(k / 4));
            (format!("D{}", k + 1), 5.0 * i, 5.0 * j)
        })
        .collect()
}

struct Picture {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl Picture {
    fn decode(png_base64: &str) -> Picture {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(png_base64)
            .expect("base64");
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .expect("a PNG");
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buffer).expect("a frame");
        assert_eq!(info.color_type, png::ColorType::Rgb);
        buffer.truncate(info.buffer_size());
        Picture {
            width: info.width,
            height: info.height,
            rgb: buffer,
        }
    }

    fn pixel(&self, x: i64, y: i64) -> Option<[u8; 3]> {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return None;
        }
        let i = 3 * (y as usize * self.width as usize + x as usize);
        Some([self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]])
    }

    /// The pixels within one of (x, y).
    fn near(&self, x: i64, y: i64) -> Vec<[u8; 3]> {
        (-1..=1)
            .flat_map(|i| (-1..=1).map(move |j| (i, j)))
            .filter_map(|(i, j)| self.pixel(x + i, y + j))
            .collect()
    }
}

/// The user's LED-matrix check, as an agent runs it over MCP.
#[tokio::test]
async fn led_matrix_check() {
    let dir = project_with("led_matrix_check", &[LED_GRID]);
    let server = serve(&dir).await;
    let mut mcp = Mcp::connect(&server).await;
    let opened = mcp
        .ok("open_board", json!({"path": "led_grid.kicad_pcb"}))
        .await;
    assert_eq!(opened["lossless_save"], true, "{opened}");
    let frame = json!({"origin": "aux", "y_up": true});
    let summary = mcp.ok("board_summary", json!({})).await;
    assert_eq!(
        summary["aux_origin_mm"],
        json!({"x": LED_GRID_AUX.0, "y": LED_GRID_AUX.1}),
        "{summary}"
    );

    // 1. The LEDs: the footprints over the grid, in the drill/place origin's frame, Y up.
    let found = mcp
        .ok(
            "find_items",
            json!({"kinds": ["footprint"], "frame": frame,
                   "area": {"x_min": -2.5, "y_min": -2.5, "x_max": 17.5, "y_max": 17.5}}),
        )
        .await;
    assert_eq!(found["frame"], frame);
    let leds = found["items"].as_array().unwrap();
    assert_eq!(leds.len(), 16, "{found}");
    let found_at: std::collections::BTreeSet<_> = leds
        .iter()
        .map(|i| key(num(&i["position_mm"]["x"]), num(&i["position_mm"]["y"])))
        .collect();
    let targets = led_targets();
    let target_at: std::collections::BTreeSet<_> =
        targets.iter().map(|(_, x, y)| key(*x, *y)).collect();
    assert_eq!(found_at, target_at, "the LEDs sit on the targets");

    // The board file agrees: each LED's position in the file, moved to the frame.
    let text = std::fs::read_to_string(workspace(LED_GRID)).unwrap();
    let in_file: std::collections::BTreeSet<_> =
        lists(&text, "footprint", "\"LED_SMD:LED_0603_1608Metric\"")
            .into_iter()
            .map(|fp| {
                let (x, y, _) = footprint_placement(fp);
                key(x - LED_GRID_AUX.0, LED_GRID_AUX.1 - y)
            })
            .collect();
    assert_eq!(in_file, found_at, "find_items agrees with the file");

    // 2. Each LED against its target: every offset under 1 nm.
    for (reference, x, y) in &targets {
        let m = mcp
            .ok(
                "measure",
                json!({"from": [x, y], "to": reference, "frame": frame}),
            )
            .await;
        for field in ["dx", "dy", "distance"] {
            assert!(
                num(&m["anchors"][field]).abs() < NM,
                "{reference} is {} mm off its target in {field}",
                m["anchors"][field]
            );
        }
    }

    // 3. A picture of the LEDs with the targets overlaid. Each target's cross lands on its LED.
    let refs: Vec<&str> = targets.iter().map(|(r, _, _)| r.as_str()).collect();
    let view =
        |overlay: Value| json!({"frame": frame, "focus": refs, "px": 800, "overlay": overlay});
    let plain = mcp.call("render_png", view(json!([]))).await;
    if plain["isError"] == true {
        let message = text_block(&plain);
        assert!(message.contains("no graphics adapter"), "{message}");
        let required =
            std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
        assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {message}");
        println!("skipping the render step: {message}");
        server.shutdown().await;
        return;
    }
    let overlay: Vec<Value> = targets
        .iter()
        .map(|(r, x, y)| {
            json!({"type": "point", "at": [x, y], "label": format!("{r} target"),
                   "color": "cyan"})
        })
        .collect();
    let marked = mcp.call("render_png", view(json!(overlay))).await;
    assert_eq!(marked["isError"], false, "{marked}");
    let image = |result: &Value| {
        let block = result["content"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["type"] == "image")
            .expect("an image block")
            .clone();
        assert_eq!(block["mimeType"], "image/png");
        Picture::decode(block["data"].as_str().unwrap())
    };
    let (plain_picture, picture) = (image(&plain), image(&marked));
    let view: Value = serde_json::from_str(text_block(&marked)).unwrap();
    assert_eq!(view["frame"], frame);
    assert_eq!(
        (picture.width, picture.height),
        (
            view["width"].as_u64().unwrap() as u32,
            view["height"].as_u64().unwrap() as u32
        )
    );
    let [cx, cy] = [0, 1].map(|i| num(&view["center"][i]));
    let per_px = num(&view["width_mm"]) / f64::from(picture.width);
    let cyan = |p: &[u8; 3]| p[0] < 60 && p[1] > 200 && p[2] > 200;
    for led in leds {
        let (x, y) = (num(&led["position_mm"]["x"]), num(&led["position_mm"]["y"]));
        let px = ((x - cx) / per_px + f64::from(picture.width) / 2.0).round() as i64;
        let py = (-(y - cy) / per_px + f64::from(picture.height) / 2.0).round() as i64;
        let near = picture.near(px, py);
        assert!(
            near.iter().any(cyan),
            "the target at ({x}, {y}) mm doesn't mark its LED's pixel ({px}, {py}): {near:?}"
        );
        assert!(
            !plain_picture.near(px, py).iter().any(cyan),
            "the LED at ({x}, {y}) mm is cyan without the overlay"
        );
    }
    server.shutdown().await;
}

/// `board_outline` against the Edge.Cuts and NPTH pads each file holds.
#[tokio::test]
async fn outline_and_mounting_holes() {
    let dir = project_with(
        "outline_and_mounting_holes",
        &[PIC_PROGRAMMER, VCU118, LED_GRID],
    );
    let server = serve(&dir).await;
    let mut mcp = Mcp::connect(&server).await;
    for board in [PIC_PROGRAMMER, VCU118, LED_GRID] {
        let text = std::fs::read_to_string(workspace(board)).unwrap();
        let name = Path::new(board).file_name().unwrap().to_str().unwrap();
        mcp.ok("open_board", json!({"path": name})).await;
        let outline = mcp
            .ok("board_outline", json!({"board": name, "limit": 10000}))
            .await;

        // One closed outline, no loose ends, every Edge.Cuts shape listed and every line's
        // ends on the outline.
        let outlines = outline["outlines"].as_array().unwrap();
        assert_eq!(outlines.len(), 1, "{name}: {outline}");
        assert!(
            outlines[0]["cutouts"].as_array().unwrap().is_empty(),
            "{name}"
        );
        assert!(
            outline["open_segments"].as_array().unwrap().is_empty(),
            "{name}: {}",
            outline["open_segments"]
        );
        let edge_shapes = [
            "gr_line",
            "gr_arc",
            "gr_circle",
            "gr_rect",
            "gr_poly",
            "gr_curve",
        ]
        .iter()
        .map(|head| lists(&text, head, "\"Edge.Cuts\"").len())
        .sum::<usize>()
            + lists(&text, "fp_line", "\"Edge.Cuts\"").len()
            + lists(&text, "fp_arc", "\"Edge.Cuts\"").len();
        assert_eq!(
            outline["shapes"].as_array().unwrap().len(),
            edge_shapes,
            "{name}"
        );
        let corners: std::collections::BTreeSet<_> = outlines[0]["outer"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| key(num(&p["x"]), num(&p["y"])))
            .collect();
        let ends = edge_line_ends(&text);
        assert!(!ends.is_empty(), "{name}");
        assert!(
            ends.is_subset(&corners),
            "{name}: a line end is off the outline"
        );

        // The holes: each NPTH pad in the file, at its centre, mounting holes as such.
        let holes = outline["holes"].as_array().unwrap();
        assert_eq!(outline["truncated"], false);
        let mut got: Vec<_> = holes
            .iter()
            .map(|h| {
                (
                    key(num(&h["position_mm"]["x"]), num(&h["position_mm"]["y"])),
                    h["class"] == "mounting",
                )
            })
            .collect();
        got.sort();
        assert!(
            holes
                .iter()
                .all(|h| h["class"] == "npth" || h["class"] == "mounting"),
            "{name}: {holes:?}"
        );
        assert_eq!(got, npth_pads(&text), "{name}");
    }
    server.shutdown().await;
}

/// The connectivity flow an agent runs over MCP: it moves a part off its copper, finds the
/// connections that are now missing and what one of its pads is joined to, then undoes the move.
#[tokio::test]
async fn an_agent_moves_a_part_and_finds_what_is_unconnected() {
    let dir = project_with(
        "an_agent_moves_a_part_and_finds_what_is_unconnected",
        &[PIC_PROGRAMMER],
    );
    let server = serve(&dir).await;
    let mut mcp = Mcp::connect(&server).await;
    mcp.ok("open_board", json!({"path": BOARD})).await;
    let part = "R1";

    // Before: the count agrees with the list, and the part's pads are joined to copper.
    let summary = mcp.ok("board_summary", json!({})).await;
    let before = summary["unconnected"].as_u64().expect("a count");
    let all = mcp.ok("list_unconnected", json!({"limit": 10000})).await;
    assert_eq!(all["total"].as_u64(), Some(before), "{all}");
    let own_before = mcp.ok("list_unconnected", json!({"footprint": part})).await["total"]
        .as_u64()
        .unwrap();
    let pad = format!("{part}.1");
    let joined = mcp.ok("list_connected", json!({"id": pad})).await;
    let joined_ids: Vec<&str> = joined["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert!(
        !joined_ids.is_empty(),
        "{pad} is joined to copper: {joined}"
    );

    // The move: 60 mm up, clear of the board.
    let footprints = mcp.ok("list_footprints", json!({})).await;
    let at = footprints["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == part)
        .expect("the part")["position_mm"]
        .clone();
    let moved = mcp
        .ok(
            "move_footprint",
            json!({"id": part, "x": num(&at["x"]), "y": num(&at["y"]) - 60.0}),
        )
        .await;
    assert_eq!(moved["revision"], 1, "{moved}");

    // What is unconnected now: more than before, and the part's lines end on its own pads.
    let after = mcp.ok("board_summary", json!({})).await["unconnected"]
        .as_u64()
        .unwrap();
    assert!(
        after > before,
        "{after} missing connections, {before} before"
    );
    let own = mcp.ok("list_unconnected", json!({"footprint": part})).await;
    assert_eq!(own["revision"], 1, "{own}");
    let lines = own["items"].as_array().unwrap();
    assert!(lines.len() as u64 > own_before, "{own}");
    let prefix = format!("{part}.");
    let ref_of = |end: &Value| end["ref"].as_str().unwrap_or("").to_string();
    for line in lines {
        assert!(
            ref_of(&line["from"]).starts_with(&prefix) || ref_of(&line["to"]).starts_with(&prefix),
            "a line with no end on {part}: {line}"
        );
    }
    let line = lines
        .iter()
        .find(|l| ref_of(&l["from"]) == pad || ref_of(&l["to"]) == pad)
        .unwrap_or_else(|| panic!("no line from {pad}: {own}"));
    let (this, other) = if ref_of(&line["from"]) == pad {
        (&line["from"], &line["to"])
    } else {
        (&line["to"], &line["from"])
    };

    // The pad is joined to nothing now, and the line's other end isn't joined to it.
    let joined = mcp.ok("list_connected", json!({"id": pad})).await;
    assert_eq!(joined["revision"], 1, "{joined}");
    assert_eq!(joined["total"], 0, "{joined}");
    let far = mcp
        .ok("list_connected", json!({"id": other["id"], "limit": 10000}))
        .await;
    assert!(
        far["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["id"] != this["id"]),
        "{far}"
    );

    // Undo puts the part back, and the count with it.
    let undone = mcp.ok("undo", json!({})).await;
    assert_eq!(undone["revision"], 2, "{undone}");
    let again = mcp.ok("board_summary", json!({})).await;
    assert_eq!(again["unconnected"].as_u64(), Some(before), "{again}");
    let joined = mcp.ok("list_connected", json!({"id": pad})).await;
    assert_eq!(joined["total"].as_u64(), Some(joined_ids.len() as u64));
    server.shutdown().await;
}
