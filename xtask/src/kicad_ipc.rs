// Ported from KiCad: none (Leadframe's own build tooling; a client of KiCad's IPC API)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A client for KiCad's IPC API, served headless by `kicad-cli api-server` or by a running
//! board editor (`kicad_gui`).
//!
//! The transport is NNG request/reply over `ipc://`, spoken here directly on the Unix socket:
//! an 8-byte SP handshake each way (`00 'S' 'P' 00`, the protocol, `00 00`), then messages
//! framed as `01` and a big-endian 64-bit length. A request carries a 4-byte request ID with
//! the high bit set ahead of its body, and the reply echoes it. Each body is an
//! `kiapi.common.ApiRequest` or `ApiResponse`. Messages are built from protobuf JSON with the
//! descriptors compiled at run time from `vendor/kicad/api/proto`, so no Rust is generated per
//! message.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, SerializeOptions};
use serde_json::{Value, json};

/// The KiCad CLI the oracle pins (`corpus/oracle.toml`).
pub const KICAD_CLI: &str = "kicad-cli-nightly";
const CLIENT_NAME: &str = "leadframe-kicad-refs";
/// How long a request is retried while KiCad answers busy or not ready.
const RETRY_FOR: Duration = Duration::from_secs(5);
/// How long the server gets to start and answer `GetVersion`.
const START_FOR: Duration = Duration::from_secs(60);
/// How long one reply may take.
const REPLY_FOR: Duration = Duration::from_secs(120);

/// The largest reply read, so a corrupt length can't ask for all the memory there is.
const MAX_REPLY: u64 = 256 << 20;

const NNG_REQ0: u16 = 0x30;
const NNG_REP0: u16 = 0x31;

/// A connection to KiCad's API. When it started the server (`kicad-cli api-server`), dropping
/// it kills the server; a connection to a server someone else started leaves it running.
pub struct KicadApi {
    /// The server this connection started, and its socket, which it removes.
    server: Option<(Child, PathBuf)>,
    stream: UnixStream,
    /// Set when a reply didn't come in time: the stream is then out of step with the server.
    broken: bool,
    pool: DescriptorPool,
    next_id: u32,
    version: String,
}

/// The scratch directory for the server's socket, log and temporary files.
pub fn scratch(root: &Path) -> PathBuf {
    root.join("target/tmp/kicad-refs")
}

/// The workspace root, from xtask's manifest directory.
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits in the workspace")
        .to_path_buf()
}

/// Compiles KiCad's API protos from the vendored tree.
pub fn descriptor_pool(root: &Path) -> anyhow::Result<DescriptorPool> {
    let proto_root = root.join("vendor/kicad/api/proto");
    let mut files = Vec::new();
    collect_protos(&proto_root, &proto_root, &mut files)?;
    files.sort();
    // Replies can carry well-known types no KiCad proto imports, such as `Empty`.
    files.extend(
        [
            "any",
            "duration",
            "empty",
            "field_mask",
            "struct",
            "timestamp",
            "wrappers",
        ]
        .map(|t| format!("google/protobuf/{t}.proto")),
    );
    let fds = protox::compile(&files, [&proto_root])
        .map_err(|e| anyhow!("compiling {}: {e}", proto_root.display()))?;
    DescriptorPool::from_file_descriptor_set(fds).context("building the descriptor pool")
}

fn collect_protos(base: &Path, dir: &Path, out: &mut Vec<String>) -> anyhow::Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            collect_protos(base, &path, out)?;
        } else if path.extension().is_some_and(|e| e == "proto") {
            let rel = path
                .strip_prefix(base)?
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
        }
    }
    Ok(())
}

impl KicadApi {
    /// Starts `kicad-cli-nightly api-server --socket <target/tmp/kicad-refs/<pid>.sock>` with
    /// `board` pre-loaded and TMPDIR in target/tmp, and waits for `GetVersion`. The server's
    /// output goes to `target/tmp/kicad-refs/<board's directory name>.log`.
    pub fn start(board: &Path) -> anyhow::Result<KicadApi> {
        // The log is named after the directory the board sits in (kicad-refs gives each pair
        // its own), so every pair's log is kept after a run.
        let label = board
            .parent()
            .and_then(Path::file_name)
            .map_or_else(|| "api-server".into(), |n| n.to_string_lossy().into_owned());
        KicadApi::start_server(Some(board), &label, None)
    }

