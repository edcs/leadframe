// Ported from KiCad: none (Leadframe's MCP interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Model Context Protocol endpoint at `/mcp`, so a coding agent can drive a live board.
//!
//! It speaks the small part of Streamable HTTP that tools need: every client message is a
//! `POST` of one JSON-RPC message, and the server answers with one `application/json` body
//! (or `202 Accepted` for a notification). `initialize` starts a session and returns its
//! `Mcp-Session-Id`; every later request carries that header, and `DELETE` ends the session.
//! The server never sends messages of its own, so `GET` (the optional event stream) is `405`.
//!
//! There is one tool per command, built from [`lf_api::schema::commands`], the same source as
//! `schemas/v0/`: the tool is named for the command, described by its doc comment, and takes
//! the command's fields plus an optional `board` and `expected_revision`. The edit actions and
//! board-wide tools are the exception: they are listed as a few grouped tools that take an
//! `action` (see [`crate::mcp_groups`]). Commands run with
//! [`Origin::Agent`], named by the client's `clientInfo.name`. A command that fails is a
//! tool result with `isError` and the [`ApiError`] as JSON text; JSON-RPC errors are for
//! protocol faults only.
//!
//! `/mcp` has the same `Host` check as every route, and refuses an `Origin` that isn't the
//! server's own, as the MCP specification requires against DNS rebinding.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lf_api::schema::{CommandInfo, commands};
use lf_api::{ApiError, Envelope};
use lf_commit::Origin;
use serde_json::{Value, json};

use crate::AppState;
use crate::guard::{forbidden, request_host};
use crate::mcp_groups::{GROUPS, envelope_for, group_listing, group_of, listed_group};
use crate::ws::envelope_from;

/// The protocol versions the server speaks, newest first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// How long a `tools/call` may run before the server answers with an error. The command goes
/// on in its board's session and may still finish; the caller just stops waiting.
const CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// The JSON-RPC error code for a call that ran out of time.
const TIMED_OUT: i64 = -32001;

/// The header that carries the session.
const SESSION: &str = "mcp-session-id";

/// The header that carries the protocol version after `initialize`.
const PROTOCOL: &str = "mcp-protocol-version";

/// Whether the request's protocol version header, if it has one, names a version the server
/// speaks. A request without it is let through, for clients written before the header.
fn protocol_ok(headers: &HeaderMap) -> bool {
    match headers.get(PROTOCOL) {
        None => true,
        Some(v) => v.to_str().is_ok_and(|v| VERSIONS.contains(&v.trim())),
    }
}

fn bad_version() -> Response {
    rpc_failure(
        None,
        -32600,
        "unsupported MCP-Protocol-Version header",
        StatusCode::BAD_REQUEST,
    )
}

/// The most sessions held at once. Starting one more drops the least recently used.
const MAX_SESSIONS: usize = 256;

/// The longest client name kept from `clientInfo.name`, in characters.
pub const MAX_CLIENT_NAME: usize = 64;

/// One open session.
struct Session {
    client: String,
    /// When it was last used, as a count of uses across all sessions.
    used: u64,
}

/// The open MCP sessions: the id of each, and the client's name.
pub struct Sessions {
    open: Mutex<HashMap<String, Session>>,
    clock: AtomicU64,
    max: usize,
}

impl Default for Sessions {
    fn default() -> Sessions {
        Sessions::with_capacity(MAX_SESSIONS)
    }
}

impl Sessions {
    /// A store that holds at most `max` sessions.
    pub fn with_capacity(max: usize) -> Sessions {
        Sessions {
            open: Mutex::new(HashMap::new()),
            clock: AtomicU64::new(0),
            max: max.max(1),
        }
    }

