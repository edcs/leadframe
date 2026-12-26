// Ported from KiCad: none (acceptance test of Leadframe's new boards and board setup, KiCad as the oracle)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! An agent makes a board from nothing over MCP, in a folder in `target/tmp/`: `new_board`
//! with two copper layers; Board Setup for a 1.6 mm FR4 stackup with an ENIG finish and a
//! `Power` net class with 0.5 mm tracks for the nets matching `+*`; twelve footprints searched
//! for and placed from the library (resistors, capacitors, an SOIC, a pin header, LEDs and a
//! crystal), given references and nets with `set_properties`; an outline; every net's pads
//! joined by tracks of its class's width and, on two nets, a pair of vias; then a save.
//!
//! KiCad then checks the files: `kicad-cli pcb drc` reads the board with no parse error and
//! finds no unconnected items, the `.kicad_pro` holds the `Power` class and its pattern, and
//! `kicad-cli pcb upgrade --force` of the board, with its project beside it, writes the same
//! bytes Leadframe saved.
//!
//! The library is KiCad's stock one or the folder `LEADFRAME_FOOTPRINT_DIR` names (see
//! `lf_conformance::footprints`); without either the test prints a message and skips. The server
//! reads its libraries from the process environment, so this file holds one test and sets the
//! variables before the server starts: KiCad's settings directory is a folder in `target/tmp/`,
//! never the developer's own. The KiCad checks need `kicad-cli` and are skipped without one.
//! `LEADFRAME_REQUIRE_ORACLE` turns either skip into a failure.

use std::collections::BTreeMap;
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

