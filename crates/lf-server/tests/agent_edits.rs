// Ported from KiCad: none (acceptance test of Leadframe's editing commands, KiCad as the oracle)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! An agent builds and fixes a little board over MCP, on a copy of a small corpus board in
//! `target/tmp/`: it adds two tracks and a via by properties, puts a pad on a new net with
//! `create_nets`, changes a width, deletes a track, undoes the delete and saves. KiCad's
//! `kicad-cli pcb drc` then reads the saved file without a parse error. Violations are fine:
//! the check is that KiCad reads the file.
//!
//! The DRC step needs `kicad-cli` (see `lf_conformance::oracle::find_cli`). Without one it
//! prints a message and skips that step, unless `LEADFRAME_REQUIRE_ORACLE` is set.

use std::path::{Path, PathBuf};
use std::process::Command;

use axum::body::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use lf_conformance::oracle::{
    REQUIRE_ORACLE_VAR, cli_version, find_cli_from_env, require_oracle_from_env,
};
use lf_server::{Config, Server};
use serde_json::{Value, json};

const DEMO: &str = "ecc83";
const STEM: &str = "ecc83-pp";
const BOARD: &str = "ecc83-pp.kicad_pcb";
const NET: &str = "AGENT_NET";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-agent-edits")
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
                "clientInfo": {"name": "agent-edits", "version": "1.0"}}}),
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

    /// Calls a tool that must fail and returns its error.
    async fn refused(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.raw(tool, arguments).await;
        assert_eq!(result["isError"], true, "{tool}: {result}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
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

/// A property's value from a `get_item` result.
fn property<'v>(item: &'v Value, name: &str) -> &'v Value {
    &item["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {item}"))["value"]
}

fn mm(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().unwrap(),
        Value::String(s) => s.parse().unwrap(),
        other => panic!("not a length: {other}"),
    }
}

#[tokio::test]
async fn an_agent_builds_and_fixes_a_little_board() {
    let dir = scratch("an_agent_builds_and_fixes_a_little_board");
    let server = lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
        preload_libraries: false,
    })
    .await
    .unwrap();
    let mut agent = Agent::connect(&server).await;

    let opened = agent.call("open_board", json!({"path": BOARD})).await;
    assert_eq!(opened["lossless_save"], true, "{opened}");
    let summary = agent.call("board_summary", json!({})).await;
    let outline = &summary["outline_bbox_mm"];
    let (x0, y0) = (mm(&outline["x_min"]) + 3.0, mm(&outline["y_min"]) + 3.0);

    // Two tracks and a via, made by properties, with no net yet.
    let track = |sx: f64, sy: f64, ex: f64, ey: f64| {
        json!({"kind": "track", "properties": {
            "Start X": sx, "Start Y": sy, "End X": ex, "End Y": ey, "Layer": "B.Cu"}})
    };
    let added = agent
        .call(
            "add_items",
            json!({"items": [
                track(x0, y0, x0 + 5.0, y0),
                track(x0 + 5.0, y0, x0 + 5.0, y0 + 5.0),
                {"kind": "via", "properties": {"Position X": x0 + 5.0, "Position Y": y0}},
            ]}),
        )
        .await;
    assert_eq!(added["revision"], 1, "{added}");
    let ids: Vec<String> = added["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 3, "{added}");
    let (first, second, via) = (&ids[0], &ids[1], &ids[2]);
    let item = agent.call("get_item", json!({"id": via})).await;
    assert_eq!(item["kind"], "via", "{item}");

    // A pad of an unlocked footprint goes on a new net: refused without `create_nets`.
    let footprints = agent.call("list_footprints", json!({})).await;
    let footprint = footprints["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["locked"] == false)
        .expect("an unlocked footprint")
        .clone();
    let detail = agent.call("get_item", json!({"id": footprint["id"]})).await;
    let pad = detail["footprint"]["pads"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let error = agent
        .refused(
            "set_properties",
            json!({"ids": [pad], "properties": {"Net": NET}}),
        )
        .await;
    assert_eq!(error["code"], "invalid_argument", "{error}");
    let set = agent
        .call(
            "set_properties",
            json!({"ids": [pad], "properties": {"Net": NET}, "create_nets": true}),
        )
        .await;
    assert_eq!(set["nets_added"], json!([NET]), "{set}");
    let pad_item = agent.call("get_item", json!({"id": pad})).await;
    assert_eq!(pad_item["pad"]["net"], NET, "{pad_item}");

    // A wider first track.
    let widened = agent
        .call(
            "set_properties",
            json!({"ids": [first], "properties": {"Width": 0.4}}),
        )
        .await;
    assert_eq!(widened["changed"].as_array().unwrap().len(), 1, "{widened}");
    let item = agent.call("get_item", json!({"id": first})).await;
    assert!((mm(property(&item, "Width")) - 0.4).abs() < 1e-9, "{item}");

    // Delete the second track, then take the delete back.
    let deleted = agent.call("delete_items", json!({"ids": [second]})).await;
    let revision = deleted["revision"].as_u64().unwrap();
    let error = agent.refused("get_item", json!({"id": second})).await;
    assert_eq!(error["code"], "not_found", "{error}");
    let undone = agent.call("undo", json!({})).await;
    assert_eq!(undone["revision"].as_u64().unwrap(), revision + 1);
    agent.call("get_item", json!({"id": second})).await;

    agent.call("save", json!({})).await;
    server.shutdown().await;

    let saved_path = dir.join("project").join(BOARD);
    let saved = std::fs::read_to_string(&saved_path).unwrap();
    assert!(
        saved.contains(&format!("\"{NET}\"")),
        "the new net is saved"
    );
    assert!(saved.contains(first.as_str()) && saved.contains(second.as_str()));
    assert!(saved.contains(via.as_str()));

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
