// Ported from KiCad: none (tests of Leadframe's MCP interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The MCP endpoint at `/mcp`, driven over real HTTP against the server on an ephemeral port,
//! with the demo project copied into `target/tmp/`.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use lf_server::mcp_groups::GROUPS;
use lf_server::{Config, Server};
use serde_json::{Value, json};
use tokio::io::AsyncBufReadExt;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

const DEMO: &str = "pic_programmer";
const BOARD: &str = "pic_programmer.kicad_pcb";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-mcp")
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

/// What an HTTP request to `/mcp` came back with.
struct Reply {
    status: u16,
    session: Option<String>,
    body: Value,
}

/// One request to `/mcp`, with the headers a test wants to set.
async fn http(
    addr: SocketAddr,
    method: &str,
    session: Option<&str>,
    origin: Option<&str>,
    body: Option<&Value>,
) -> Reply {
    let client: Client<HttpConnector, Full<Bytes>> =
        Client::builder(TokioExecutor::new()).build_http();
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri(format!("http://{addr}/mcp"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream");
    if let Some(session) = session {
        request = request.header("mcp-session-id", session);
    }
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let response = client
        .request(request.body(Full::new(Bytes::from(body))).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let session = response
        .headers()
        .get("mcp-session-id")
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        session,
        body,
    }
}

/// An MCP client that has completed the handshake.
struct Mcp {
    addr: SocketAddr,
    session: String,
    next: u64,
}

impl Mcp {
    async fn connect(addr: SocketAddr, name: &str) -> Mcp {
        let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": name, "version": "1.0"}
        }});
        let reply = http(addr, "POST", None, None, Some(&init)).await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        let session = reply.session.expect("a session id");
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let reply = http(addr, "POST", Some(&session), None, Some(&note)).await;
        assert_eq!(reply.status, 202);
        Mcp {
            addr,
            session,
            next: 1,
        }
    }

    async fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let request =
            json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params});
        let reply = http(self.addr, "POST", Some(&self.session), None, Some(&request)).await;
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(reply.body["id"], self.next);
        reply.body
    }

    /// A tool call's result object.
    async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let reply = self
            .rpc("tools/call", json!({"name": tool, "arguments": arguments}))
            .await;
        assert!(reply.get("error").is_none(), "{reply}");
        reply["result"].clone()
    }
}