const BOARD: &str = "blinky/blinky.kicad_pcb";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-new-board-acceptance")
        .join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(dir.join("project")).unwrap();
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
                "clientInfo": {"name": "new-board-acceptance", "version": "1.0"}}}),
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

    /// A page of Board Setup.
    async fn page(&mut self, page: &str) -> Value {
        let read = self
            .call(
                "board_setup",
                json!({"action": "get_board_setup", "page": page}),
            )
            .await;
        read["fields"].clone()
    }

    /// Changes a page of Board Setup; returns the new revision.
    async fn set_page(&mut self, page: &str, fields: Value) -> u64 {
        let set = self
            .call(
                "board_setup",
                json!({"action": "set_board_setup", "page": page, "fields": fields}),
            )
            .await;
        set["revision"]
            .as_u64()
            .unwrap_or_else(|| panic!("no revision in {set}"))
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

/// The twelve footprints: the query an agent types, the footprint it wants, the reference it
/// gives it and where it goes, in millimetres from the board's top left corner.
///
/// Every net joins two pads that face each other across open board, so a straight track joins
/// them: the two-pad parts sit in rows, each part's pad 2 facing the next one's pad 1, and the
/// crystal and the header sit level with the SOIC's pins 1, 8 and 6.
const PARTS: [(&str, &str, &str, (f64, f64)); 12] = [
    (
        "R_0603",
        "Resistor_SMD:R_0603_1608Metric",
        "R1",
        (10.0, 10.0),
    ),
    (
        "C_0603",
        "Capacitor_SMD:C_0603_1608Metric",
        "C1",
        (18.0, 10.0),
    ),
    (
        "R_0805",
        "Resistor_SMD:R_0805_2012Metric",
        "R2",
        (26.0, 10.0),
    ),
    (
        "C_0805",
        "Capacitor_SMD:C_0805_2012Metric",
        "C2",
        (34.0, 10.0),
    ),
    (
        "LED_0603",
        "LED_SMD:LED_0603_1608Metric",
        "D1",
        (42.0, 10.0),
    ),
    (
        "R_0603",
        "Resistor_SMD:R_0603_1608Metric",
        "R3",
        (50.0, 10.0),
    ),
    (
        "R_1206",
        "Resistor_SMD:R_1206_3216Metric",
        "R4",
        (10.0, 20.0),
    ),
    (
        "C_0603",
        "Capacitor_SMD:C_0603_1608Metric",
        "C3",
        (18.0, 20.0),
    ),
    (
        "LED_0805",
        "LED_SMD:LED_0805_2012Metric",
        "D2",
        (26.0, 20.0),
    ),
    (
        "SOIC-8 3.9x4.9",
        "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm",
        "U1",
        (30.0, 32.0),
    ),
    (
        "PinHeader_1x04 2.54 vertical",
        "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical",
        "J1",
        // Pad 1 level with U1's pin 8, so pad 2 is level with pin 6.
        (40.0, 32.0 - 1.905),
    ),
    (
        "Crystal SMD 3225-4Pin",
        "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm",
        "Y1",
        // Pad 3 (top right) level with U1's pin 1.
        (20.0, 32.0 - 1.905 + 0.8),
    ),
];

/// The nets: a name and the two pads it joins, as `reference.pad`. Nets starting with `+` take
/// the `Power` class through its pattern; the others stay in `Default`.
const NETS: [(&str, &str, &str); 10] = [
    ("+5V", "R1.2", "C1.1"),
    ("+3V3", "C1.2", "R2.1"),
    ("VREF", "R2.2", "C2.1"),
    ("LED_A", "C2.2", "D1.1"),
    ("LED_K", "D1.2", "R3.1"),
    ("+12V", "R4.2", "C3.1"),
    ("GND", "C3.2", "D2.1"),
    ("XTAL1", "Y1.3", "U1.1"),
    ("+VIN", "U1.8", "J1.1"),
    ("DATA", "U1.6", "J1.2"),
];

/// The nets whose tracks drop to B.Cu through a via and come back up through a second.
const VIA_NETS: [&str; 2] = ["+3V3", "VREF"];

/// The width and net of each `(segment ...)` in a saved board.
fn segments(board: &str) -> Vec<(f64, String)> {
    board
        .split("(segment")
        .skip(1)
        .map(|s| {
            let body = &s[..s.find("(uuid").unwrap_or(s.len())];
            let width = body
                .split("(width ")
                .nth(1)
                .and_then(|w| w.split(')').next())
                .unwrap_or_else(|| panic!("a segment with no width: {body}"));
            let net = body
                .split("(net ")
                .nth(1)
                .and_then(|n| n.split(')').next())
                .unwrap_or_else(|| panic!("a segment with no net: {body}"));
            (width.parse().unwrap(), net.trim_matches('"').to_string())
        })
        .collect()
}

#[tokio::test]
async fn an_agent_makes_a_new_board_and_routes_it() {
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
    let dir = scratch("an_agent_makes_a_new_board_and_routes_it");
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

    // A new two-layer board and its project.
    let made = agent
        .call(
            "board_setup",
            json!({"action": "new_board", "path": BOARD, "copper_layers": 2}),
        )
        .await;
    assert_eq!(made["revision"], 1, "{made}");
    assert_eq!(made["project_loaded"], true, "{made}");
    let layers = agent.page("board_editor_layers").await;
    assert_eq!(layers["copper_layers"], 2, "{layers}");

    // The stackup: FR4 between the two copper layers, 1.6 mm in all, with an ENIG finish. The
    // finish is on the Board Finish page, beside Physical Stackup in KiCad's dialog.
    let stackup = agent.page("physical_stackup").await;
    let rows = stackup["layers"].as_array().unwrap();
    let dielectrics: Vec<&Value> = rows
        .iter()
        .filter(|r| r["layer"].as_str().unwrap().starts_with("Dielectric"))
        .collect();
    assert_eq!(dielectrics.len(), 1, "{stackup}");
    let others: f64 = rows
        .iter()
        .filter(|r| !r["layer"].as_str().unwrap().starts_with("Dielectric"))
        .filter_map(|r| r.get("thickness").map(mm))
        .sum();
    let core = ((1.6 - others) * 1e6).round() / 1e6;
    // An Epsilon R of its own, so the step changes the board whatever KiCad's default stackup
    // is, and the saved file shows it was taken.
    let revision = agent
        .set_page(
            "physical_stackup",
            json!({"layers": [{"layer": dielectrics[0]["layer"], "type": "Core",
                               "material": "FR4", "thickness": core, "epsilon_r": 4.6}]}),
        )
        .await;
    assert_eq!(revision, 2, "the stackup step is a revision");
    let stackup = agent.page("physical_stackup").await;
    assert!(
        (mm(&stackup["board_thickness"]) - 1.6).abs() < 1e-9,
        "{stackup}"
    );
    agent
        .set_page("board_finish", json!({"copper_finish": "ENIG"}))
        .await;
    let finish = agent.page("board_finish").await;
    assert_eq!(finish["copper_finish"], "ENIG", "{finish}");

    // The Power class: 0.5 mm tracks for every net whose name starts with `+`. Its other values
    // come from Default.
    let classes = agent.page("net_classes").await;
    let default = classes["classes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "Default")
        .unwrap_or_else(|| panic!("no Default class in {classes}"))
        .clone();
    agent
        .set_page(
            "net_classes",
            json!({"classes": [{"name": "Power", "track_width": 0.5}, default],
                   "patterns": [{"pattern": "+*", "net_class": "Power"}]}),
        )
        .await;
    let classes = agent.page("net_classes").await;
    let width_of: BTreeMap<String, f64> = classes["classes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_string(),
                mm(&c["track_width"]),
            )
        })
        .collect();
    assert_eq!(width_of.get("Power"), Some(&0.5), "{classes}");
    let default_width = width_of["Default"];

    // The outline: a 60 by 40 mm rectangle from (0, 0).
    let corners = [(0.0, 0.0), (60.0, 0.0), (60.0, 40.0), (0.0, 40.0)];
    let outline: Vec<Value> = (0..4)
        .map(|i| {
            let ((sx, sy), (ex, ey)) = (corners[i], corners[(i + 1) % 4]);
            json!({"kind": "shape", "properties": {
                "Start X": sx, "Start Y": sy, "End X": ex, "End Y": ey, "Layer": "Edge.Cuts"}})
        })
        .collect();
    agent.call("add_items", json!({"items": outline})).await;

    // Search for each footprint, place it and give it its reference.
    let mut pads: BTreeMap<String, (String, f64, f64)> = BTreeMap::new();
    for (query, lib_id, reference, (x, y)) in PARTS {
        let found = agent
            .call(
                "libraries",
                json!({"action": "search_footprints", "query": query, "limit": 100}),
            )
            .await;
        let items = found["items"].as_array().unwrap();
        assert!(
            items.iter().any(|item| item["lib_id"] == lib_id),
            "{query} didn't find {lib_id}: {found}"
        );
        let (library, name) = lib_id.split_once(':').unwrap();
        let placed = agent
            .call(
                "libraries",
                json!({"action": "place_footprint", "library": library, "name": name,
                       "x": x, "y": y}),
            )
            .await;
        let id = placed["added"][0].as_str().unwrap().to_string();
        agent
            .call(
                "set_properties",
                json!({"ids": [id], "properties": {"Reference": reference}}),
            )
            .await;
        let detail = agent.call("get_item", json!({"id": id})).await;
        for pad in detail["footprint"]["pads"].as_array().unwrap() {
            pads.insert(
                format!("{reference}.{}", pad["number"].as_str().unwrap()),
                (
                    pad["id"].as_str().unwrap().to_string(),
                    mm(&pad["position_mm"]["x"]),
                    mm(&pad["position_mm"]["y"]),
                ),
            );
        }
    }
    let listed = agent.call("list_footprints", json!({})).await;
    assert_eq!(
        listed["footprints"].as_array().unwrap().len(),
        PARTS.len(),
        "{listed}"
    );

    // The nets, on the pads.
    for (net, a, b) in NETS {
        let ids: Vec<&str> = [a, b].iter().map(|p| pads[*p].0.as_str()).collect();
        agent
            .call(
                "set_properties",
                json!({"ids": ids, "properties": {"Net": net}, "create_nets": true}),
            )
            .await;
    }
    let nets = agent.call("list_nets", json!({})).await;
    for (net, _, _) in NETS {
        let listed = nets["nets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["name"] == net)
            .unwrap_or_else(|| panic!("no net {net} in {nets}"));
        let classes = if net.starts_with('+') {
            json!(["Power", "Default"])
        } else {
            json!(["Default"])
        };
        assert_eq!(listed["classes"], classes, "{listed}");
    }

    // The tracks, each of its class's width: straight from pad to pad, or for the via nets
    // down to B.Cu a third of the way along and back up two thirds of the way. The Power nets'
    // tracks are given no width, so they take their class's, as the router draws them.
    let track = |net: &str, layer: &str, (sx, sy): (f64, f64), (ex, ey): (f64, f64)| {
        let mut properties = json!({
            "Start X": sx, "Start Y": sy, "End X": ex, "End Y": ey, "Layer": layer, "Net": net});
        if !net.starts_with('+') {
            properties["Width"] = json!(default_width);
        }
        json!({"kind": "track", "properties": properties})
    };
    let mut items = Vec::new();
    for (net, a, b) in NETS {
        let ((_, ax, ay), (_, bx, by)) = (&pads[a], &pads[b]);
        let (from, to) = ((*ax, *ay), (*bx, *by));
        if VIA_NETS.contains(&net) {
            let at = |t: f64| (ax + (bx - ax) * t, ay + (by - ay) * t);
            let (v1, v2) = (at(1.0 / 3.0), at(2.0 / 3.0));
            for v in [v1, v2] {
                items.push(json!({"kind": "via", "properties": {
                    "Position X": v.0, "Position Y": v.1, "Net": net}}));
            }
            items.push(track(net, "F.Cu", from, v1));
            items.push(track(net, "B.Cu", v1, v2));
            items.push(track(net, "F.Cu", v2, to));
        } else {
            items.push(track(net, "F.Cu", from, to));
        }
    }
    let added = agent.call("add_items", json!({"items": items})).await;
    assert_eq!(
        added["added"].as_array().unwrap().len(),
        items.len(),
        "{added}"
    );
    assert_eq!(added["shorted"], json!([]), "{added}");

    // Leadframe finds nothing left to connect.
    let summary = agent.call("board_summary", json!({})).await;
    assert_eq!(summary["unconnected"], 0, "{summary}");

    let saved = agent.call("save", json!({})).await;
    assert!(saved.get("project_path").is_some(), "{saved}");
    server.shutdown().await;

    let saved_path = dir.join("project").join(BOARD);
    let project_path = saved_path.with_extension("kicad_pro");
    let board = std::fs::read_to_string(&saved_path).unwrap();
    for (_, lib_id, reference, _) in PARTS {
        assert!(board.contains(&format!("\"{lib_id}\"")), "{lib_id}");
        assert!(
            board.contains(&format!("(property \"Reference\" \"{reference}\"")),
            "{reference}"
        );
    }
    assert!(board.contains("(copper_finish \"ENIG\")"), "the finish");
    assert!(board.contains("(material \"FR4\")"), "the core");
    assert!(board.contains("(epsilon_r 4.6)"), "the core's Epsilon R");
    let vias = board.lines().filter(|l| l.trim() == "(via").count();
    assert_eq!(vias, 2 * VIA_NETS.len(), "the vias");
    let segments = segments(&board);
    assert_eq!(segments.len(), NETS.len() + 2 * VIA_NETS.len());
    for (width, net) in &segments {
        let expected = if net.starts_with('+') {
            0.5
        } else {
            default_width
        };
        assert_eq!(*width, expected, "{net}'s track");
    }

    // The project holds the Power class and its pattern.
    let project: Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).unwrap()).unwrap();
    let settings = &project["net_settings"];
    let power = settings["classes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "Power")
        .unwrap_or_else(|| panic!("no Power class in {settings}"));
    assert_eq!(power["track_width"], 0.5, "{power}");
    assert!(
        settings["netclass_patterns"]
            .as_array()
            .unwrap()
            .contains(&json!({"netclass": "Power", "pattern": "+*"})),
        "{settings}"
    );

    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!(
            "skipped the KiCad checks: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)"
        );
        return;
    };
    println!("oracle: {}", cli_version(&cli).unwrap());

    // KiCad's DRC reads the board, with its project, and finds every net connected: a parse
    // failure is a nonzero exit and no report.
    let report = dir.join("drc.json");
    let drc = Command::new(&cli)
        .args(["pcb", "drc", "--format", "json", "--output"])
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
    let report: Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(
        report["unconnected_items"],
        json!([]),
        "KiCad finds unconnected items: {report}"
    );
    // Nor anything else wrong with the copper: the only violations are warnings that the
    // footprints' libraries aren't in kicad-cli's empty library table.
    let others: Vec<&Value> = report["violations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["type"] != "lib_footprint_issues")
        .collect();
    assert!(others.is_empty(), "KiCad finds violations: {others:?}");

    // KiCad's resave of the board, with its project beside it, is the file Leadframe saved.
    let copy = dir.join("upgrade/blinky.kicad_pcb");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&copy, &board).unwrap();
    std::fs::copy(&project_path, copy.with_extension("kicad_pro")).unwrap();
    let upgrade = Command::new(&cli)
        .args(["pcb", "upgrade", "--force"])
        .arg(&copy)
        .env("KICAD_CONFIG_HOME", &config_home)
        .env("TMPDIR", &dir)
        .output()
        .unwrap();
    assert!(
        upgrade.status.success(),
        "kicad-cli pcb upgrade failed: {}",
        String::from_utf8_lossy(&upgrade.stderr)
    );
    let upgraded = std::fs::read_to_string(&copy).unwrap();
    if upgraded != board {
        let line = upgraded
            .lines()
            .zip(board.lines())
            .position(|(a, b)| a != b)
            .map_or_else(
                || "one is a prefix of the other".to_string(),
                |n| {
                    format!(
                        "line {}: Leadframe {:?}, KiCad {:?}",
                        n + 1,
                        board.lines().nth(n).unwrap(),
                        upgraded.lines().nth(n).unwrap()
                    )
                },
            );
        panic!("KiCad's resave differs from Leadframe's save: {line}");
    }
}