    /// How many sessions are open.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether no session is open.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Opens a session for `client` and returns its id: 128 random bits from the operating
    /// system. When the store is full, the session unused for longest is dropped.
    pub fn start(&self, client: String) -> String {
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            // Without system randomness the id is still unique, just guessable.
            let n = self.tick();
            bytes[..8].copy_from_slice(&n.to_le_bytes());
        }
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let used = self.tick();
        let mut open = self.lock();
        while open.len() >= self.max {
            let Some(oldest) = open
                .iter()
                .min_by_key(|(_, s)| s.used)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            open.remove(&oldest);
        }
        open.insert(id.clone(), Session { client, used });
        id
    }

    /// The client of session `id`, which counts as a use.
    pub fn client(&self, id: &str) -> Option<String> {
        let used = self.tick();
        let mut open = self.lock();
        let session = open.get_mut(id)?;
        session.used = used;
        Some(session.client.clone())
    }

    /// Ends session `id`; whether there was one.
    pub fn end(&self, id: &str) -> bool {
        self.lock().remove(id).is_some()
    }

    fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The tools of their own: one per command a grouped tool doesn't list.
fn tools() -> &'static [CommandInfo] {
    static TOOLS: OnceLock<Vec<CommandInfo>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        commands()
            .into_iter()
            .filter(|c| group_of(&c.name).is_none())
            .collect()
    })
}

/// The grouped tools that have actions, as `tools/list` returns them.
fn group_tools() -> &'static [Value] {
    static GROUPED: OnceLock<Vec<Value>> = OnceLock::new();
    GROUPED.get_or_init(|| {
        GROUPS
            .iter()
            .filter(|g| !g.actions.is_empty())
            .map(group_listing)
            .collect()
    })
}

/// A tool's listing: the command's schema without its `command` tag, which the tool name
/// stands for.
pub fn tool_listing(info: &CommandInfo) -> Value {
    let mut schema = info.input_schema.clone();
    if let Some(properties) = schema["properties"].as_object_mut() {
        properties.remove("command");
    }
    if let Some(required) = schema["required"].as_array_mut() {
        required.retain(|r| r != "command");
    }
    json!({
        "name": info.name,
        "description": info.description,
        "inputSchema": schema,
    })
}

/// Every tool, as `tools/list` returns it: one per command, then the grouped tools.
pub fn tool_list() -> Vec<Value> {
    tools()
        .iter()
        .map(tool_listing)
        .chain(group_tools().iter().cloned())
        .collect()
}

/// The handler for every method at `/mcp`.
pub async fn endpoint(State(state): State<AppState>, request: Request<Body>) -> Response {
    let host = request_host(&request).unwrap_or_default();
    if !state.guard.allows_origin(request.headers(), &host) {
        return forbidden("this server only answers to its own origin");
    }
    let (parts, body) = request.into_parts();
    match parts.method {
        Method::POST => {
            let Ok(body) = axum::body::to_bytes(body, 4 << 20).await else {
                return rpc_failure(
                    None,
                    -32700,
                    "the body can't be read",
                    StatusCode::BAD_REQUEST,
                );
            };
            post(&state, &parts.headers, body).await
        }
        Method::DELETE if !protocol_ok(&parts.headers) => bad_version(),
        Method::DELETE => match session_id(&parts.headers) {
            Some(id) if state.mcp.end(id) => StatusCode::OK.into_response(),
            Some(_) => StatusCode::NOT_FOUND.into_response(),
            None => StatusCode::BAD_REQUEST.into_response(),
        },
        _ => {
            let mut response = StatusCode::METHOD_NOT_ALLOWED.into_response();
            response
                .headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static("POST, DELETE"));
            response
        }
    }
}

fn session_id(headers: &HeaderMap) -> Option<&str> {
    headers.get(SESSION)?.to_str().ok()
}