fn text_json(result: &Value) -> Value {
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn mcp_batch_reaches_browser() {
    let dir = scratch("mcp_batch_reaches_browser");
    let server = start(&dir).await;
    let addr = server.local_addr();
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .unwrap();
    ws.send(Message::text(
        json!({"type": "subscribe", "board": BOARD}).to_string(),
    ))
    .await
    .unwrap();
    let snapshot = next_frame(&mut ws).await;
    assert_eq!(snapshot["type"], "snapshot");

    let mut mcp = Mcp::connect(addr, "test-agent").await;
    let list = mcp.call("list_footprints", json!({})).await;
    assert_eq!(list["isError"], false, "{list}");
    let footprints = text_json(&list);
    let reference = footprints["footprints"][0]["reference"].as_str().unwrap();
    let batch = mcp
        .call(
            "batch",
            json!({"commands": [
                {"command": "move_footprint", "id": reference, "x": 100.0, "y": 90.0},
                {"command": "rotate_footprint", "id": reference, "angle": 90.0}
            ]}),
        )
        .await;
    assert_eq!(batch["isError"], false, "{batch}");
    assert_eq!(text_json(&batch)["revision"], 1);
    assert_eq!(batch["structuredContent"]["revision"], 1);

    let change = next_frame(&mut ws).await;
    assert_eq!(change["type"], "change_set", "{change}");
    assert_eq!(change["revision"], 1);
    assert_eq!(
        change["origin"],
        json!({"kind": "agent", "client": "test-agent"})
    );
    // One change set for the whole batch.
    assert!(
        timeout(Duration::from_millis(300), ws.next())
            .await
            .is_err(),
        "a second frame arrived"
    );
    server.shutdown().await;
}

async fn next_frame(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Value {
    loop {
        let message = timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("no frame in time")
            .unwrap()
            .unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

#[tokio::test]
async fn the_tool_list_matches_the_schema_files() {
    let dir = scratch("the_tool_list_matches_the_schema_files");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let reply = mcp.rpc("tools/list", json!({})).await;
    let tools = reply["result"]["tools"].as_array().unwrap().clone();

    let schemas = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/v0");
    let read = |file: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(schemas.join(file)).unwrap()).unwrap()
    };
    let index = read("index.json");
    // The commands a grouped tool lists aren't tools of their own; the groups come last.
    let grouped = |name: &Value| GROUPS.iter().any(|g| g.actions.iter().any(|a| name == a));
    let commands: Vec<&Value> = index["commands"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| !grouped(&c["name"]))
        .collect();
    let groups: Vec<_> = GROUPS.iter().filter(|g| !g.actions.is_empty()).collect();
    assert_eq!(tools.len(), commands.len() + groups.len());
    assert_eq!(commands.len(), 23);
    for (tool, group) in tools[commands.len()..].iter().zip(&groups) {
        assert_eq!(tool["name"], group.name);
        assert_eq!(tool["description"], group.description);
    }
    for (tool, command) in tools.iter().zip(commands) {
        assert_eq!(tool["name"], command["name"]);
        assert_eq!(tool["description"], command["description"]);
        // The file's schema, less the `command` tag the tool's name stands for.
        let mut schema = read(command["schema"].as_str().unwrap());
        schema["properties"]
            .as_object_mut()
            .unwrap()
            .remove("command");
        schema["required"]
            .as_array_mut()
            .unwrap()
            .retain(|r| r != "command");
        assert_eq!(tool["inputSchema"], schema, "{}", tool["name"]);
        let properties = &tool["inputSchema"]["properties"];
        assert!(properties["board"].is_object(), "{}", tool["name"]);
        assert!(
            properties["expected_revision"].is_object(),
            "{}",
            tool["name"]
        );
    }
    assert!(tools.iter().any(|t| t["name"] == "render_png"));
    assert!(tools.iter().any(|t| t["name"] == "describe_properties"));
    assert!(tools.iter().any(|t| t["name"] == "set_properties"));
    assert!(tools.iter().any(|t| t["name"] == "add_items"));
    assert!(tools.iter().any(|t| t["name"] == "delete_items"));
    server.shutdown().await;
}

/// Every tool's description is read on every `tools/list`, so they stay short: the detail
/// lives in `interface/v0.md`.
#[tokio::test]
async fn tool_descriptions_stay_short() {
    let dir = scratch("tool_descriptions_stay_short");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let reply = mcp.rpc("tools/list", json!({})).await;
    let tools = reply["result"]["tools"].as_array().unwrap().clone();
    let mut total = 0;
    for tool in &tools {
        let description = tool["description"].as_str().unwrap();
        assert!(!description.is_empty(), "{}", tool["name"]);
        let chars = description.chars().count();
        assert!(chars <= 600, "{} has {chars} characters", tool["name"]);
        total += description.len();
    }
    assert!(total <= 8192, "the descriptions total {total} bytes");
    server.shutdown().await;
}

/// Every tool's inputSchema is a plain object, with no `oneOf`, `anyOf` or `allOf` at its top,
/// which some clients refuse.
#[tokio::test]
async fn input_schemas_are_plain_objects() {
    let dir = scratch("input_schemas_are_plain_objects");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let reply = mcp.rpc("tools/list", json!({})).await;
    for tool in reply["result"]["tools"].as_array().unwrap() {
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object", "{}", tool["name"]);
        for combinator in ["oneOf", "anyOf", "allOf"] {
            assert!(
                schema.get(combinator).is_none(),
                "{} has {combinator} at the top of its inputSchema",
                tool["name"]
            );
        }
    }
    server.shutdown().await;
}

/// The commands a grouped tool lists aren't tools of their own, and a call by their name is
/// refused as an unknown tool.
#[tokio::test]
async fn grouped_commands_are_not_their_own_tools() {
    let dir = scratch("grouped_commands_are_not_their_own_tools");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let reply = mcp.rpc("tools/list", json!({})).await;
    let names: Vec<String> = reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.iter().any(|n| n == "transform_items"), "{names:?}");
    for action in [
        "move_items",
        "move_items_to",
        "rotate_items",
        "flip_items",
        "mirror_items",
    ] {
        assert!(!names.iter().any(|n| n == action), "{action} is listed");
    }
    assert!(names.iter().any(|n| n == "board_tools"), "{names:?}");
    assert!(
        !names.iter().any(|n| n == "edit_tracks_and_vias"),
        "{names:?}"
    );
    let reply = mcp
        .rpc(
            "tools/call",
            json!({"name": "rotate_items", "arguments": {"ids": ["R21"], "angle": 90}}),
        )
        .await;
    assert_eq!(reply["error"]["code"], -32602, "{reply}");
    server.shutdown().await;
}

/// `transform_items` runs each of its actions as the v0 command of that name, and refuses an
/// action it doesn't have.
#[tokio::test]
async fn transform_items_runs_each_action() {
    let dir = scratch("transform_items_runs_each_action");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let opened = mcp.call("open_board", json!({"path": BOARD})).await;
    assert_eq!(opened["isError"], false, "{opened}");
    let list = text_json(&mcp.call("list_footprints", json!({})).await);
    let r21 = list["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == "R21")
        .unwrap()
        .clone();
    let calls = [
        json!({"action": "move_items", "ids": ["R21"], "dx": 1, "dy": 0}),
        json!({"action": "move_items_to", "ids": ["R21"], "x": 100, "y": 80}),
        json!({"action": "rotate_items", "ids": ["R21"], "angle": 90}),
        json!({"action": "flip_items", "ids": ["R21"], "direction": "top_bottom"}),
        json!({"action": "mirror_items", "ids": ["R21"], "direction": "vertical"}),
    ];
    for (n, arguments) in calls.into_iter().enumerate() {
        let result = mcp.call("transform_items", arguments.clone()).await;
        assert_eq!(result["isError"], false, "{arguments}: {result}");
        let content = &result["structuredContent"];
        // The mirror skips the footprint, so it changes nothing.
        let revision = if n < 4 { n + 1 } else { 4 };
        assert_eq!(content["revision"], revision, "{arguments}: {content}");
        if arguments["action"] == "mirror_items" {
            assert_eq!(content["skipped"], json!([r21["id"]]), "{content}");
        }
    }
    let list = text_json(&mcp.call("list_footprints", json!({})).await);
    let moved = list["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == "R21")
        .unwrap()
        .clone();
    assert_eq!(moved["position_mm"], json!({"x": 100.0, "y": 80.0}));
    assert_eq!(moved["side"], "back");

    let refused = mcp
        .call("transform_items", json!({"action": "save", "force": true}))
        .await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no action"),
        "{refused}"
    );
    server.shutdown().await;
}

/// `clipboard` copies with `copy_items`, which changes nothing, and pastes the text back.
#[tokio::test]
async fn clipboard_copies_and_pastes() {
    let dir = scratch("clipboard_copies_and_pastes");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let opened = mcp.call("open_board", json!({"path": BOARD})).await;
    assert_eq!(opened["isError"], false, "{opened}");
    let copied = mcp
        .call("clipboard", json!({"action": "copy_items", "ids": ["R21"]}))
        .await;
    assert_eq!(copied["isError"], false, "{copied}");
    let text = copied["structuredContent"]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.starts_with("(kicad_pcb"), "{text}");
    let pasted = mcp
        .call(
            "clipboard",
            json!({"action": "paste", "text": text, "x": 100, "y": 80, "references": "keep"}),
        )
        .await;
    assert_eq!(pasted["isError"], false, "{pasted}");
    let content = &pasted["structuredContent"];
    assert_eq!(content["revision"], 1, "{content}");
    assert_eq!(content["added"].as_array().unwrap().len(), 1, "{content}");
    server.shutdown().await;
}

/// Every grouped tool runs one of its actions, each a change of one revision.
#[tokio::test]
async fn every_group_runs_one_of_its_actions() {
    let dir = scratch("every_group_runs_one_of_its_actions");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let opened = mcp.call("open_board", json!({"path": BOARD})).await;
    assert_eq!(opened["isError"], false, "{opened}");
    let copied = mcp
        .call("clipboard", json!({"action": "copy_items", "ids": ["R21"]}))
        .await;
    let text = copied["structuredContent"]["text"].clone();
    let mut revision = 0;
    for group in GROUPS.iter().filter(|g| !g.actions.is_empty()) {
        let arguments = match group.name {
            "transform_items" => json!({"action": "move_items", "ids": ["R21"], "dx": 1, "dy": 0}),
            "arrange_items" => {
                json!({"action": "align_items", "ids": ["R20", "R21"], "to": "left"})
            }
            "duplicate_items" => json!({"action": "duplicate_items", "ids": ["R21"], "dx": 5}),
            "group_items" => json!({"action": "group_items", "ids": ["R20", "R10"]}),
            "clipboard" => json!({"action": "paste", "text": text, "x": 100, "y": 80}),
            "board_tools" => json!({"action": "rename_net", "net": "VCC", "name": "VCC_MAIN"}),
            "board_setup" => json!({"action": "set_board_setup", "page": "text_variables",
                                    "fields": {"variables": [{"name": "REV", "value": "A"}]}}),
            // A read: it makes no revision. `tests/libraries.rs` runs it against fixture tables.
            "libraries" => continue,
            other => panic!("no call for the {other} tool: add one"),
        };
        let result = mcp.call(group.name, arguments.clone()).await;
        assert_eq!(
            result["isError"], false,
            "{}: {arguments}: {result}",
            group.name
        );
        revision += 1;
        assert_eq!(
            result["structuredContent"]["revision"], revision,
            "{}: {result}",
            group.name
        );
    }
    server.shutdown().await;
}

/// `board_setup` runs `new_board`: the files are written, the board opens beside the others,
/// and a copper layer count is its first revision.
#[tokio::test]
async fn board_setup_starts_a_new_board() {
    let dir = scratch("board_setup_starts_a_new_board");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let opened = mcp.call("open_board", json!({"path": BOARD})).await;
    assert_eq!(opened["isError"], false, "{opened}");
    let made = mcp
        .call(
            "board_setup",
            json!({"action": "new_board", "path": "amp/amp.kicad_pcb", "copper_layers": 4}),
        )
        .await;
    assert_eq!(made["isError"], false, "{made}");
    let info = &made["structuredContent"];
    assert_eq!(info["board"], "amp/amp.kicad_pcb", "{info}");
    assert_eq!(info["revision"], 1, "{info}");
    assert_eq!(info["dirty"], true, "{info}");
    assert!(dir.join("project/amp/amp.kicad_pcb").is_file());
    assert!(dir.join("project/amp/amp.kicad_pro").is_file());
    let open = mcp.call("list_open", json!({})).await;
    assert_eq!(
        open["structuredContent"]["boards"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{open}"
    );
    let layers = mcp
        .call(
            "board_setup",
            json!({"board": "amp/amp.kicad_pcb", "action": "get_board_setup",
                   "page": "board_editor_layers"}),
        )
        .await;
    assert_eq!(
        layers["structuredContent"]["fields"]["copper_layers"], 4,
        "{layers}"
    );
    let again = mcp
        .call(
            "board_setup",
            json!({"action": "new_board", "path": "amp/amp.kicad_pcb"}),
        )
        .await;
    assert_eq!(again["isError"], true, "{again}");
    assert_eq!(text_json(&again)["code"], "invalid_argument", "{again}");
    server.shutdown().await;
}

/// `board_tools` runs `edit_tracks_and_vias`, `edit_text_and_graphics`,
/// `cleanup_tracks_and_vias` and `remove_unused_pads`.
#[tokio::test]
async fn board_tools_edits_tracks_and_vias() {
    let dir = scratch("board_tools_edits_tracks_and_vias");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let opened = mcp.call("open_board", json!({"path": BOARD})).await;
    assert_eq!(opened["isError"], false, "{opened}");
    let edited = mcp
        .call(
            "board_tools",
            json!({"action": "edit_tracks_and_vias", "filter": {"net": "VCC", "vias": false},
                   "set": {"track_width": 0.9}}),
        )
        .await;
    assert_eq!(edited["isError"], false, "{edited}");
    let content = &edited["structuredContent"];
    assert_eq!(content["revision"], 1, "{content}");
    assert!(
        !content["changed"].as_array().unwrap().is_empty(),
        "{content}"
    );
    assert_eq!(content["skipped"], json!([]), "{content}");
    let refused = mcp
        .call(
            "board_tools",
            json!({"action": "edit_tracks_and_vias", "set": {"track_width": 0.9}, "ids": []}),
        )
        .await;
    assert_eq!(refused["isError"], true, "{refused}");
    let edited = mcp
        .call(
            "board_tools",
            json!({"action": "edit_text_and_graphics", "filter": {"references": true},
                   "set": {"text_width": 1.1, "text_height": 1.1}}),
        )
        .await;
    assert_eq!(edited["isError"], false, "{edited}");
    let content = &edited["structuredContent"];
    assert_eq!(content["revision"], 2, "{content}");
    assert!(
        !content["changed"].as_array().unwrap().is_empty(),
        "{content}"
    );
    assert!(content["skipped"].is_array(), "{content}");
    // The track edit left the GND fill stale, so the cleanup needs `ignore_zone_fills`.
    let refused = mcp
        .call(
            "board_tools",
            json!({"action": "cleanup_tracks_and_vias", "dry_run": true}),
        )
        .await;
    assert_eq!(refused["isError"], true, "{refused}");
    let listed = mcp
        .call(
            "board_tools",
            json!({"action": "cleanup_tracks_and_vias", "dry_run": true,
                   "ignore_zone_fills": true}),
        )
        .await;
    assert_eq!(listed["isError"], false, "{listed}");
    let content = &listed["structuredContent"];
    assert!(content.get("revision").is_none(), "{content}");
    assert!(content["items"].is_array(), "{content}");
    let set = mcp
        .call(
            "board_tools",
            json!({"action": "remove_unused_pads", "mode": "remove_all"}),
        )
        .await;
    assert_eq!(set["isError"], false, "{set}");
    assert!(set["structuredContent"]["skipped"].is_array(), "{set}");
    server.shutdown().await;
}

#[tokio::test]
async fn the_connectivity_tools_answer_with_structured_content() {
    let dir = scratch("the_connectivity_tools_answer_with_structured_content");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    let reply = mcp.rpc("tools/list", json!({})).await;
    let tools = reply["result"]["tools"].as_array().unwrap().clone();
    let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap().clone();
    let unconnected = tool("list_unconnected");
    for field in ["net", "footprint", "limit", "frame"] {
        assert!(
            unconnected["inputSchema"]["properties"][field].is_object(),
            "{field}"
        );
    }
    let connected = tool("list_connected");
    for field in ["id", "direct", "exclude_zones", "limit"] {
        assert!(
            connected["inputSchema"]["properties"][field].is_object(),
            "{field}"
        );
    }
    assert_eq!(connected["inputSchema"]["required"], json!(["id"]));
    let description = connected["description"].as_str().unwrap();
    assert!(description.contains("across nets"), "{description}");
    assert!(description.contains("doesn't find shorts"), "{description}");

    let opened = mcp.call("open_board", json!({"path": BOARD})).await;
    assert_eq!(opened["isError"], false, "{opened}");
    let result = mcp.call("list_unconnected", json!({"limit": 2})).await;
    assert_eq!(result["isError"], false, "{result}");
    let list = &result["structuredContent"];
    assert_eq!(list, &text_json(&result));
    assert!(list["total"].is_u64(), "{list}");
    assert!(list["items"].as_array().unwrap().len() <= 2);
    let summary = mcp.call("board_summary", json!({})).await;
    assert_eq!(summary["structuredContent"]["unconnected"], list["total"]);

    // A pad by `REF.PAD`: the first footprint's first pad.
    let footprints = mcp.call("list_footprints", json!({})).await;
    let first = &footprints["structuredContent"]["footprints"][0];
    let item = mcp.call("get_item", json!({"id": first["id"]})).await;
    let pad = &item["structuredContent"]["footprint"]["pads"][0];
    let name = format!(
        "{}.{}",
        first["reference"].as_str().unwrap(),
        pad["number"].as_str().unwrap()
    );
    let result = mcp.call("list_connected", json!({"id": name})).await;
    assert_eq!(result["isError"], false, "{result}");
    let list = &result["structuredContent"];
    assert_eq!(list, &text_json(&result));
    assert_eq!(list["id"], pad["id"]);
    assert!(list["total"].is_u64(), "{list}");
    server.shutdown().await;
}

#[tokio::test]
async fn a_foreign_origin_is_refused() {
    let dir = scratch("a_foreign_origin_is_refused");
    let server = start(&dir).await;
    let addr = server.local_addr();
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    for origin in ["http://evil.example", "null", "https://127.0.0.1"] {
        let reply = http(addr, "POST", None, Some(origin), Some(&init)).await;
        assert_eq!(reply.status, 403, "{origin}");
        assert!(reply.session.is_none());
        assert_eq!(
            http(addr, "DELETE", Some("x"), Some(origin), None)
                .await
                .status,
            403
        );
        assert_eq!(
            http(addr, "GET", None, Some(origin), None).await.status,
            403
        );
    }
    // Its own origin, and none, are let in.
    for origin in [Some(format!("http://{addr}")), None] {
        let reply = http(addr, "POST", None, origin.as_deref(), Some(&init)).await;
        assert_eq!(reply.status, 200, "{origin:?}");
    }
    server.shutdown().await;
}

#[tokio::test]
async fn an_api_error_is_a_tool_result_with_is_error() {
    let dir = scratch("an_api_error_is_a_tool_result_with_is_error");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    mcp.call("open_board", json!({"path": BOARD})).await;

    let missing = mcp
        .call("move_footprint", json!({"id": "NOPE99", "x": 1, "y": 2}))
        .await;
    assert_eq!(missing["isError"], true, "{missing}");
    assert_eq!(text_json(&missing)["code"], "not_found");

    let stale = mcp.call("undo", json!({"expected_revision": 7})).await;
    assert_eq!(stale["isError"], true);
    let error = text_json(&stale);
    assert_eq!(error["code"], "revision_mismatch");
    assert_eq!(error["current_revision"], 0);

    let render = mcp.call("render_png", json!({"px": 5000})).await;
    assert_eq!(render["isError"], true);
    assert_eq!(text_json(&render)["code"], "invalid_argument");
    server.shutdown().await;
}

#[tokio::test]
async fn unknown_arguments_are_invalid_not_ignored() {
    let dir = scratch("unknown_arguments_are_invalid_not_ignored");
    let server = start(&dir).await;
    let mut mcp = Mcp::connect(server.local_addr(), "t").await;
    mcp.call("open_board", json!({"path": BOARD})).await;
    for arguments in [
        json!({"expected_revison": 0}),
        json!({"command": "undo"}),
        json!({"commands": [{"command": "move_footprint", "id": "U3", "x": 1, "y": 2, "z": 3}]}),
    ] {
        let tool = if arguments.get("commands").is_some() {
            "batch"
        } else {
            "undo"
        };
        let result = mcp.call(tool, arguments.clone()).await;
        assert_eq!(result["isError"], true, "{arguments}");
        assert_eq!(
            text_json(&result)["code"],
            "invalid_argument",
            "{arguments}"
        );
    }
    // Nothing was applied.
    let summary = mcp.call("board_summary", json!({})).await;
    assert_eq!(text_json(&summary)["revision"], 0);
    server.shutdown().await;
}

#[tokio::test]
async fn protocol_faults_are_json_rpc_errors() {
    let dir = scratch("protocol_faults_are_json_rpc_errors");
    let server = start(&dir).await;
    let addr = server.local_addr();

    // No session yet.
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    assert_eq!(
        http(addr, "POST", None, None, Some(&list)).await.status,
        400
    );
    assert_eq!(
        http(addr, "POST", Some("nope"), None, Some(&list))
            .await
            .status,
        404
    );
    assert_eq!(http(addr, "GET", None, None, None).await.status, 405);

    let mut mcp = Mcp::connect(addr, "t").await;
    let unknown = mcp
        .rpc(
            "tools/call",
            json!({"name": "no_such_tool", "arguments": {}}),
        )
        .await;
    assert_eq!(unknown["error"]["code"], -32602);
    let unknown = mcp.rpc("resources/list", json!({})).await;
    assert_eq!(unknown["error"]["code"], -32601);
    assert_eq!(mcp.rpc("ping", json!({})).await["result"], json!({}));

    // The version is negotiated: an older one is echoed, an unknown one gets the newest.
    let init = |version: &str| {
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": version, "clientInfo": {"name": "x"}}})
    };
    let old = http(addr, "POST", None, None, Some(&init("2024-11-05"))).await;
    assert_eq!(old.body["result"]["protocolVersion"], "2024-11-05");
    let new = http(addr, "POST", None, None, Some(&init("1999-01-01"))).await;
    assert_eq!(new.body["result"]["protocolVersion"], "2025-06-18");

    // Ending the session ends it.
    let session = mcp.session.clone();
    assert_eq!(
        http(addr, "DELETE", Some(&session), None, None)
            .await
            .status,
        200
    );
    assert_eq!(
        http(addr, "POST", Some(&session), None, Some(&list))
            .await
            .status,
        404
    );
    server.shutdown().await;
}

#[tokio::test]
async fn the_bridge_relays_initialize_and_tools_list() {
    let dir = scratch("the_bridge_relays_initialize_and_tools_list");
    let server = start(&dir).await;
    let url = format!("http://{}/mcp", server.local_addr());
    let input = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "stdio-agent", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "list_open", "arguments": {}}}),
    ]
    .iter()
    .map(|m| format!("{m}\n"))
    .collect::<String>();
    let mut output = Vec::new();
    // The relay returns when its input ends: that is how it exits cleanly.
    lf_server::bridge::relay(&url, input.as_bytes(), &mut output)
        .await
        .unwrap();
    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // The notification got no reply, and the session id was kept: tools/list worked.
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "leadframe");
    assert_eq!(lines[1]["id"], 2);
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 31);
    assert_eq!(lines[2]["result"]["isError"], false);

    // A server that isn't there gives the client an error for its request, not silence.
    let mut output = Vec::new();
    lf_server::bridge::relay(
        "http://127.0.0.1:1/mcp",
        &b"{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n"[..],
        &mut output,
    )
    .await
    .unwrap();
    let reply: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(reply["id"], 9);
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("can't reach")
    );
    server.shutdown().await;
}