    /// As [`KicadApi::start`], with `board` pre-loaded when given (documents can also be opened
    /// later with `OpenDocument`), the output in `target/tmp/kicad-refs/<label>.log`, and
    /// `KICAD_CONFIG_HOME` set to `config` when given.
    pub fn start_server(
        board: Option<&Path>,
        label: &str,
        config: Option<&Path>,
    ) -> anyhow::Result<KicadApi> {
        let root = workspace_root();
        let pool = descriptor_pool(&root)?;
        let dir = scratch(&root);
        let tmp = dir.join("tmpdir");
        fs::create_dir_all(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        let socket = dir.join(format!("{}.sock", std::process::id()));
        if socket.as_os_str().len() >= 100 {
            bail!(
                "the socket path {} is too long for a Unix socket",
                socket.display()
            );
        }
        fs::remove_file(&socket).ok();
        let log_path = dir.join(format!("{label}.log"));
        let log = fs::File::create(&log_path)?;
        let mut command = Command::new(KICAD_CLI);
        command.arg("api-server").arg("--socket").arg(&socket);
        if let Some(board) = board {
            command.arg(board);
        }
        if let Some(config) = config {
            command.env("KICAD_CONFIG_HOME", config);
        }
        let mut child = command
            .env("TMPDIR", &tmp)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            // `kicad-cli-nightly` is a shell script that runs the real binary as its child:
            // the server gets a process group of its own, which is killed as one.
            .process_group(0)
            .spawn()
            .with_context(|| format!("starting {KICAD_CLI} api-server"))?;
        let name = format!("{KICAD_CLI} api-server");
        match KicadApi::attach(pool, &mut child, &name, &socket, &log_path) {
            Ok(mut api) => {
                api.server = Some((child, socket));
                Ok(api)
            }
            Err(e) => {
                kill(&mut child);
                Err(e)
            }
        }
    }

    /// Connects to the API server `server` started on `socket`, and waits for `GetVersion`.
    /// The server isn't killed when the connection is dropped. `name` and `log` name the
    /// server and its output in errors.
    pub fn connect(
        server: &mut Child,
        name: &str,
        socket: &Path,
        log: &Path,
    ) -> anyhow::Result<KicadApi> {
        let pool = descriptor_pool(&workspace_root())?;
        KicadApi::attach(pool, server, name, socket, log)
    }

    fn attach(
        pool: DescriptorPool,
        server: &mut Child,
        name: &str,
        socket: &Path,
        log: &Path,
    ) -> anyhow::Result<KicadApi> {
        let started = Instant::now();
        let stream = connect(server, name, socket, log, started)?;
        let mut api = KicadApi {
            server: None,
            stream,
            broken: false,
            pool,
            next_id: 1,
            version: String::new(),
        };
        api.handshake()?;
        let version = loop {
            match api
                .send(&json!({"@type": "type.googleapis.com/kiapi.common.commands.GetVersion"}))?
            {
                Reply::Ok(v) => break v,
                Reply::Retry(_) if started.elapsed() < START_FOR => {
                    sleep(Duration::from_millis(200))
                }
                Reply::Retry(why) | Reply::Failed(why) => bail!("GetVersion: {why}"),
            }
        };
        api.version = version
            .pointer("/version/full_version")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("GetVersion gave no full_version: {version}"))?
            .to_string();
        Ok(api)
    }

    /// The KiCad version the server reports, such as `11.0.0-rc1`.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Sends one request given as protobuf JSON (`{"@type": "type.googleapis.com/kiapi....",
    /// ...}`) and returns the response message as JSON, with proto field names. Fails on any
    /// status but `AS_OK`, after retrying `AS_BUSY` and `AS_NOT_READY` for up to 5 s.
    pub fn request(&mut self, message: &Value) -> anyhow::Result<Value> {
        self.request_within(message, REPLY_FOR)
    }

