// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The web app, served at `/` from its build directory, or a page that says how to build it.

use std::convert::Infallible;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

use crate::AppState;

/// The page shown when the web app hasn't been built.
const PLACEHOLDER: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Leadframe</title>
<style>
  body { font: 16px/1.5 system-ui, sans-serif; max-width: 36rem; margin: 4rem auto; padding: 0 1rem; }
  code, pre { font-family: ui-monospace, monospace; }
  pre { background: #f2f2f2; padding: 0.75rem 1rem; border-radius: 4px; }
</style>
</head>
<body>
<h1>Leadframe is running</h1>
<p>The server is up, but the web app isn't built, so there is nothing to show here yet.
Agents and other WebSocket clients can already connect at <code>/ws</code>.</p>
<p>To build the web app, run this from the repository root, then reload this page:</p>
<pre>pnpm install
pnpm --filter @leadframe/web build</pre>
<p>The server looks for it in <code>web/dist</code>; <code>--web-dir</code> points it elsewhere.</p>
</body>
</html>
"#;

/// Serves a file of the web app, or its `index.html` for any other path, so the app can
/// route in the browser. Without a built app, every path gets the placeholder page.
pub async fn serve(State(state): State<AppState>, request: Request<Body>) -> Response {
    let dist = state.web_dist.as_path();
    let index = dist.join("index.html");
    if !index.is_file() {
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            PLACEHOLDER,
        )
            .into_response();
    }
    let files = ServeDir::new(dist).fallback(ServeFile::new(index));
    let response: Result<_, Infallible> = files.oneshot(request).await;
    match response {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    }
}