/// A server that restarted has forgotten the bridge's session: the bridge starts a new one
/// with the client's `initialize` and sends the request again, so the client never sees it.
#[tokio::test]
async fn the_bridge_starts_a_new_session_after_a_restart() {
    let dir = scratch("the_bridge_starts_a_new_session_after_a_restart");
    let server = start(&dir).await;
    let addr = server.local_addr();
    let (mut to_bridge, input) = tokio::io::duplex(1 << 16);
    let (output, from_bridge) = tokio::io::duplex(1 << 20);
    let url = format!("http://{addr}/mcp");
    let bridge = tokio::spawn(async move {
        lf_server::bridge::relay(&url, tokio::io::BufReader::new(input), output).await
    });
    let mut replies = tokio::io::BufReader::new(from_bridge).lines();
    let mut ask = async |message: Value| -> Value {
        use tokio::io::AsyncWriteExt;
        to_bridge
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
        if message.get("id").is_none() {
            return Value::Null;
        }
        let line = timeout(Duration::from_secs(30), replies.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let init = ask(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "stdio-agent", "version": "1"}}}),
    )
    .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "leadframe");
    ask(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    assert!(ask(list.clone()).await["result"]["tools"].is_array());

    server.shutdown().await;
    let server = lf_server::start(Config {
        root: dir.join("project"),
        bind: addr,
        web_dist: dir.join("dist"),
        allow_hosts: Vec::new(),
        preload_libraries: false,
    })
    .await
    .unwrap();

    let again = ask(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "list_open", "arguments": {}}}))
    .await;
    assert_eq!(again["id"], 3, "{again}");
    assert_eq!(again["result"]["isError"], false, "{again}");
    drop(ask);
    drop(to_bridge);
    bridge.await.unwrap().unwrap();
    server.shutdown().await;
}