    /// As [`KicadApi::request`], but each reply must come within `limit`. When one doesn't,
    /// the connection is out of step with the server and every later request fails.
    pub fn request_within(&mut self, message: &Value, limit: Duration) -> anyhow::Result<Value> {
        if self.broken {
            bail!("an earlier request got no reply in time; the connection can't be used");
        }
        self.stream.set_read_timeout(Some(limit))?;
        let started = Instant::now();
        loop {
            match self.send(message)? {
                Reply::Ok(v) => return Ok(v),
                Reply::Retry(_) if started.elapsed() < RETRY_FOR => {
                    sleep(Duration::from_millis(100))
                }
                Reply::Retry(why) | Reply::Failed(why) => {
                    let kind = message.get("@type").and_then(Value::as_str).unwrap_or("?");
                    bail!("{kind}: {why} (KiCad {})", self.version)
                }
            }
        }
    }

    /// Sends one request, with no retry, and says whether KiCad answered busy (`AS_BUSY` or
    /// `AS_NOT_READY`). Any other failure is an error.
    pub fn answers_busy(&mut self, message: &Value) -> anyhow::Result<bool> {
        self.stream.set_read_timeout(Some(REPLY_FOR))?;
        match self.send(message)? {
            Reply::Ok(_) => Ok(false),
            Reply::Retry(_) => Ok(true),
            Reply::Failed(why) => {
                let kind = message.get("@type").and_then(Value::as_str).unwrap_or("?");
                bail!("{kind}: {why} (KiCad {})", self.version)
            }
        }
    }

    /// Whether a reply didn't come in time, leaving the connection unusable.
    pub fn is_broken(&self) -> bool {
        self.broken
    }

    /// Whether the message `type_url` names has a field called `field`.
    pub fn has_field(&self, type_url: &str, field: &str) -> anyhow::Result<bool> {
        let name = type_url.rsplit('/').next().unwrap_or(type_url);
        let desc = self
            .pool
            .get_message_by_name(name)
            .ok_or_else(|| anyhow!("{name} isn't a message in vendor/kicad/api/proto"))?;
        Ok(desc.get_field_by_name(field).is_some())
    }

    fn handshake(&mut self) -> anyhow::Result<()> {
        self.stream.set_read_timeout(Some(REPLY_FOR))?;
        let mut head = [0u8, b'S', b'P', 0, 0, 0, 0, 0];
        head[4..6].copy_from_slice(&NNG_REQ0.to_be_bytes());
        self.stream.write_all(&head)?;
        let mut peer = [0u8; 8];
        self.stream.read_exact(&mut peer).context("NNG handshake")?;
        let proto = u16::from_be_bytes([peer[4], peer[5]]);
        if peer[..4] != [0, b'S', b'P', 0] || proto != NNG_REP0 {
            bail!("the socket doesn't speak NNG rep0: handshake {peer:02x?}");
        }
        Ok(())
    }

