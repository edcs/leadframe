// Ported from KiCad: none (tests of Leadframe's query commands over MCP)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `find_items`, `get_item`'s geometry, `list_nets` and coordinate frames, driven over MCP
//! against the server on an ephemeral port, with the demo project copied into `target/tmp/`.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::body::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use lf_server::{Config, Server};
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";
const BOARD: &str = "pic_programmer.kicad_pcb";
/// The demo board's drill/place origin, in page millimetres.
const AUX: (f64, f64) = (62.23, 153.67);

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-inspect")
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

async fn post(addr: SocketAddr, session: Option<&str>, body: &Value) -> (Option<String>, Value) {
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

/// An MCP client with the demo board open.
struct Mcp {
    addr: SocketAddr,
    session: String,
    next: u64,
}

impl Mcp {
    async fn open(addr: SocketAddr) -> Mcp {
        let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "inspect", "version": "1.0"}
        }});
        let (session, _) = post(addr, None, &init).await;
        let session = session.expect("a session id");
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        post(addr, Some(&session), &note).await;
        let mut mcp = Mcp {
            addr,
            session,
            next: 1,
        };
        mcp.ok("open_board", json!({"path": BOARD})).await;
        mcp
    }

    /// A tool call's result: the text, and whether it is an error.
    async fn call(&mut self, tool: &str, arguments: Value) -> (String, bool) {
        self.next += 1;
        let request = json!({"jsonrpc": "2.0", "id": self.next, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}});
        let (_, reply) = post(self.addr, Some(&self.session), &request).await;
        assert!(reply.get("error").is_none(), "{reply}");
        let result = &reply["result"];
        let text = result["content"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["type"] == "text")
            .and_then(|c| c["text"].as_str())
            .unwrap()
            .to_string();
        (text, result["isError"] == true)
    }

    async fn ok(&mut self, tool: &str, arguments: Value) -> Value {
        let (text, error) = self.call(tool, arguments.clone()).await;
        assert!(!error, "{tool} {arguments}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    async fn err(&mut self, tool: &str, arguments: Value) -> Value {
        let (text, error) = self.call(tool, arguments.clone()).await;
        assert!(error, "{tool} {arguments} should fail: {text}");
        serde_json::from_str(&text).unwrap()
    }
}

fn close(a: &Value, b: f64) -> bool {
    (a.as_f64().unwrap() - b).abs() < 1e-6
}

#[tokio::test]
async fn find_items_by_net() {
    let dir = scratch("find_items_by_net");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let found = mcp.ok("find_items", json!({"nets": ["VCC"]})).await;
    assert_eq!(found["revision"], 0);
    assert_eq!(found["frame"], json!({"origin": "page", "y_up": false}));
    assert_eq!(found["truncated"], false);
    let items = found["items"].as_array().unwrap();
    assert!(items.len() > 10, "{found}");
    assert!(items.iter().all(|i| i["net"] == "VCC"), "{found}");
    for kind in ["pad", "track"] {
        assert!(items.iter().any(|i| i["kind"] == kind), "no {kind}");
    }

    // Filters combine: VCC pads on the back copper only.
    let pads = mcp
        .ok(
            "find_items",
            json!({"nets": ["VCC"], "kinds": ["pad"], "layers": ["B.Cu"]}),
        )
        .await;
    let pads = pads["items"].as_array().unwrap();
    assert!(!pads.is_empty());
    assert!(pads.iter().all(|i| i["kind"] == "pad"
        && i["layers"]
            .as_array()
            .unwrap()
            .contains(&json!("B.Cu"))));

    // A footprint's children, named by reference.
    let u3 = mcp.ok("find_items", json!({"footprint": "U3"})).await;
    let u3_items = u3["items"].as_array().unwrap();
    assert!(u3_items.iter().any(|i| i["kind"] == "pad"));
    let owner = &u3_items[0]["owner"];
    assert!(u3_items.iter().all(|i| &i["owner"] == owner));
    let missing = mcp.err("find_items", json!({"footprint": "X99"})).await;
    assert_eq!(missing["code"], "not_found");

    // Positions come in the frame asked for, which the result echoes.
    let aux = mcp
        .ok(
            "find_items",
            json!({"nets": ["VCC"], "frame": {"origin": "aux", "y_up": true}}),
        )
        .await;
    assert_eq!(aux["frame"], json!({"origin": "aux", "y_up": true}));
    let (page, framed) = (&items[0]["position_mm"], &aux["items"][0]["position_mm"]);
    assert!(close(&framed["x"], page["x"].as_f64().unwrap() - AUX.0));
    assert!(close(&framed["y"], AUX.1 - page["y"].as_f64().unwrap()));
    server.shutdown().await;
}