/// Starts a session as `info` says and returns the origin of the change set that `undo` makes
/// after a move, seen by a browser.
async fn origin_after_move_and_undo(name: &str, client_info: Value) -> (Value, Value) {
    let dir = scratch(name);
    let server = start(&dir).await;
    let addr = server.local_addr();
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .unwrap();
    ws.send(Message::text(
        json!({"type": "subscribe", "board": BOARD}).to_string(),
    ))
    .await
    .unwrap();
    assert_eq!(next_frame(&mut ws).await["type"], "snapshot");

    let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "clientInfo": client_info}});
    let session = http(addr, "POST", None, None, Some(&init))
        .await
        .session
        .unwrap();
    let mut mcp = Mcp {
        addr,
        session,
        next: 0,
    };
    mcp.call("open_board", json!({"path": BOARD})).await;
    mcp.call("move_footprint", json!({"id": "P1", "x": 50, "y": 60}))
        .await;
    let moved = next_frame(&mut ws).await;
    let undone = mcp.call("undo", json!({})).await;
    assert_eq!(undone["isError"], false, "{undone}");
    let undo = next_frame(&mut ws).await;
    assert_eq!(undo["type"], "change_set");
    assert_eq!(undo["revision"], 2);
    server.shutdown().await;
    (moved["origin"].clone(), undo["origin"].clone())
}

