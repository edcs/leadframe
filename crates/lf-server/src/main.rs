// Ported from KiCad: none (Leadframe's command line)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `leadframe`: the command line.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

// glibc's allocator keeps freed memory in per-thread arenas, so a large board's parse and
// snapshot leave the process holding gigabytes; mimalloc returns it. The binary only: the
// library crates, and so the browser build, keep the default allocator.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
use lf_server::Config;

#[derive(Parser)]
#[command(
    name = "leadframe",
    version,
    about = "A KiCad-compatible PCB editor for people and agents"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Serve a project directory: the web app at `/`, the live connection at `/ws` and MCP at
    /// `/mcp`.
    Serve {
        /// The project directory. Only boards inside it can be opened.
        project_dir: PathBuf,
        /// The address to listen on. Anything but a loopback address lets other machines
        /// connect, and the server has no accounts.
        #[arg(long, default_value = "127.0.0.1:4310")]
        bind: SocketAddr,
        /// The built web app.
        #[arg(long, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/dist"))]
        web_dir: PathBuf,
        /// Also answer to this host name, on any port, as a reverse proxy in front of the
        /// server sends it (for example `leadframe.test`). Repeat for more names.
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_hosts: Vec<String>,
    },
    /// Relay an MCP client that speaks stdio (standard input and output) to a running
    /// server's `/mcp` endpoint.
    Mcp {
        /// The server's MCP endpoint.
        #[arg(long, default_value = "http://127.0.0.1:4310/mcp")]
        url: String,
    },
    /// Work with footprint libraries.
    Libraries {
        #[command(subcommand)]
        action: LibrariesCommand,
    },
}

#[derive(Subcommand)]
enum LibrariesCommand {
    /// Download KiCad's footprint library at the pinned commit into Leadframe's data directory,
    /// and write a global library table that points at it, for a machine without KiCad. KiCad's
    /// own settings are never changed.
    Fetch {
        /// Download again, replacing a copy that is already there.
        #[arg(long)]
        force: bool,
    },
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("leadframe: can't start: {e}");
            return ExitCode::FAILURE;
        }
    };
    match cli.command {
        Commands::Serve {
            project_dir,
            bind,
            web_dir,
            allow_hosts,
        } => runtime.block_on(serve(Config {
            root: project_dir,
            bind,
            web_dist: web_dir,
            allow_hosts,
            preload_libraries: true,
        })),
        Commands::Libraries {
            action: LibrariesCommand::Fetch { force },
        } => fetch_libraries(force),
        Commands::Mcp { url } => runtime.block_on(async {
            let input = tokio::io::BufReader::new(tokio::io::stdin());
            match lf_server::bridge::relay(&url, input, tokio::io::stdout()).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("leadframe mcp: {e}");
                    ExitCode::FAILURE
                }
            }
        }),
    }
}

async fn serve(config: Config) -> ExitCode {
    let root = config.root.clone();
    let server = match lf_server::start(config).await {
        Ok(server) => server,
        Err(e) => {
            eprintln!("leadframe: can't serve {}: {e}", root.display());
            return ExitCode::FAILURE;
        }
    };
    let addr = server.local_addr();
    if !addr.ip().is_loopback() {
        tracing::warn!(
            "listening on {addr}, which other machines can reach; the server has no accounts"
        );
    }
    if let Some(notice) = lf_library::LibraryConfig::from_environment().notice {
        tracing::warn!("{notice}");
    }
    println!("Serving {} at http://{addr}/", root.display());
    println!("Press Ctrl-C to stop. Unsaved edits are lost when the server stops.");
    if let Err(e) = tokio::signal::ctrl_c().await {
        tracing::warn!("can't listen for Ctrl-C: {e}");
    }
    println!("Stopping.");
    server.shutdown().await;
    ExitCode::SUCCESS
}

fn fetch_libraries(force: bool) -> ExitCode {
    let data_dir = lf_library::data_dir();
    match lf_server::fetch::fetch_pinned(&data_dir, force) {
        Ok(fetched) => {
            let verb = match fetched {
                lf_server::fetch::Fetched::Downloaded { .. } => "Fetched",
                lf_server::fetch::Fetched::AlreadyThere { .. } => {
                    "Already fetched (use --force to download again)"
                }
            };
            println!(
                "{verb}: {} libraries in {}",
                fetched.libraries(),
                fetched.footprints().display()
            );
            let config = lf_library::LibraryConfig::from_environment();
            if config.settings_dir.as_deref() == Some(data_dir.as_path()) {
                println!(
                    "Global library table: {}",
                    data_dir.join(lf_library::TABLE_FILE_NAME).display()
                );
                if let Some(kicad) = config.kicad_table_set_aside() {
                    println!(
                        "KiCad's install wasn't found, so its global table {} isn't read; it \
                         was not changed. To use it again, set KICAD11_FOOTPRINT_DIR and \
                         KICAD11_TEMPLATE_DIR to KiCad's footprints and template folders.",
                        kicad.display()
                    );
                }
            } else if let Some(install) = &config.install_footprint_dir {
                println!(
                    "KiCad's install was found ({}), so Leadframe reads KiCad's libraries and \
                     global table, not this copy.",
                    install.display()
                );
            }
            println!("Restart a running Leadframe server to pick up the libraries.");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("leadframe libraries fetch: {e}");
            ExitCode::FAILURE
        }
    }
}