async fn post(state: &AppState, headers: &HeaderMap, body: Bytes) -> Response {
    let message: Value = match serde_json::from_slice(&body) {
        Ok(message) => message,
        Err(e) => {
            return rpc_failure(
                None,
                -32700,
                &format!("the body isn't JSON: {e}"),
                StatusCode::BAD_REQUEST,
            );
        }
    };
    let Value::Object(message) = message else {
        return rpc_failure(
            None,
            -32600,
            "send one JSON-RPC message at a time",
            StatusCode::BAD_REQUEST,
        );
    };
    let id = message.get("id").cloned();
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // A response from the client, or nonsense: there's nothing to answer.
        return match id {
            Some(_) => StatusCode::ACCEPTED.into_response(),
            None => rpc_failure(None, -32600, "no `method`", StatusCode::BAD_REQUEST),
        };
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    if method == "initialize" {
        let Some(id) = id else {
            return rpc_failure(
                None,
                -32600,
                "initialize needs an `id`",
                StatusCode::BAD_REQUEST,
            );
        };
        return initialize(state, id, &params);
    }

    let client = match session_id(headers) {
        None => {
            return rpc_failure(
                id,
                -32600,
                "no Mcp-Session-Id header; send `initialize` first",
                StatusCode::BAD_REQUEST,
            );
        }
        Some(session) => match state.mcp.client(session) {
            Some(client) => client,
            None => {
                return rpc_failure(
                    id,
                    -32600,
                    "unknown session; send `initialize` again",
                    StatusCode::NOT_FOUND,
                );
            }
        },
    };
    if !protocol_ok(headers) {
        return bad_version();
    }
    let Some(id) = id else {
        // A notification, such as `notifications/initialized`.
        return StatusCode::ACCEPTED.into_response();
    };
    let reply = match method {
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tool_list()})),
        "tools/call" => call(state, &client, &params).await,
        other => Err((-32601, format!("no method {other:?}"))),
    };
    match reply {
        Ok(result) => json_response(json!({"jsonrpc": "2.0", "id": id, "result": result})),
        Err((code, message)) => rpc_failure(Some(id), code, &message, StatusCode::OK),
    }
}

fn initialize(state: &AppState, id: Value, params: &Value) -> Response {
    let wanted = params["protocolVersion"].as_str().unwrap_or_default();
    let version = VERSIONS
        .iter()
        .find(|v| **v == wanted)
        .unwrap_or(&VERSIONS[0]);
    let name = params["clientInfo"]["name"]
        .as_str()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or("mcp-client");
    // The name goes into every change set this client makes; a long one is cut short.
    let name: String = name.chars().take(MAX_CLIENT_NAME).collect();
    let session = state.mcp.start(name);
    let mut response = json_response(json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "leadframe", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Drive a PCB board in the Leadframe server. Start with list_open, \
    or open_board for a .kicad_pcb in the workspace, or board_setup's new_board to start one. Coordinates are millimetres from the page's \
    top-left corner, Y down; pass frame (such as {\"origin\": \"aux\", \"y_up\": true}) to work \
    from the drill/place origin with Y up instead. Angles are degrees, counter-clockwise. Use \
    find_items, list_nets, get_item, measure and board_outline to look things up. Pass expected_revision to refuse a \
    change if someone else edited the board since you looked.",
        },
    }));
    if let Ok(value) = HeaderValue::from_str(&session) {
        response.headers_mut().insert(SESSION, value);
    }
    response
}

/// Runs a `tools/call`. An `Err` is a protocol fault; a command that fails is an `Ok` result
/// with `isError`.
async fn call(state: &AppState, client: &str, params: &Value) -> Result<Value, (i64, String)> {
    let Some(name) = params["name"].as_str() else {
        return Err((-32602, "tools/call needs a tool `name`".into()));
    };
    let grouped = listed_group(name).is_some();
    if !grouped && !tools().iter().any(|t| t.name == name) {
        return Err((-32602, format!("no tool {name:?}")));
    }
    let arguments = match &params["arguments"] {
        Value::Null => json!({}),
        Value::Object(_) => params["arguments"].clone(),
        _ => return Err((-32602, "`arguments` must be an object".into())),
    };
    let envelope = if grouped {
        envelope_for(name, &arguments)
    } else {
        envelope(name, arguments)
    };
    let outcome = match envelope {
        Ok(envelope) => {
            let origin = Origin::Agent {
                client: client.to_string(),
            };
            within(CALL_TIMEOUT, state.project.execute(envelope, origin)).await?
        }
        Err(e) => Err(e),
    };
    Ok(tool_result(outcome))
}