#[tokio::test]
async fn undo_over_mcp_is_attributed_to_the_agent() {
    let (moved, undone) = origin_after_move_and_undo(
        "undo_over_mcp_is_attributed_to_the_agent",
        json!({"name": "claude-code", "version": "1"}),
    )
    .await;
    let expected = json!({"kind": "agent", "client": "claude-code"});
    assert_eq!(moved, expected);
    assert_eq!(undone, expected);
}

#[tokio::test]
async fn a_missing_or_blank_client_name_falls_back() {
    let expected = json!({"kind": "agent", "client": "mcp-client"});
    for (i, info) in [json!({}), json!({"name": "  "}), json!({"version": "1"})]
        .into_iter()
        .enumerate()
    {
        let (moved, undone) =
            origin_after_move_and_undo(&format!("a_missing_or_blank_client_name_{i}"), info).await;
        assert_eq!(moved, expected);
        assert_eq!(undone, expected);
    }
}

/// A client name is cut to 64 characters before it goes into change sets.
#[tokio::test]
async fn a_long_client_name_is_cut_short() {
    let long = "x".repeat(10_000);
    let (moved, _) = origin_after_move_and_undo(
        "a_long_client_name_is_cut_short",
        json!({"name": long, "version": "1"}),
    )
    .await;
    assert_eq!(moved["client"], "x".repeat(64));
}

