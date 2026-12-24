// Ported from KiCad: none (tests of Leadframe's MCP interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `libraries` tool over MCP, against tables in `target/tmp/`. This file holds one test and
//! sets `KICAD_CONFIG_HOME` before the server starts, so the process-wide libraries never read
//! the developer's own KiCad settings.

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

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-mcp-libraries")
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

#[tokio::test]
async fn the_libraries_tool_lists_the_libraries() {
    let dir = scratch("lists");
    let config_home = dir.join("kicad-config");
    std::fs::create_dir_all(config_home.join("11.0")).unwrap();
    // SAFETY: this binary has one test, and nothing has started a thread that reads the
    // environment yet.
    unsafe {
        std::env::set_var("KICAD_CONFIG_HOME", &config_home);
        std::env::set_var("PATH", "");
        // No KiCad, even on a machine that has one where its installer puts it.
        std::env::set_var("KICAD11_FOOTPRINT_DIR", dir.join("no-kicad/footprints"));
        std::env::set_var("KICAD11_TEMPLATE_DIR", dir.join("no-kicad/template"));
    }
    std::fs::write(
        dir.join("project/fp-lib-table"),
        "(fp_lib_table\n\t(version 7)\n\t(lib (name \"Mine\") (type \"KiCad\") (uri \"${KIPRJMOD}/mine.pretty\") (options \"\") (descr \"\"))\n\t(lib (name \"Here\") (type \"KiCad\") (uri \"${KIPRJMOD}/here.pretty\") (options \"\") (descr \"\"))\n)\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("project/here.pretty")).unwrap();
    std::fs::write(
        dir.join("project/here.pretty/R_0603.kicad_mod"),
        "(footprint \"R_0603\"\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(layer \"F.Cu\")\n\t(descr \"a resistor\")\n\t(tags \"resistor\")\n\t(pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\"))\n)\n",
    )
    .unwrap();
    let server: Server = lf_server::start(Config {
        root: dir.join("project"),
        bind: "127.0.0.1:0".parse().unwrap(),
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
        preload_libraries: true,
    })
    .await
    .unwrap();
    let addr = server.local_addr();

    let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "t", "version": "1.0"}}});
    let (session, _) = post(addr, None, &init).await;
    let session = session.expect("a session id");
    post(
        addr,
        Some(&session),
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await;
    let call = |id: u64, name: &str, arguments: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}})
    };
    let (_, opened) = post(
        addr,
        Some(&session),
        &call(
            1,
            "open_board",
            json!({"path": format!("{DEMO}.kicad_pcb")}),
        ),
    )
    .await;
    assert_eq!(opened["result"]["isError"], false, "{opened}");

    let (_, listed) = post(
        addr,
        Some(&session),
        &call(2, "libraries", json!({"action": "list_libraries"})),
    )
    .await;
    assert_eq!(listed["result"]["isError"], false, "{listed}");
    let rows = listed["result"]["structuredContent"]["libraries"]
        .as_array()
        .unwrap();
    // No global table and no stock table: only the project's rows.
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["name"], "Mine");
    assert_eq!(rows[0]["scope"], "project");
    assert_eq!(rows[0]["loads"], false);
    assert!(
        rows[0]["error"].as_str().unwrap().contains("mine.pretty"),
        "{rows:?}"
    );
    assert_eq!(rows[1]["name"], "Here");
    assert_eq!(rows[1]["loads"], true);

    // Opening the board started reading the catalog; the search finds what it read, or waits.
    let (_, found) = post(
        addr,
        Some(&session),
        &call(
            3,
            "libraries",
            json!({"action": "search_footprints", "query": "0603"}),
        ),
    )
    .await;
    assert_eq!(found["result"]["isError"], false, "{found}");
    let result = &found["result"]["structuredContent"];
    assert_eq!(result["total"], 1, "{result}");
    assert_eq!(result["truncated"], false);
    assert_eq!(result["items"][0]["lib_id"], "Here:R_0603");
    assert_eq!(result["items"][0]["keywords"], "resistor");
    server.shutdown().await;
}
