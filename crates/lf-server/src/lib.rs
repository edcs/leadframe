// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The self-hosted design server behind `leadframe serve`.
//!
//! The server holds the only authoritative copy of each open board. Each board has one
//! session thread that owns its [`lf_api::Document`]; commands reach it over a channel, and
//! what changed goes out to every subscriber through a broadcast channel. Browsers talk to it
//! over a WebSocket at `/ws` (see [`ws`]), and coding agents over MCP at `/mcp` (see
//! [`mcp`]). The server watches each open board's file, so that edits made outside it reload
//! the board or raise a conflict (see [`watch`]).

pub mod boards;
pub mod bridge;
pub mod fetch;
pub mod guard;
pub mod mcp;
pub mod mcp_groups;
pub mod project;
pub mod render;
pub mod save;
pub mod session;
pub mod watch;
pub mod web;
pub mod ws;

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use axum::Router;
use axum::routing::get;
use tokio::net::TcpListener;
use tokio::sync::watch as signal;
use tokio::task::JoinHandle;

use crate::guard::HostGuard;
use crate::project::Project;

/// What `leadframe serve` was asked to do.
#[derive(Debug, Clone)]
pub struct Config {
    /// The project directory. Only boards inside it can be opened.
    pub root: PathBuf,
    /// The address to listen on; port 0 picks a free port.
    pub bind: SocketAddr,
    /// The built web app, served at `/` when it holds an `index.html`.
    pub web_dist: PathBuf,
    /// Host names a reverse proxy uses for the server, allowed on any port.
    pub allow_hosts: Vec<String>,
    /// Read the catalog of a board's footprint libraries in the background when the board
    /// opens, so the first search needn't. Tests leave it off, so no board they open reads this
    /// machine's KiCad libraries.
    pub preload_libraries: bool,
}

/// What every request handler shares.
#[derive(Clone)]
pub struct AppState {
    pub project: Arc<Project>,
    pub guard: Arc<HostGuard>,
    pub web_dist: Arc<PathBuf>,
    /// Becomes true when the server is shutting down.
    pub shutdown: signal::Receiver<bool>,
    /// Numbers WebSocket connections, to name their clients.
    pub connections: Arc<AtomicU64>,
    /// The MCP sessions.
    pub mcp: Arc<mcp::Sessions>,
}

/// A running server.
pub struct Server {
    addr: SocketAddr,
    stop: signal::Sender<bool>,
    task: JoinHandle<io::Result<()>>,
}

/// Binds the address and starts serving the project directory in the background.
pub async fn start(config: Config) -> io::Result<Server> {
    let project = Arc::new(
        Project::new(&config.root)?
            .with_library_preload(config.preload_libraries)
            .with_fonts(Arc::new(lf_font::SystemFonts::new())),
    );
    let listener = TcpListener::bind(config.bind).await?;
    let addr = listener.local_addr()?;
    let (stop, shutdown) = signal::channel(false);
    let state = AppState {
        project,
        guard: Arc::new(HostGuard::new(addr).with_proxied_hosts(&config.allow_hosts)),
        web_dist: Arc::new(config.web_dist),
        shutdown: shutdown.clone(),
        connections: Arc::new(AtomicU64::new(0)),
        mcp: Arc::new(mcp::Sessions::default()),
    };
    let app = Router::new()
        .route("/boards.json", get(boards::handler))
        .route("/ws", get(ws::upgrade))
        .route("/mcp", axum::routing::any(mcp::endpoint))
        .fallback(web::serve)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            guard::check_host,
        ))
        .with_state(state);
    let mut shutdown = shutdown;
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown.wait_for(|stopping| *stopping).await;
            })
            .await
    });
    Ok(Server { addr, stop, task })
}

impl Server {
    /// The address the server listens on, with the port it was given.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops accepting connections, closes every WebSocket and waits for the server to end.
    /// Unsaved edits are lost, as they would be on any exit.
    pub async fn shutdown(self) {
        let _ = self.stop.send(true);
        match self.task.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("the server ended with an error: {e}"),
            Err(e) => tracing::warn!("the server task failed: {e}"),
        }
    }
}