    fn send(&mut self, message: &Value) -> anyhow::Result<Reply> {
        match self.exchange(message) {
            Err(e)
                if e.downcast_ref::<std::io::Error>().is_some_and(|e| {
                    matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    )
                }) =>
            {
                self.broken = true;
                let kind = message.get("@type").and_then(Value::as_str).unwrap_or("?");
                Err(e.context(format!("no reply to {kind} in time")))
            }
            reply => reply,
        }
    }

    fn exchange(&mut self, message: &Value) -> anyhow::Result<Reply> {
        let kind = message
            .get("@type")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("a request needs an \"@type\": {message}"))?;
        let name = kind.rsplit('/').next().unwrap_or(kind);
        if self.pool.get_message_by_name(name).is_none() {
            bail!("{name} isn't a message in vendor/kicad/api/proto");
        }
        let envelope = json!({
            "header": {"kicad_token": "", "client_name": CLIENT_NAME},
            "message": message,
        });
        let body = self.encode("kiapi.common.ApiRequest", &envelope)?;
        let id = 0x8000_0000 | self.next_id;
        self.next_id = (self.next_id + 1) & 0x7fff_ffff;
        let mut frame = Vec::with_capacity(body.len() + 13);
        frame.push(1);
        frame.extend_from_slice(&((body.len() + 4) as u64).to_be_bytes());
        frame.extend_from_slice(&id.to_be_bytes());
        frame.extend_from_slice(&body);
        self.stream.write_all(&frame)?;

        let mut head = [0u8; 9];
        self.stream.read_exact(&mut head)?;
        if head[0] != 1 {
            bail!(
                "the reply to {name} has message type {:#04x}, not 0x01",
                head[0]
            );
        }
        let len = u64::from_be_bytes(head[1..9].try_into().unwrap());
        if len > MAX_REPLY {
            bail!("the reply to {name} claims {len} bytes, more than {MAX_REPLY}");
        }
        let len = len as usize;
        let mut reply = vec![0u8; len];
        self.stream.read_exact(&mut reply)?;
        if reply.len() < 4 || u32::from_be_bytes(reply[..4].try_into().unwrap()) != id {
            bail!("the reply to {name} doesn't carry its request ID");
        }
        let response = self.decode("kiapi.common.ApiResponse", &reply[4..])?;
        let status = response
            .pointer("/status/status")
            .and_then(Value::as_str)
            .unwrap_or("AS_UNKNOWN")
            .to_string();
        let error = response
            .pointer("/status/error_message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let why = format!("{status} {error}").trim().to_string();
        Ok(match status.as_str() {
            "AS_OK" => Reply::Ok(response.get("message").cloned().unwrap_or(json!({}))),
            "AS_BUSY" | "AS_NOT_READY" => Reply::Retry(why),
            "AS_UNHANDLED" | "AS_UNIMPLEMENTED" => Reply::Failed(format!(
                "{why}: this KiCad doesn't handle {name}; the vendored protos may be newer than it"
            )),
            _ => Reply::Failed(why),
        })
    }

    fn encode(&self, name: &str, value: &Value) -> anyhow::Result<Vec<u8>> {
        let desc = self
            .pool
            .get_message_by_name(name)
            .ok_or_else(|| anyhow!("{name} isn't in the descriptor pool"))?;
        let message = DynamicMessage::deserialize(desc, value)
            .with_context(|| format!("building {name} from {value}"))?;
        Ok(message.encode_to_vec())
    }

    fn decode(&self, name: &str, bytes: &[u8]) -> anyhow::Result<Value> {
        let desc = self
            .pool
            .get_message_by_name(name)
            .ok_or_else(|| anyhow!("{name} isn't in the descriptor pool"))?;
        let message =
            DynamicMessage::decode(desc, bytes).with_context(|| format!("decoding {name}"))?;
        let options = SerializeOptions::new()
            .use_proto_field_name(true)
            .stringify_64_bit_integers(false);
        message
            .serialize_with_options(serde_json::value::Serializer, &options)
            .with_context(|| format!("{name} as JSON"))
    }
}

/// Waits for the server to listen on `socket`, and connects.
fn connect(
    child: &mut Child,
    name: &str,
    socket: &Path,
    log: &Path,
    started: Instant,
) -> anyhow::Result<UnixStream> {
    loop {
        if let Some(status) = child.try_wait()? {
            bail!(
                "{name} exited ({status}) before it listened; see {}",
                log.display()
            );
        }
        if let Ok(stream) = UnixStream::connect(socket) {
            return Ok(stream);
        }
        if started.elapsed() > START_FOR {
            bail!(
                "{name} didn't listen on {} within {START_FOR:?}",
                socket.display()
            );
        }
        sleep(Duration::from_millis(100));
    }
}

enum Reply {
    Ok(Value),
    Retry(String),
    Failed(String),
}

/// Kills a process started in a group of its own (`process_group(0)`) and everything in that
/// group, such as the binary a launcher script runs, by the group's ID: other sessions may run
/// KiCad too.
pub fn kill(child: &mut Child) {
    let group = format!("-{}", child.id());
    Command::new("kill")
        .args(["-KILL", "--", &group])
        .stderr(Stdio::null())
        .status()
        .ok();
    child.kill().ok();
    child.wait().ok();
}

impl Drop for KicadApi {
    fn drop(&mut self) {
        self.stream.shutdown(std::net::Shutdown::Both).ok();
        if let Some((child, socket)) = &mut self.server {
            kill(child);
            fs::remove_file(socket).ok();
        }
    }
}