/// Waits for `work` for at most `limit`, then gives a JSON-RPC error. The work isn't
/// cancelled with the wait: a command already handed to a board's session runs to the end.
async fn within<T>(limit: Duration, work: impl Future<Output = T>) -> Result<T, (i64, String)> {
    tokio::time::timeout(limit, work).await.map_err(|_| {
        (
            TIMED_OUT,
            format!(
                "the call didn't finish within {limit:?}; the board may still finish it, so \
                 check its revision before trying again"
            ),
        )
    })
}

/// The envelope a tool call stands for: the arguments with the tool's name as the `command`.
fn envelope(tool: &str, arguments: Value) -> Result<Envelope, ApiError> {
    let Value::Object(mut fields) = arguments else {
        return Err(ApiError::invalid("the arguments aren't an object"));
    };
    if fields.contains_key("command") {
        return Err(ApiError::invalid(
            "unknown keys in the command: command (the tool's name is the command)",
        ));
    }
    fields.insert("command".to_string(), Value::String(tool.to_string()));
    envelope_from(&Value::Object(fields))
}

fn tool_result(outcome: Result<Value, ApiError>) -> Value {
    match outcome {
        Ok(mut result) if result["png"].is_string() => {
            // A picture goes out once, as an image block, with the rest as text.
            let data = result["png"].take();
            result.as_object_mut().map(|o| o.remove("png"));
            json!({
                "content": [
                    {"type": "image", "data": data, "mimeType": "image/png"},
                    {"type": "text", "text": result.to_string()},
                ],
                "isError": false,
            })
        }
        Ok(result) => {
            let mut out = json!({
                "content": [{"type": "text", "text": result.to_string()}],
                "isError": false,
            });
            if result.is_object() {
                out["structuredContent"] = result;
            }
            out
        }
        Err(error) => {
            let text = serde_json::to_string(&error).unwrap_or_else(|_| error.to_string());
            json!({"content": [{"type": "text", "text": text}], "isError": true})
        }
    }
}

fn json_response(body: Value) -> Response {
    let mut response = body.to_string().into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

fn rpc_failure(id: Option<Value>, code: i64, message: &str, status: StatusCode) -> Response {
    let mut response = json_response(json!({
        "jsonrpc": "2.0",
        "id": id.unwrap_or(Value::Null),
        "error": {"code": code, "message": message},
    }));
    *response.status_mut() = status;
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call whose work never finishes (a stalled board) gets a JSON-RPC error when the time
    /// is up, not silence.
    #[tokio::test]
    async fn a_stalled_call_times_out_with_an_error() {
        let (code, message) = within(Duration::from_millis(50), std::future::pending::<()>())
            .await
            .unwrap_err();
        assert_eq!(code, TIMED_OUT);
        assert!(message.contains("50ms"), "{message}");
        assert!(message.contains("may still finish"), "{message}");
        assert_eq!(CALL_TIMEOUT, Duration::from_secs(120));
        // Work that finishes in time is passed through.
        assert_eq!(within(CALL_TIMEOUT, async { 7 }).await.unwrap(), 7);
    }

    #[test]
    fn the_least_recently_used_session_is_dropped_at_the_cap() {
        let sessions = Sessions::with_capacity(3);
        let a = sessions.start("a".into());
        let b = sessions.start("b".into());
        let c = sessions.start("c".into());
        assert_eq!(sessions.len(), 3);
        // Using `a` makes `b` the oldest.
        assert_eq!(sessions.client(&a).as_deref(), Some("a"));
        let d = sessions.start("d".into());
        assert_eq!(sessions.len(), 3);
        assert_eq!(sessions.client(&b), None);
        for (id, name) in [(&a, "a"), (&c, "c"), (&d, "d")] {
            assert_eq!(sessions.client(id).as_deref(), Some(name));
        }
        for _ in 0..1000 {
            sessions.start("x".into());
        }
        assert_eq!(sessions.len(), 3);
    }

    #[test]
    fn session_ids_are_long_and_distinct() {
        let sessions = Sessions::default();
        let a = sessions.start("a".into());
        let b = sessions.start("a".into());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }
}
