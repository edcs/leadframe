// Ported from KiCad: none (acceptance test of Leadframe's footprint libraries, KiCad as the oracle)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! An agent builds a board from the footprint library over MCP, on a copy of a small two-layer
//! corpus board in `target/tmp/` whose footprints it deletes first: it lists the libraries,
//! searches for and places twelve footprints, gives them references and nets with
//! `set_properties`, joins two with tracks and a via, runs `exchange_footprints` in update mode
//! and saves. KiCad's `kicad-cli pcb drc` then reads the saved file without a parse error.
//!
//! The library is KiCad's stock one or the folder `LEADFRAME_FOOTPRINT_DIR` names (see
//! `lf_conformance::footprints`); without either the test prints a message and skips. The server
//! reads its libraries from the process environment, so this file holds one test and sets the
//! variables before the server starts: KiCad's settings directory is a folder in `target/tmp/`,
//! never the developer's own. The DRC step needs `kicad-cli` and is skipped without one, unless
//! `LEADFRAME_REQUIRE_ORACLE` is set.

use std::path::{Path, PathBuf};
use std::process::Command;

use axum::body::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use lf_conformance::footprints::harness_libraries;
use lf_conformance::oracle::{
    REQUIRE_ORACLE_VAR, cli_version, find_cli_from_env, require_oracle_from_env,
};
use lf_server::{Config, Server};
use serde_json::{Value, json};

const DEMO: &str = "ecc83";
const STEM: &str = "ecc83-pp";
const BOARD: &str = "ecc83-pp.kicad_pcb";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-libraries-acceptance")
        .join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(dir.join("project")).unwrap();
    let demo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos")
        .join(DEMO);
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("{STEM}.{ext}");
        std::fs::copy(demo.join(&file), dir.join("project").join(&file)).unwrap();
    }
    dir
}

/// An MCP client with an initialised session.
struct Agent<'a> {
    server: &'a Server,
    session: String,
    id: u64,
}

impl<'a> Agent<'a> {
    async fn connect(server: &'a Server) -> Agent<'a> {
        let (session, reply) = post(
            server,
            None,
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "libraries-acceptance", "version": "1.0"}}}),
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
        Agent {
            server,
            session,
            id: 1,
        }
    }

    /// Calls a tool and returns its whole result.
    async fn raw(&mut self, tool: &str, arguments: Value) -> Value {
        self.id += 1;
        let (_, reply) = post(
            self.server,
            Some(&self.session),
            json!({"jsonrpc": "2.0", "id": self.id, "method": "tools/call",
                   "params": {"name": tool, "arguments": arguments}}),
        )
        .await;
        reply["result"].clone()
    }

    /// Calls a tool that must succeed and returns its structured content.
    async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.raw(tool, arguments).await;
        assert_eq!(result["isError"], false, "{tool}: {result}");
        result["structuredContent"].clone()
    }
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

fn mm(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().unwrap(),
        Value::String(s) => s.parse().unwrap(),
        other => panic!("not a length: {other}"),
    }
}

/// The twelve footprints: the query an agent types, the footprint it wants and the reference it
/// gives it.
const PARTS: [(&str, &str, &str); 12] = [
    ("R_0603", "Resistor_SMD:R_0603_1608Metric", "R1"),
    ("R_0603", "Resistor_SMD:R_0603_1608Metric", "R2"),
    ("R_0805", "Resistor_SMD:R_0805_2012Metric", "R3"),
    ("C_0603", "Capacitor_SMD:C_0603_1608Metric", "C1"),
    ("C_0603", "Capacitor_SMD:C_0603_1608Metric", "C2"),
    ("C_0805", "Capacitor_SMD:C_0805_2012Metric", "C3"),
    (
        "SOIC-8 3.9x4.9",
        "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
        "U1",
    ),
    (
        "PinHeader_1x04 2.54 vertical",
        "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical",
        "J1",
    ),
    ("LED_0603", "LED_SMD:LED_0603_1608Metric", "D1"),
    ("LED_0805", "LED_SMD:LED_0805_2012Metric", "D2"),
    (
        "Crystal SMD 3225-4Pin",
        "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm",
        "Y1",
    ),
    ("R_1206", "Resistor_SMD:R_1206_3216Metric", "R4"),
];