#[tokio::test]
async fn find_items_limit_and_truncated() {
    let dir = scratch("find_items_limit_and_truncated");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let three = mcp.ok("find_items", json!({"limit": 3})).await;
    assert_eq!(three["items"].as_array().unwrap().len(), 3);
    assert_eq!(three["truncated"], true);

    let footprints = mcp.ok("list_footprints", json!({})).await;
    let count = footprints["footprints"].as_array().unwrap().len();
    let all = mcp
        .ok(
            "find_items",
            json!({"kinds": ["footprint"], "limit": 10000}),
        )
        .await;
    assert_eq!(all["items"].as_array().unwrap().len(), count);
    assert_eq!(all["truncated"], false);

    // The default limit is 500.
    let default = mcp.ok("find_items", json!({})).await;
    assert_eq!(default["items"].as_array().unwrap().len(), 500);
    assert_eq!(default["truncated"], true);
    server.shutdown().await;
}

#[tokio::test]
async fn find_items_limit_over_max_is_invalid() {
    let dir = scratch("find_items_limit_over_max_is_invalid");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let error = mcp.err("find_items", json!({"limit": 10001})).await;
    assert_eq!(error["code"], "invalid_argument", "{error}");

    let error = mcp.err("find_items", json!({"layers": ["Q.Cu"]})).await;
    assert_eq!(error["code"], "invalid_argument");
    assert!(
        error["message"].as_str().unwrap().contains("Q.Cu"),
        "{error}"
    );

    let error = mcp.err("find_items", json!({"kinds": ["wire"]})).await;
    assert_eq!(error["code"], "invalid_argument");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("wire") && message.contains("footprint"),
        "{error}"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn get_item_geometry_and_properties() {
    let dir = scratch("get_item_geometry_and_properties");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;

    // A VCC track: a segment, its properties, and the classes of its net.
    let tracks = mcp
        .ok(
            "find_items",
            json!({"nets": ["VCC"], "kinds": ["track"], "limit": 1}),
        )
        .await;
    let id = tracks["items"][0]["id"].as_str().unwrap().to_string();
    let track = mcp.ok("get_item", json!({"id": id})).await;
    assert_eq!(track["geometry"]["type"], "segment", "{track}");
    assert_eq!(track["approximate"], false);
    assert!(
        track["net_classes"]
            .as_array()
            .unwrap()
            .contains(&json!("POWER")),
        "{track}"
    );
    let properties = track["properties"].as_array().unwrap();
    assert!(!properties.is_empty());
    assert!(properties.iter().all(|p| p["name"].is_string()));
    assert!(
        track.get("frame").is_none(),
        "no frame asked for, none echoed"
    );

    // The same track in the aux frame with Y up.
    let framed = mcp
        .ok(
            "get_item",
            json!({"id": id, "frame": {"origin": "aux", "y_up": true}}),
        )
        .await;
    assert_eq!(framed["frame"], json!({"origin": "aux", "y_up": true}));
    let (a, b) = (&track["geometry"]["start"], &framed["geometry"]["start"]);
    assert!(close(&b["x"], a["x"].as_f64().unwrap() - AUX.0));
    assert!(close(&b["y"], AUX.1 - a["y"].as_f64().unwrap()));

    // A footprint carries no net, so no classes; its pads keep their positions in the frame.
    let u3 = mcp.ok("get_item", json!({"id": "U3"})).await;
    assert!(u3.get("net_classes").is_none(), "{u3}");
    assert!(u3["properties"].as_array().is_some());
    let u3_aux = mcp
        .ok("get_item", json!({"id": "U3", "frame": {"origin": "aux"}}))
        .await;
    let (p, q) = (
        &u3["footprint"]["position_mm"],
        &u3_aux["footprint"]["position_mm"],
    );
    assert!(close(&q["x"], p["x"].as_f64().unwrap() - AUX.0));
    assert!(close(&q["y"], p["y"].as_f64().unwrap() - AUX.1));

    // A pad is a pad shape.
    let pad_id = u3["footprint"]["pads"][0]["id"].as_str().unwrap();
    let pad = mcp
        .ok("get_item", json!({"id": pad_id, "include_fill": true}))
        .await;
    assert_eq!(pad["geometry"]["type"], "pad", "{pad}");
    server.shutdown().await;
}

#[tokio::test]
async fn list_nets_with_classes() {
    let dir = scratch("list_nets_with_classes");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let list = mcp.ok("list_nets", json!({})).await;
    let nets = list["nets"].as_array().unwrap();
    let names: Vec<&str> = nets.iter().map(|n| n["name"].as_str().unwrap()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "sorted by name");
    assert!(!names.contains(&""), "the unnamed net isn't listed");
    let summary = mcp.ok("board_summary", json!({})).await;
    assert_eq!(nets.len() as u64, summary["nets"].as_u64().unwrap());
    let vcc = nets.iter().find(|n| n["name"] == "VCC").unwrap();
    assert_eq!(vcc["classes"], json!(["POWER"]), "{vcc}");
    assert!(vcc["pads"].as_u64().unwrap() > 0);
    assert!(vcc["tracks"].as_u64().unwrap() > 0);
    assert!(vcc.get("pad_refs").is_none(), "{vcc}");
    assert!(nets.iter().any(|n| n["classes"] == json!(["Default"])));

    let one = mcp.ok("list_nets", json!({"net": "VCC"})).await;
    let one = one["nets"].as_array().unwrap();
    assert_eq!(one.len(), 1);
    let refs = one[0]["pad_refs"].as_array().unwrap();
    assert_eq!(refs.len() as u64, vcc["pads"].as_u64().unwrap());
    assert!(
        refs.iter()
            .all(|r| r.as_str().unwrap().split_once('.').is_some()),
        "{refs:?}"
    );

    let missing = mcp.err("list_nets", json!({"net": "NOPE"})).await;
    assert_eq!(missing["code"], "not_found");

    // A name search ignores case and finds the nets that contain the text.
    let found = mcp.ok("list_nets", json!({"name_contains": "vc"})).await;
    let found = found["nets"].as_array().unwrap();
    assert!(found.iter().any(|n| n["name"] == "VCC"), "{found:?}");
    assert!(
        found
            .iter()
            .all(|n| n["name"].as_str().unwrap().to_lowercase().contains("vc"))
    );
    let none = mcp.ok("list_nets", json!({"name_contains": "zzzz"})).await;
    assert_eq!(none["nets"], json!([]));
    server.shutdown().await;
}

#[tokio::test]
async fn move_footprint_in_aux_frame() {
    let dir = scratch("move_footprint_in_aux_frame");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let frame = json!({"origin": "aux", "y_up": true});
    let moved = mcp
        .ok(
            "move_footprint",
            json!({"id": "U3", "x": 10.0, "y": 10.0, "frame": frame}),
        )
        .await;
    assert_eq!(moved["frame"], frame);
    let changed = &moved["changed"][0]["position_mm"];
    assert!(
        close(&changed["x"], 10.0) && close(&changed["y"], 10.0),
        "{moved}"
    );

    // On the page: the aux origin, 10 mm right and 10 mm up.
    let list = mcp.ok("list_footprints", json!({"filter": "U3"})).await;
    let u3 = list["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == "U3")
        .unwrap();
    assert!(close(&u3["position_mm"]["x"], AUX.0 + 10.0), "{u3}");
    assert!(close(&u3["position_mm"]["y"], AUX.1 - 10.0), "{u3}");
    assert!(list.get("frame").is_none());

    // And back in the frame.
    let framed = mcp
        .ok("list_footprints", json!({"filter": "U3", "frame": frame}))
        .await;
    assert_eq!(framed["frame"], frame);
    let u3 = framed["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == "U3")
        .unwrap();
    assert!(close(&u3["position_mm"]["x"], 10.0), "{u3}");
    assert!(close(&u3["position_mm"]["y"], 10.0), "{u3}");

    // A batch step in a frame, and an angle that keeps its sense.
    let batch = mcp
        .ok(
            "batch",
            json!({"frame": {"origin": [100.0, 100.0]}, "commands": [
                {"command": "move_footprint", "id": "U3", "x": -5.0, "y": 5.0},
                {"command": "rotate_footprint", "id": "U3", "angle": 30.0}
            ]}),
        )
        .await;
    assert_eq!(
        batch["frame"],
        json!({"origin": [100.0, 100.0], "y_up": false})
    );
    let summary = mcp.ok("get_item", json!({"id": "U3"})).await;
    let position = &summary["footprint"]["position_mm"];
    assert!(close(&position["x"], 95.0) && close(&position["y"], 105.0));
    assert!(close(&summary["footprint"]["rotation_deg"], 30.0));

    // Out of range once the frame is applied.
    let error = mcp
        .err(
            "move_footprint",
            json!({"id": "U3", "x": 2147.0, "y": 0.0, "frame": {"origin": [100.0, 0.0]}}),
        )
        .await;
    assert_eq!(error["code"], "invalid_argument", "{error}");

    // A picture's centre is given and returned in the frame.
    let (text, failed) = mcp
        .call(
            "render_png",
            json!({"px": 32, "center": [10.0, 10.0], "width_mm": 20.0, "frame": frame}),
        )
        .await;
    if failed && text.contains("no graphics adapter") {
        println!("skipping render_png: {text}");
    } else {
        assert!(!failed, "{text}");
        let picture: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(picture["frame"], frame);
        assert!(close(&picture["center"][0], 10.0) && close(&picture["center"][1], 10.0));
    }
    server.shutdown().await;
}

#[tokio::test]
async fn measure_two_footprints_over_mcp() {
    let dir = scratch("measure_two_footprints_over_mcp");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let result = mcp.ok("measure", json!({"from": "U3", "to": "U1"})).await;
    assert_eq!(result["frame"], json!({"origin": "page", "y_up": false}));
    assert!(result["revision"].is_u64(), "{result}");
    let a = mcp.ok("get_item", json!({"id": "U3"})).await;
    let b = mcp.ok("get_item", json!({"id": "U1"})).await;
    let (pa, pb) = (
        &a["footprint"]["position_mm"],
        &b["footprint"]["position_mm"],
    );
    let dx = pb["x"].as_f64().unwrap() - pa["x"].as_f64().unwrap();
    let dy = pb["y"].as_f64().unwrap() - pa["y"].as_f64().unwrap();
    assert!(close(&result["anchors"]["dx"], dx), "{result}");
    assert!(close(&result["anchors"]["dy"], dy), "{result}");
    assert!(close(&result["anchors"]["distance"], dx.hypot(dy)));
    let gap = result["gap_mm"].as_f64().expect("a gap between footprints");
    assert!(gap >= 0.0 && gap <= dx.hypot(dy) + 1e-9, "{result}");

    // A UUID names the same item as its reference.
    let by_id = mcp
        .ok("measure", json!({"from": a["id"], "to": b["id"]}))
        .await;
    assert_eq!(by_id, result);

    let error = mcp
        .err("measure", json!({"from": "NOPE", "to": "U1"}))
        .await;
    assert_eq!(error["code"], "not_found", "{error}");
    server.shutdown().await;
}

#[tokio::test]
async fn measure_point_to_pad_in_aux_frame() {
    let dir = scratch("measure_point_to_pad_in_aux_frame");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let frame = json!({"origin": "aux", "y_up": true});
    let pads = mcp
        .ok(
            "find_items",
            json!({"kinds": ["pad"], "footprint": "U3", "limit": 1}),
        )
        .await;
    let pad = pads["items"][0]["id"].as_str().unwrap().to_string();
    let at = mcp.ok("get_item", json!({"id": pad, "frame": frame})).await;
    let (px, py) = (
        at["pad"]["position_mm"]["x"].as_f64().unwrap(),
        at["pad"]["position_mm"]["y"].as_f64().unwrap(),
    );
    let result = mcp
        .ok(
            "measure",
            json!({"from": [px + 3.0, py + 4.0], "to": pad, "frame": frame}),
        )
        .await;
    assert_eq!(result["frame"], frame);
    assert!(close(&result["anchors"]["dx"], -3.0), "{result}");
    assert!(close(&result["anchors"]["dy"], -4.0), "{result}");
    assert!(close(&result["anchors"]["distance"], 5.0), "{result}");
    assert!(result.get("gap_mm").is_none(), "{result}");

    // The same points in the page frame, Y down: dy flips, the distance doesn't.
    let page = mcp
        .ok(
            "measure",
            json!({"from": [AUX.0 + px + 3.0, AUX.1 - (py + 4.0)], "to": pad}),
        )
        .await;
    assert!(close(&page["anchors"]["dx"], -3.0), "{page}");
    assert!(close(&page["anchors"]["dy"], 4.0), "{page}");
    assert!(close(&page["anchors"]["distance"], 5.0), "{page}");
    server.shutdown().await;
}

#[tokio::test]
async fn measure_unknown_layer_is_invalid() {
    let dir = scratch("measure_unknown_layer_is_invalid");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let error = mcp
        .err(
            "measure",
            json!({"from": "U3", "to": "U1", "layer": "Q.Cu"}),
        )
        .await;
    assert_eq!(error["code"], "invalid_argument", "{error}");
    assert!(
        error["message"].as_str().unwrap().contains("Q.Cu"),
        "{error}"
    );

    // A point out of range.
    let error = mcp
        .err("measure", json!({"from": [1e9, 0.0], "to": "U1"}))
        .await;
    assert_eq!(error["code"], "invalid_argument", "{error}");
    server.shutdown().await;
}

#[tokio::test]
async fn board_outline_pic_programmer_over_mcp() {
    let dir = scratch("board_outline_pic_programmer_over_mcp");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let result = mcp.ok("board_outline", json!({})).await;
    assert_eq!(result["frame"], json!({"origin": "page", "y_up": false}));
    assert!(result["revision"].is_u64());
    assert_eq!(result["outlines"].as_array().unwrap().len(), 1, "{result}");
    assert!(close(&result["tolerance_mm"], 0.005));
    assert!(
        result["bbox_mm"]["x_max"].as_f64().unwrap() > result["bbox_mm"]["x_min"].as_f64().unwrap()
    );
    let default_holes = result["holes"].as_array().unwrap().len();

    let framed = mcp
        .ok(
            "board_outline",
            json!({"include": ["pth", "via"], "limit": 10000, "tolerance_mm": 0.05,
                   "frame": {"origin": "aux", "y_up": true}}),
        )
        .await;
    assert!(close(&framed["tolerance_mm"], 0.05));
    assert!(
        framed["holes"].as_array().unwrap().len() > default_holes,
        "{framed}"
    );
    let (page_min, framed_min) = (
        result["bbox_mm"]["x_min"].as_f64().unwrap(),
        framed["bbox_mm"]["x_min"].as_f64().unwrap(),
    );
    assert!((page_min - AUX.0 - framed_min).abs() < 1e-6);
    server.shutdown().await;
}

#[tokio::test]
async fn board_outline_limit_over_max_is_invalid() {
    let dir = scratch("board_outline_limit_over_max_is_invalid");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let error = mcp.err("board_outline", json!({"limit": 10001})).await;
    assert_eq!(error["code"], "invalid_argument", "{error}");
    let error = mcp.err("board_outline", json!({"include": ["npth"]})).await;
    assert_eq!(error["code"], "invalid_argument", "{error}");
    assert!(
        error["message"].as_str().unwrap().contains("npth"),
        "{error}"
    );
    let error = mcp.err("board_outline", json!({"tolerance_mm": 0.0})).await;
    assert_eq!(error["code"], "invalid_argument", "{error}");
    server.shutdown().await;
}

#[tokio::test]
async fn a_point_origin_off_the_board_is_invalid() {
    let dir = scratch("a_point_origin_off_the_board_is_invalid");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    for origin in [json!([1e305, 0.0]), json!([0.0, -3000.0])] {
        let error = mcp
            .err("list_footprints", json!({"frame": {"origin": origin}}))
            .await;
        assert_eq!(error["code"], "invalid_argument", "{origin}: {error}");
    }
    let (text, failed) = mcp
        .call(
            "render_png",
            json!({"px": 32, "frame": {"origin": [1e305, 0.0]}}),
        )
        .await;
    assert!(failed, "{text}");
    let error: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(error["code"], "invalid_argument", "{error}");
    server.shutdown().await;
}

/// Every command an older client knows, sent without a frame, answers with the same text it
/// did before frames and the query commands came. `get_item` and `board_summary` gain fields
/// of their own, so their answers are compared without them. Set `LEADFRAME_BLESS=1` to write the expected answers.
#[tokio::test]
async fn old_clients_unchanged() {
    let dir = scratch("old_clients_unchanged");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    let root = dir.join("project").canonicalize().unwrap();
    let root = root.to_str().unwrap();

    let u3 = mcp.ok("get_item", json!({"id": "U3"})).await;
    let pad = u3["footprint"]["pads"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let steps: Vec<(&str, Value)> = vec![
        ("open_board", json!({"path": BOARD})),
        ("list_open", json!({})),
        ("board_summary", json!({})),
        ("list_footprints", json!({})),
        ("list_footprints", json!({"filter": "u"})),
        ("get_item", json!({"id": "U3"})),
        ("get_item", json!({"id": pad})),
        ("get_item", json!({"id": "X99"})),
        (
            "move_footprint",
            json!({"id": "U3", "x": 120.5, "y": 80.25}),
        ),
        ("move_footprint", json!({"id": "U3", "x": 3000.0, "y": 0.0})),
        ("rotate_footprint", json!({"id": "U3", "angle": 45.0})),
        (
            "batch",
            json!({"commands": [
                {"command": "move_footprint", "id": "R1", "x": 100.0, "y": 90.0},
                {"command": "rotate_footprint", "id": "R1", "angle": -90.0}
            ]}),
        ),
        ("undo", json!({})),
        ("redo", json!({})),
        ("list_footprints", json!({"filter": "R1"})),
        ("save", json!({})),
        ("render_png", json!({"px": 64})),
        (
            "render_png",
            json!({"px": 64, "center": [100.0, 100.0], "width_mm": 20.0}),
        ),
    ];
    let mut answers = Vec::new();
    for (tool, arguments) in steps {
        let (text, error) = mcp.call(tool, arguments.clone()).await;
        if tool == "render_png" && error && text.contains("no graphics adapter") {
            println!("skipping render_png: {text}");
            continue;
        }
        let mut text = text.replace(root, "$ROOT");
        if tool == "get_item" && !error {
            let mut value: Value = serde_json::from_str(&text).unwrap();
            for key in [
                "geometry",
                "properties",
                "approximate",
                "net_classes",
                "copper_layers",
                "padstack",
            ] {
                value.as_object_mut().unwrap().remove(key);
            }
            if let Some(footprint) = value.get_mut("footprint") {
                footprint.as_object_mut().unwrap().remove("models");
            }
            text = value.to_string();
        }
        if tool == "board_summary" && !error {
            let mut value: Value = serde_json::from_str(&text).unwrap();
            value.as_object_mut().unwrap().remove("unconnected");
            text = value.to_string();
        }
        answers.push(json!({"tool": tool, "arguments": arguments, "text": text}));
    }
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/old_clients.json");
    if std::env::var("LEADFRAME_BLESS").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        let mut text = serde_json::to_string_pretty(&answers).unwrap();
        text.push('\n');
        std::fs::write(&golden, text).unwrap();
    }
    let expected: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(&golden).unwrap()).unwrap();
    for answer in &answers {
        let want = expected
            .iter()
            .find(|e| e["tool"] == answer["tool"] && e["arguments"] == answer["arguments"])
            .unwrap_or_else(|| panic!("no expected answer for {answer}"));
        assert_eq!(
            answer["text"].as_str().unwrap(),
            want["text"].as_str().unwrap(),
            "{} {}",
            answer["tool"],
            answer["arguments"]
        );
    }
    server.shutdown().await;
}

#[tokio::test]
async fn find_items_right_after_open_sees_an_early_move() {
    let dir = scratch("find_items_right_after_open_sees_an_early_move");
    let server = start(&dir).await;
    let mut mcp = Mcp::open(server.local_addr()).await;
    // Sent at once, likely before the query index is built: the move waits for nothing, and
    // the query that follows sees it.
    let moved = mcp
        .ok("move_footprint", json!({"id": "U3", "x": 20.0, "y": 20.0}))
        .await;
    let u3 = moved["changed"][0]["id"].clone();
    let near = json!({"kinds": ["footprint"],
        "area": {"center": {"x": 20.0, "y": 20.0}, "radius": 1.0}});
    let found = mcp.ok("find_items", near).await;
    let ids: Vec<&Value> = found["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["id"])
        .collect();
    assert_eq!(ids, [&u3], "{found}");
    server.shutdown().await;
}
