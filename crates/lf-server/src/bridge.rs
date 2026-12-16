// Ported from KiCad: none (Leadframe's MCP stdio bridge)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `leadframe mcp`: relays an MCP client that speaks stdio to the server's `/mcp` endpoint.
//!
//! Each line on the input is one JSON-RPC message. It is posted to the endpoint, with the
//! `Mcp-Session-Id` the server gave at `initialize` on every request after that, and what
//! comes back is written as one line. A notification gets no reply. When the input closes
//! the session is ended and the relay returns.
//!
//! The server forgets a session when it restarts or when it drops its least recently used
//! one, and then answers 404. The relay keeps the client's `initialize`, so on a 404 it starts
//! a new session the same way, quietly, and sends the request once more.

use std::io;
use std::time::Duration;

use axum::body::Bytes;
use axum::http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

type Http = Client<HttpConnector, Full<Bytes>>;

/// How long the relay waits on the server.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// To open a connection.
    pub connect: Duration,
    /// For one request, from sending it to reading the whole answer. A little above the
    /// server's own limit on a tool call, so the server's error arrives first.
    pub request: Duration,
}

impl Default for Timeouts {
    fn default() -> Timeouts {
        Timeouts {
            connect: Duration::from_secs(5),
            request: Duration::from_secs(150),
        }
    }
}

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
pub async fn relay<R, W>(url: &str, input: R, output: W) -> io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    relay_with(url, input, output, Timeouts::default()).await
}

/// [`relay`], with the timeouts given. A request that gets no answer in time becomes an error
/// message for the client, as one to a server that isn't there does.
pub async fn relay_with<R, W>(
    url: &str,
    input: R,
    mut output: W,
    timeouts: Timeouts,
) -> io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut connector = HttpConnector::new();
    connector.set_connect_timeout(Some(timeouts.connect));
    let client: Http = Client::builder(TokioExecutor::new()).build(connector);
    let limit = timeouts.request;
    let mut session: Option<String> = None;
    let mut version: Option<String> = None;
    // The client's `initialize`, to start a new session the same way.
    let mut initialize: Option<Bytes> = None;
    let mut lines = input.lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let message = serde_json::from_str::<Value>(&line).ok();
        let id = message.as_ref().and_then(|m| m.get("id").cloned());
        let body = Bytes::from(line);
        if message.as_ref().and_then(|m| m["method"].as_str()) == Some("initialize") {
            initialize = Some(body.clone());
        }
        let mut sent = send(
            &client,
            url,
            Method::POST,
            Target::new(&session, &version),
            body.clone(),
            limit,
        )
        .await;
        if let Ok(reply) = &sent
            && reply.status == StatusCode::NOT_FOUND
            && session.is_some()
            && let Some(init) = &initialize
            && *init != body
            && let Some((new, v)) = reinitialise(&client, url, init.clone(), limit).await
        {
            session = Some(new);
            version = v;
            sent = send(
                &client,
                url,
                Method::POST,
                Target::new(&session, &version),
                body,
                limit,
            )
            .await;
        }
        let replies = match sent {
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
            limit,
        )
        .await;
    }
    Ok(())
}

/// Starts a new session with the client's `initialize`, and tells the server it is ready.
/// Returns the new session id and protocol version; `None` when the server won't start one.
async fn reinitialise(
    client: &Http,
    url: &str,
    initialize: Bytes,
    limit: Duration,
) -> Option<(String, Option<String>)> {
    let none = Target {
        session: None,
        version: None,
    };
    let reply = send(client, url, Method::POST, none, initialize, limit)
        .await
        .ok()?;
    if !reply.status.is_success() {
        return None;
    }
    let session = Some(reply.session.clone()?);
    let version = negotiated(&reply);
    let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
    let target = Target::new(&session, &version);
    send(client, url, Method::POST, target, ready.into(), limit)
        .await
        .ok()?;
    eprintln!("leadframe mcp: the server had forgotten the session; started a new one");
    Some((session?, version))
}

async fn send(
    client: &Http,
    url: &str,
    method: Method,
    target: Target<'_>,
    body: Bytes,
    limit: Duration,
) -> Result<Reply, String> {
    let secs = limit.as_secs_f64();
    tokio::time::timeout(limit, exchange(client, url, method, target, body))
        .await
        .unwrap_or_else(|_| Err(format!("no answer within {secs} s")))
}

async fn exchange(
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
        events(&text)
            .into_iter()
            // Written back out, so a message that spanned lines is one line again.
            .filter_map(|d| serde_json::from_str::<Value>(&d).ok())
            .map(|v| v.to_string())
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

/// The data of each event in a `text/event-stream` body. Events are separated by blank lines;
/// an event's `data:` lines are joined with a newline, so a message split over several lines
/// is one message. Other fields (`event:`, `id:`) and comments are skipped.
fn events(stream: &str) -> Vec<String> {
    let stream = stream.replace("\r\n", "\n").replace('\r', "\n");
    let mut found = Vec::new();
    let mut data: Vec<&str> = Vec::new();
    for line in stream.split('\n').chain(std::iter::once("")) {
        if line.is_empty() {
            if !data.is_empty() {
                found.push(data.join("\n"));
                data.clear();
            }
        } else if let Some(value) = line.strip_prefix("data:") {
            data.push(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    found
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_event_over_two_data_lines_is_one_message() {
        let stream =
            "event: message\ndata: {\"jsonrpc\":\"2.0\",\ndata: \"id\":1}\n\ndata: {\"id\":2}\n\n";
        let reply = Reply {
            status: StatusCode::OK,
            session: None,
            content_type: "text/event-stream".into(),
            body: Bytes::from(stream),
        };
        let lines = messages(reply, Some(json!(1)));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], r#"{"id":1,"jsonrpc":"2.0"}"#);
        assert_eq!(lines[1], r#"{"id":2}"#);
    }

    #[test]
    fn events_end_at_blank_lines_and_the_end_of_the_stream() {
        assert_eq!(events("data: a\r\n\r\ndata:b\n"), ["a", "b"]);
        assert!(events(": comment\nevent: ping\n\n").is_empty());
    }
}
