// Ported from KiCad: none (acceptance tests of Leadframe against KiCad as the oracle)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end acceptance: a board edited by an agent over MCP and saved is a file KiCad accepts.
//! The browser half of the exit criteria is in `web/e2e`.
//!
//! Needs the oracle, `kicad-cli` (see `lf_conformance::oracle::find_cli`). Without one the test
//! prints a message and passes, unless `LEADFRAME_REQUIRE_ORACLE` is set.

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