#[tokio::test]
async fn an_agent_populates_a_board_from_the_library() {
    let libraries = match harness_libraries() {
        Ok(libraries) => libraries,
        Err(why) => {
            assert!(
                !require_oracle_from_env(),
                "no footprint library and {REQUIRE_ORACLE_VAR} is set: {why}"
            );
            println!("skipped: {why}");
            return;
        }
    };
    let dir = scratch("an_agent_populates_a_board_from_the_library");
    let config_home = dir.join("kicad-config");
    std::fs::create_dir_all(config_home.join("11.0")).unwrap();
    let config = libraries.config();
    // SAFETY: this binary has one test, and nothing has started a thread that reads the
    // environment yet.
    unsafe {
        std::env::set_var("KICAD_CONFIG_HOME", &config_home);
        std::env::set_var(
            "KICAD11_FOOTPRINT_DIR",
            config.install_footprint_dir.as_ref().unwrap(),
        );
        std::env::set_var(
            "KICAD11_TEMPLATE_DIR",
            config.template_dir.as_ref().unwrap(),
        );
    }
    let server = lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
        preload_libraries: true,
    })
    .await
    .unwrap();
    let mut agent = Agent::connect(&server).await;

    let opened = agent.call("open_board", json!({"path": BOARD})).await;
    assert_eq!(opened["lossless_save"], true, "{opened}");

    // Clear the board's footprints.
    let existing = agent.call("list_footprints", json!({})).await;
    let ids: Vec<Value> = existing["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].clone())
        .collect();
    assert!(!ids.is_empty());
    agent.call("delete_items", json!({"ids": ids})).await;
    let none = agent.call("list_footprints", json!({})).await;
    assert!(none["footprints"].as_array().unwrap().is_empty(), "{none}");
    let summary = agent.call("board_summary", json!({})).await;
    let outline = &summary["outline_bbox_mm"];
    let (x0, y0) = (mm(&outline["x_min"]) + 10.0, mm(&outline["y_min"]) + 10.0);

    let listed = agent
        .call("libraries", json!({"action": "list_libraries"}))
        .await;
    let rows = listed["libraries"].as_array().unwrap();
    for name in [
        "Resistor_SMD",
        "Capacitor_SMD",
        "Package_SO",
        "Connector_PinHeader_2.54mm",
        "LED_SMD",
        "Crystal",
    ] {
        let row = rows
            .iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("no library {name} in {listed}"));
        assert_eq!(row["loads"], true, "{row}");
    }

    // Search for each footprint and place it.
    let mut placed = Vec::new();
    for (i, (query, lib_id, reference)) in PARTS.iter().enumerate() {
        let found = agent
            .call(
                "libraries",
                json!({"action": "search_footprints", "query": query, "limit": 100}),
            )
            .await;
        let items = found["items"].as_array().unwrap();
        assert!(
            items.iter().any(|item| item["lib_id"] == *lib_id),
            "{query} didn't find {lib_id}: {found}"
        );
        let (library, name) = lib_id.split_once(':').unwrap();
        let (x, y) = (x0 + 15.0 * (i % 4) as f64, y0 + 15.0 * (i / 4) as f64);
        let result = agent
            .call(
                "libraries",
                json!({"action": "place_footprint", "library": library, "name": name,
                       "x": x, "y": y}),
            )
            .await;
        let id = result["added"][0].as_str().unwrap().to_string();
        agent
            .call(
                "set_properties",
                json!({"ids": [id], "properties": {"Reference": reference}}),
            )
            .await;
        placed.push(id);
    }

    // Two nets on the two 0603 resistors' pads, joined by tracks and a via.
    let pad_of = |detail: &Value, number: &str| -> (String, f64, f64) {
        let pad = detail["footprint"]["pads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["number"] == number)
            .unwrap_or_else(|| panic!("no pad {number} in {detail}"))
            .clone();
        (
            pad["id"].as_str().unwrap().to_string(),
            mm(&pad["position_mm"]["x"]),
            mm(&pad["position_mm"]["y"]),
        )
    };
    let r1 = agent.call("get_item", json!({"id": placed[0]})).await;
    let r2 = agent.call("get_item", json!({"id": placed[1]})).await;
    let (a, ax, ay) = pad_of(&r1, "2");
    let (b, bx, by) = pad_of(&r2, "1");
    for pad in [&a, &b] {
        agent
            .call(
                "set_properties",
                json!({"ids": [pad], "properties": {"Net": "LINK"}, "create_nets": true}),
            )
            .await;
    }
    let mid = ((ax + bx) / 2.0, (ay + by) / 2.0);
    let track = |layer: &str, (sx, sy): (f64, f64), (ex, ey): (f64, f64)| {
        json!({"kind": "track", "properties": {
            "Start X": sx, "Start Y": sy, "End X": ex, "End Y": ey, "Layer": layer,
            "Net": "LINK"}})
    };
    let added = agent
        .call(
            "add_items",
            json!({"items": [
                track("F.Cu", (ax, ay), mid),
                {"kind": "via", "properties": {
                    "Position X": mid.0, "Position Y": mid.1, "Net": "LINK"}},
                track("B.Cu", mid, (bx, by)),
            ]}),
        )
        .await;
    assert_eq!(added["added"].as_array().unwrap().len(), 3, "{added}");

    // Update every footprint from the library: each finds its own library footprint.
    let exchanged = agent
        .call(
            "libraries",
            json!({"action": "exchange_footprints", "mode": "update", "match": {"all": true}}),
        )
        .await;
    let reports = exchanged["footprints"].as_array().unwrap();
    assert_eq!(reports.len(), PARTS.len(), "{exchanged}");
    assert!(
        reports.iter().all(|r| r["status"] != "not_found"),
        "{exchanged}"
    );

    // Every footprint is still there with its reference, and the pad nets survived the update.
    let after = agent.call("list_footprints", json!({})).await;
    let list = after["footprints"].as_array().unwrap();
    assert_eq!(list.len(), PARTS.len(), "{after}");
    for (_, lib_id, reference) in PARTS {
        let f = list
            .iter()
            .find(|f| f["reference"] == reference)
            .unwrap_or_else(|| panic!("no {reference} in {after}"));
        assert_eq!(f["lib_id"], lib_id, "{f}");
    }
    let r1 = agent.call("get_item", json!({"id": "R1"})).await;
    assert_eq!(pad_of(&r1, "2").0, a);
    let pad = agent.call("get_item", json!({"id": a})).await;
    assert_eq!(pad["pad"]["net"], "LINK", "{pad}");

    agent.call("save", json!({})).await;
    server.shutdown().await;

    let saved_path = dir.join("project").join(BOARD);
    let saved = std::fs::read_to_string(&saved_path).unwrap();
    for (_, lib_id, reference) in PARTS {
        assert!(saved.contains(&format!("\"{lib_id}\"")), "{lib_id}");
        assert!(
            saved.contains(&format!("(property \"Reference\" \"{reference}\"")),
            "{reference}"
        );
    }

    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!(
            "skipped the DRC step: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)"
        );
        return;
    };
    println!("oracle: {}", cli_version(&cli).unwrap());
    // kicad-cli reads it: a parse failure is a nonzero exit and no report. Violations are fine.
    let report = dir.join("drc.rpt");
    let drc = Command::new(&cli)
        .args(["pcb", "drc", "--output"])
        .arg(&report)
        .arg(&saved_path)
        .env("KICAD_CONFIG_HOME", &config_home)
        .env("TMPDIR", &dir)
        .output()
        .unwrap();
    assert!(
        drc.status.success() && report.is_file(),
        "kicad-cli pcb drc failed ({}): {}{}",
        drc.status,
        String::from_utf8_lossy(&drc.stdout),
        String::from_utf8_lossy(&drc.stderr)
    );
    println!("{}", String::from_utf8_lossy(&drc.stdout).trim());
}
