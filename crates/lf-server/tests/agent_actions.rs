// Ported from KiCad: none (acceptance test of Leadframe's edit actions and board-wide tools, KiCad as the oracle)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! An agent lays out and tidies a board over MCP with the grouped tools, on a copy of a corpus
//! board in `target/tmp/`: it turns and lines up footprints, duplicates one, groups two and
//! pastes a copy of the group, runs the cleanup as a dry run and then for real, renames a net,
//! undoes the rename and saves. KiCad's `kicad-cli pcb drc` then reads the saved file without
//! a parse error. Violations are fine: the check is that KiCad reads the file.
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

const DEMO: &str = "pic_programmer";
const BOARD: &str = "pic_programmer.kicad_pcb";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-agent-actions")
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
                "clientInfo": {"name": "agent-actions", "version": "1.0"}}}),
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

    /// Calls a tool that must succeed and returns its structured content.
    async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.id += 1;
        let (_, reply) = post(
            self.server,
            Some(&self.session),
            json!({"jsonrpc": "2.0", "id": self.id, "method": "tools/call",
                   "params": {"name": tool, "arguments": arguments}}),
        )
        .await;
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{tool}: {result}");
        result["structuredContent"].clone()
    }

    /// Calls a tool that must fail and returns its error text.
    async fn refused(&mut self, tool: &str, arguments: Value) -> String {
        self.id += 1;
        let (_, reply) = post(
            self.server,
            Some(&self.session),
            json!({"jsonrpc": "2.0", "id": self.id, "method": "tools/call",
                   "params": {"name": tool, "arguments": arguments}}),
        )
        .await;
        let result = &reply["result"];
        assert_eq!(result["isError"], true, "{tool}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    /// A footprint from `list_footprints`, by reference.
    async fn footprint(&mut self, reference: &str) -> Value {
        let list = self.call("list_footprints", json!({})).await;
        list["footprints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["reference"] == reference)
            .unwrap_or_else(|| panic!("no {reference}"))
            .clone()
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

fn revision(content: &Value) -> u64 {
    content["revision"]
        .as_u64()
        .unwrap_or_else(|| panic!("no revision in {content}"))
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {value}"))
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn an_agent_lays_out_and_tidies_a_board() {
    let dir = scratch("an_agent_lays_out_and_tidies_a_board");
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

    // Turn two resistors from 180 to 270 degrees, about their middle snapped to a 0.1 mm grid,
    // then line their tops up.
    let turned = agent
        .call(
            "transform_items",
            json!({"action": "rotate_items", "ids": ["R20", "R21"], "angle": 90, "grid": 0.1}),
        )
        .await;
    assert_eq!(revision(&turned), 1, "{turned}");
    let r20 = agent.footprint("R20").await;
    assert_eq!(r20["rotation_deg"], -90.0, "{r20}");
    let aligned = agent
        .call(
            "arrange_items",
            json!({"action": "align_items", "ids": ["R20", "R21"], "to": "top"}),
        )
        .await;
    assert_eq!(revision(&aligned), 2, "{aligned}");
    let (r20, r21) = (agent.footprint("R20").await, agent.footprint("R21").await);
    assert_eq!(
        r20["position_mm"]["y"], r21["position_mm"]["y"],
        "{r20} {r21}"
    );

    // A copy of R21 beside it.
    let duplicated = agent
        .call(
            "duplicate_items",
            json!({"action": "duplicate_items", "ids": ["R21"], "dx": 5.08, "dy": 0}),
        )
        .await;
    assert_eq!(revision(&duplicated), 3, "{duplicated}");
    let copy = strings(&duplicated["added"]);
    assert_eq!(copy.len(), 1, "{duplicated}");
    let item = agent.call("get_item", json!({"id": copy[0]})).await;
    assert_eq!(item["footprint"]["reference"], "R21", "{item}");

    // Group the pair, copy the group and paste it lower down. R21 has a twin now, so the pair
    // goes by UUID.
    let grouped = agent
        .call(
            "group_items",
            json!({"action": "group_items", "ids": [r20["id"], r21["id"]], "name": "Pair"}),
        )
        .await;
    assert_eq!(revision(&grouped), 4, "{grouped}");
    let group = grouped["group"].as_str().unwrap().to_string();
    let copied = agent
        .call("clipboard", json!({"action": "copy_items", "ids": [group]}))
        .await;
    let text = copied["text"].as_str().unwrap().to_string();
    assert!(text.contains("(group \"Pair\""), "{text}");
    let (x, y) = (
        r20["position_mm"]["x"].as_f64().unwrap(),
        r20["position_mm"]["y"].as_f64().unwrap() + 20.0,
    );
    let pasted = agent
        .call(
            "clipboard",
            json!({"action": "paste", "text": text, "x": x, "y": y}),
        )
        .await;
    assert_eq!(revision(&pasted), 5, "{pasted}");
    let added = strings(&pasted["added"]);
    assert_eq!(
        added.len(),
        1,
        "the pasted group holds the copies: {pasted}"
    );
    let pasted_group = agent.call("get_item", json!({"id": added[0]})).await;
    assert_eq!(pasted_group["kind"], "group", "{pasted_group}");
    assert_ne!(added[0], group);

    // The cleanup: the edits so far left the GND fill stale, and Leadframe can't refill it as
    // KiCad would first, so the cleanup is refused until the agent says to use the fill as it
    // is. Then a dry run changes nothing, and the real one runs.
    let refused = agent
        .refused(
            "board_tools",
            json!({"action": "cleanup_tracks_and_vias", "dry_run": true}),
        )
        .await;
    assert!(refused.contains("ignore_zone_fills"), "{refused}");
    let listed = agent
        .call(
            "board_tools",
            json!({"action": "cleanup_tracks_and_vias", "dry_run": true,
                   "ignore_zone_fills": true}),
        )
        .await;
    assert!(listed.get("revision").is_none(), "{listed}");
    let found = listed["items"].as_array().unwrap().len();
    let cleaned = agent
        .call(
            "board_tools",
            json!({"action": "cleanup_tracks_and_vias", "ignore_zone_fills": true}),
        )
        .await;
    let after_cleanup = cleaned["revision"].as_u64().unwrap_or(5);
    if found > 0 {
        assert_eq!(after_cleanup, 6, "{cleaned}");
    }

    // Rename a net, then take the rename back.
    let renamed = agent
        .call(
            "board_tools",
            json!({"action": "rename_net", "net": "VCC", "name": "VCC_MAIN"}),
        )
        .await;
    assert_eq!(revision(&renamed), after_cleanup + 1, "{renamed}");
    let nets = agent
        .call("list_nets", json!({"name_contains": "vcc"}))
        .await;
    let names: Vec<&str> = nets["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"VCC_MAIN") && !names.contains(&"VCC"),
        "{names:?}"
    );
    let undone = agent.call("undo", json!({})).await;
    assert_eq!(revision(&undone), after_cleanup + 2, "{undone}");
    let vcc = agent.call("list_nets", json!({"net": "VCC"})).await;
    assert_eq!(vcc["nets"][0]["name"], "VCC", "{vcc}");

    agent.call("save", json!({})).await;
    server.shutdown().await;

    let saved_path = dir.join("project").join(BOARD);
    let saved = std::fs::read_to_string(&saved_path).unwrap();
    assert!(saved.contains(copy[0].as_str()), "the duplicate is saved");
    assert!(
        saved.contains(added[0].as_str()),
        "the pasted group is saved"
    );
    assert_eq!(saved.matches("(group \"Pair\"").count(), 2);
    assert!(!saved.contains("VCC_MAIN"), "the rename was undone");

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
