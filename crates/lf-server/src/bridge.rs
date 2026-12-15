// Ported from KiCad: none (Leadframe's MCP stdio bridge)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `leadframe mcp`: relays an MCP client that speaks stdio to the server's `/mcp` endpoint.
//!
//! Each line on the input is one JSON-RPC message. It is posted to the endpoint, with the
//! `Mcp-Session-Id` the server gave at `initialize` on every request after that, and what
//! comes back is written as one line. A notification gets no reply. When the input closes
//! the session is ended and the relay returns.

use std::io;

use axum::body::Bytes;
use axum::http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

type Http = Client<HttpConnector, Full<Bytes>>;

/// The session and protocol version a request carries.
#[derive(Clone, Copy)]
struct Target<'a> {
    session: Option<&'a str>,
    version: Option<&'a str>,
}

impl<'a> Target<'a> {
    fn new(session: &'a Option<String>, version: &'a Option<String>) -> Target<'a> {
        Target {
            session: session.as_deref(),
            version: version.as_deref(),
        }
    }
}

/// The protocol version an `initialize` reply settled on.
fn negotiated(reply: &Reply) -> Option<String> {
    let message: Value = serde_json::from_slice(&reply.body).ok()?;
    Some(message["result"]["protocolVersion"].as_str()?.to_string())
}

/// What one request to the server came back with.
struct Reply {
    status: StatusCode,
    session: Option<String>,
    content_type: String,
    body: Bytes,
}

/// Relays `input` to the MCP endpoint at `url` and writes the replies to `output`.
pub async fn relay<R, W>(url: &str, input: R, mut output: W) -> io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let client: Http = Client::builder(TokioExecutor::new()).build_http();
    let mut session: Option<String> = None;
    let mut version: Option<String> = None;
    let mut lines = input.lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let id = serde_json::from_str::<Value>(&line)
            .ok()
            .and_then(|m| m.get("id").cloned());
        let replies = match send(
            &client,
            url,
            Method::POST,
            Target::new(&session, &version),
            line.into(),
        )
        .await
        {
            Ok(reply) => {
                if let Some(new) = &reply.session {
                    session = Some(new.clone());
                }
                if let Some(v) = negotiated(&reply) {
                    version = Some(v);
                }
                messages(reply, id)
            }
            Err(e) => failure(id, &format!("can't reach {url}: {e}")),
        };
        for message in replies {
            output.write_all(message.as_bytes()).await?;
            output.write_all(b"\n").await?;
        }
        output.flush().await?;
    }
    if session.is_some() {
        // Best effort: the server may be gone already.
        let _ = send(
            &client,
            url,
            Method::DELETE,
            Target::new(&session, &version),
            Bytes::new(),
        )
        .await;
    }
    Ok(())
}

async fn send(
    client: &Http,
    url: &str,
    method: Method,
    target: Target<'_>,
    body: Bytes,
) -> Result<Reply, String> {
    let mut request = Request::builder()
        .method(method)
        .uri(url)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream");
    if let Some(session) = target.session {
        request = request.header("mcp-session-id", session);
    }
    if let Some(version) = target.version {
        request = request.header("mcp-protocol-version", version);
    }
    let request = request.body(Full::new(body)).map_err(|e| e.to_string())?;
    let response = client.request(request).await.map_err(|e| e.to_string())?;
    let status = response.status();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let session = header("mcp-session-id");
    let content_type = header("content-type").unwrap_or_default();
    let body = response
        .into_body()
        .collect()
        .await
        .map_err(|e| e.to_string())?
        .to_bytes();
    Ok(Reply {
        status,
        session,
        content_type,
        body,
    })
}

/// The lines to write for a reply. A request the server refused without a JSON-RPC answer
/// becomes an error message, so the client isn't left waiting.
fn messages(reply: Reply, id: Option<Value>) -> Vec<String> {
    if reply.status == StatusCode::ACCEPTED || reply.body.is_empty() && reply.status.is_success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&reply.body);
    if id.is_none() && !reply.status.is_success() {
        // A notification has nobody waiting for an answer: say what went wrong on stderr.
        eprintln!(
            "leadframe mcp: the server answered {}: {text}",
            reply.status
        );
        return Vec::new();
    }
    let found: Vec<String> = if reply.content_type.starts_with("text/event-stream") {
        text.lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .map(|d| d.trim().to_string())
            .filter(|d| serde_json::from_str::<Value>(d).is_ok())
            .collect()
    } else {
        serde_json::from_str::<Value>(&text)
            .map(|v| vec![v.to_string()])
            .unwrap_or_default()
    };
    if !found.is_empty() {
        return found;
    }
    failure(
        id,
        &format!(
            "the server answered {} with no JSON-RPC message: {}",
            reply.status,
            text.chars().take(200).collect::<String>()
        ),
    )
}

/// An error message for the request `id`; nothing when it was a notification.
fn failure(id: Option<Value>, message: &str) -> Vec<String> {
    match id {
        Some(id) => vec![
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": message}})
                .to_string(),
        ],
        None => {
            eprintln!("leadframe mcp: {message}");
            Vec::new()
        }
    }
}