#[tokio::test]
async fn an_unsupported_protocol_version_header_is_refused() {
    let dir = scratch("an_unsupported_protocol_version_header_is_refused");
    let server = start(&dir).await;
    let addr = server.local_addr();
    let mcp = Mcp::connect(addr, "t").await;
    let list = json!({"jsonrpc": "2.0", "id": 5, "method": "tools/list"});
    let client: Client<HttpConnector, Full<Bytes>> =
        Client::builder(TokioExecutor::new()).build_http();
    let status = |version: Option<&'static str>| {
        let mut request = axum::http::Request::builder()
            .method("POST")
            .uri(format!("http://{addr}/mcp"))
            .header("content-type", "application/json")
            .header("mcp-session-id", mcp.session.as_str());
        if let Some(version) = version {
            request = request.header("mcp-protocol-version", version);
        }
        let request = request
            .body(Full::new(Bytes::from(list.to_string())))
            .unwrap();
        let client = client.clone();
        async move { client.request(request).await.unwrap().status().as_u16() }
    };
    assert_eq!(status(None).await, 200, "a missing header is allowed");
    assert_eq!(status(Some("2025-06-18")).await, 200);
    assert_eq!(status(Some("2024-11-05")).await, 200);
    assert_eq!(status(Some("1999-01-01")).await, 400);
    assert_eq!(status(Some("")).await, 400);
    server.shutdown().await;
}

/// A stand-in server that records each request's head and answers `initialize` with an older
/// protocol version, a notification with a 400 and anything else with an empty result.
async fn fake_server() -> (SocketAddr, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let heads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = heads.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut data = Vec::new();
            let (head, body) = loop {
                let mut chunk = [0u8; 4096];
                let n = stream.read(&mut chunk).await.unwrap_or(0);
                data.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&data).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= length {
                        break (head.to_string(), body.to_string());
                    }
                }
                if n == 0 {
                    break (text, String::new());
                }
            };
            seen.lock().unwrap().push(head.to_ascii_lowercase());
            let message: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let (status, extra, reply) = match (message["method"].as_str(), message.get("id")) {
                (Some("initialize"), Some(id)) => (
                    "200 OK",
                    "mcp-session-id: abc\r\n",
                    json!({"jsonrpc": "2.0", "id": id, "result": {"protocolVersion": "2025-03-26"}}),
                ),
                (Some(_), None) => (
                    "400 Bad Request",
                    "",
                    json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32600, "message": "no"}}),
                ),
                (_, id) => (
                    "200 OK",
                    "",
                    json!({"jsonrpc": "2.0", "id": id, "result": {}}),
                ),
            };
            let reply = reply.to_string();
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
        }
    });
    (addr, heads)
}

#[tokio::test]
async fn the_bridge_forwards_the_negotiated_version_and_keeps_notification_errors_off_stdout() {
    let (addr, heads) = fake_server().await;
    let input = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    ]
    .iter()
    .map(|m| format!("{m}\n"))
    .collect::<String>();
    let mut output = Vec::new();
    lf_server::bridge::relay(&format!("http://{addr}/mcp"), input.as_bytes(), &mut output)
        .await
        .unwrap();
    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // The notification's 400 isn't an `id: null` reply on stdout.
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[1]["id"], 2);

    let heads = heads.lock().unwrap().clone();
    assert_eq!(
        heads.len(),
        4,
        "initialize, notification, tools/list, delete"
    );
    assert!(!heads[0].contains("mcp-protocol-version"), "{}", heads[0]);
    for head in &heads[1..] {
        assert!(head.contains("mcp-protocol-version: 2025-03-26"), "{head}");
        assert!(head.contains("mcp-session-id: abc"), "{head}");
    }
    assert!(heads[3].starts_with("delete"), "{}", heads[3]);
}

/// A server that takes the request and never answers gives the client an error for it once
/// the request timeout is up, and the bridge carries on with the next line.
#[tokio::test]
async fn the_bridge_gives_up_on_a_stalled_server() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    // Accepts and reads, but never replies.
    let stalled = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    let input = "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/list\"}\n\
                 {\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"ping\"}\n";
    let mut output = Vec::new();
    let started = std::time::Instant::now();
    timeout(
        Duration::from_secs(20),
        lf_server::bridge::relay_with(
            &format!("http://{addr}/mcp"),
            input.as_bytes(),
            &mut output,
            lf_server::bridge::Timeouts {
                connect: Duration::from_secs(5),
                request: Duration::from_millis(300),
            },
        ),
    )
    .await
    .expect("the bridge didn't hang")
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    for (line, id) in lines.iter().zip([4, 5]) {
        assert_eq!(line["id"], id);
        let message = line["error"]["message"].as_str().unwrap();
        assert!(message.contains("no answer within"), "{message}");
    }
    stalled.abort();
}

/// An address that never completes a connection gives up at the connect timeout. On a network
/// with no route at all the connect fails at once, which the same error covers.
#[tokio::test]
async fn the_bridge_gives_up_on_a_connection_that_never_opens() {
    let mut output = Vec::new();
    let started = std::time::Instant::now();
    timeout(
        Duration::from_secs(20),
        lf_server::bridge::relay_with(
            // TEST-NET-1: reserved, so nothing answers.
            "http://192.0.2.1:4310/mcp",
            &b"{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"ping\"}\n"[..],
            &mut output,
            lf_server::bridge::Timeouts {
                connect: Duration::from_millis(300),
                request: Duration::from_secs(60),
            },
        ),
    )
    .await
    .expect("the bridge didn't hang")
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    let reply: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(reply["id"], 8);
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("can't reach")
    );
}
