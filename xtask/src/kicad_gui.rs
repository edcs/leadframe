// Ported from KiCad: none (Leadframe's own build tooling; a client of KiCad's IPC API)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's board editor as a reference: `pcbnew-nightly` on a virtual display (Xvfb), driven
//! through the API server it runs. The headless server refuses `RunAction` and the selection
//! requests, so edits made by the editor's own actions need the GUI.
//!
//! Each session gets a directory in `target/tmp/kicad-gui/`: a copy of `xtask/kicad-gui-config/`
//! as `KICAD_CONFIG_HOME` (the API server on, a 0.1 mm grid, magnetic snapping off, a 90°
//! rotation step, empty library tables so the first-run wizard stays shut), and `TMPDIR`,
//! where the editor puts its socket (`kicad/api.sock`). Key presses go to the display through
//! XTEST (see `xtest`), for a tool the API can't end, such as duplicate's move.

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde_json::{Value, json};

use crate::kicad_ipc::{self, KicadApi};
use crate::xtest;

/// The board editor the oracle pins (`corpus/oracle.toml`).
pub const PCBNEW: &str = "pcbnew-nightly";
const XVFB: &str = "Xvfb";
/// How long the editor gets to open the board.
const OPEN_FOR: Duration = Duration::from_secs(60);
/// How long an action may run. One that opens a dialog, or runs a move inside the request (as
/// paste does), doesn't return, and is caught by this.
const ACTION_FOR: Duration = Duration::from_secs(10);
/// A point on the display inside the editor's canvas.
const CANVAS: (i32, i32) = (800, 500);

/// A board editor on a virtual display, and a connection to its API. Dropping it kills the
/// editor, then the display.
pub struct KicadGui {
    xvfb: Option<Child>,
    pcbnew: Option<Child>,
    api: Option<KicadApi>,
    document: Value,
    /// The X display the editor is on, such as `:3`.
    display: String,
}

impl KicadGui {
    /// Starts `Xvfb :<free display>` and `pcbnew-nightly <board>` on it, with KICAD_CONFIG_HOME
    /// a copy of `xtask/kicad-gui-config/` in target/tmp (API server on, grid 0.1 mm, magnetic
    /// snapping off, rotation angle 90°), TMPDIR there too, and waits for `GetOpenDocuments`.
    pub fn start(board: &Path) -> anyhow::Result<KicadGui> {
        for program in [XVFB, PCBNEW] {
            if find_program(program).is_none() {
                bail!(
                    "{program} isn't installed, and kicad-refs needs it for pairs with \
                     `driver = \"gui\"`; ask before installing it"
                );
            }
        }
        let root = kicad_ipc::workspace_root();
        let session = root
            .join("target/tmp/kicad-gui")
            .join(std::process::id().to_string());
        fs::remove_dir_all(&session).ok();
        let config = session.join("config");
        let tmp = session.join("tmp");
        fs::create_dir_all(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        copy_dir(&root.join("xtask/kicad-gui-config"), &config)?;
        let socket = tmp.join("kicad/api.sock");
        if socket.as_os_str().len() >= 100 {
            bail!(
                "the socket path {} is too long for a Unix socket",
                socket.display()
            );
        }
        let label = board
            .parent()
            .and_then(Path::file_name)
            .map_or_else(|| "pcbnew".into(), |n| n.to_string_lossy().into_owned());
        let log = session.join(format!("{label}.log"));

        let mut gui = KicadGui {
            xvfb: None,
            pcbnew: None,
            api: None,
            document: Value::Null,
            display: String::new(),
        };
        // `-displayfd 1`: Xvfb picks a free display and writes its number on stdout.
        let xvfb_log = fs::File::create(session.join("xvfb.log"))?;
        let mut xvfb = Command::new(XVFB)
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                "1600x1000x24",
                "-nolisten",
                "tcp",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(xvfb_log)
            .process_group(0)
            .spawn()
            .context("starting Xvfb")?;
        let out = xvfb.stdout.take();
        gui.xvfb = Some(xvfb);
        let mut display = String::new();
        BufReader::new(out.context("Xvfb's stdout")?).read_line(&mut display)?;
        let display = display.trim();
        if display.is_empty() || !display.bytes().all(|b| b.is_ascii_digit()) {
            bail!(
                "Xvfb gave no display number; see {}",
                session.join("xvfb.log").display()
            );
        }
        gui.display = format!(":{display}");

        let out = fs::File::create(&log)?;
        let mut pcbnew = Command::new(PCBNEW)
            .arg(board)
            .env("DISPLAY", &gui.display)
            .env("GDK_BACKEND", "x11")
            .env_remove("WAYLAND_DISPLAY")
            .env("KICAD_CONFIG_HOME", &config)
            .env("TMPDIR", &tmp)
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out)
            // `pcbnew-nightly` is a shell script that runs the real binary as its child: the
            // editor gets a process group of its own, which is killed as one.
            .process_group(0)
            .spawn()
            .with_context(|| format!("starting {PCBNEW}"))?;
        let api = KicadApi::connect(&mut pcbnew, PCBNEW, &socket, &log);
        gui.pcbnew = Some(pcbnew);
        gui.api = Some(api?);

        let started = Instant::now();
        gui.document = loop {
            let docs = gui.api().request(&json!({
                "@type": "type.googleapis.com/kiapi.common.commands.GetOpenDocuments",
                "type": "DOCTYPE_PCB",
            }))?;
            if let Some(document) = docs.pointer("/documents/0") {
                break document.clone();
            }
            if started.elapsed() > OPEN_FOR {
                bail!(
                    "{PCBNEW} didn't open {} within {OPEN_FOR:?}; see {}",
                    board.display(),
                    log.display()
                );
            }
            sleep(Duration::from_millis(200));
        };
        Ok(gui)
    }

    /// Makes the editor's selection exactly the items `ids` names (`ClearSelection`, then
    /// `AddToSelection`). Fails if any isn't selected after.
    pub fn select(&mut self, ids: &[String]) -> anyhow::Result<()> {
        let header = json!({"document": self.document});
        self.api().request(&json!({
            "@type": "type.googleapis.com/kiapi.common.commands.ClearSelection",
            "header": header,
        }))?;
        let reply = self.api().request(&json!({
            "@type": "type.googleapis.com/kiapi.common.commands.AddToSelection",
            "header": header,
            "items": ids.iter().map(|id| json!({"value": id})).collect::<Vec<_>>(),
        }))?;
        let selected: Vec<&str> = reply
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            // A field's `id` is its field number; its UUID is its text's.
            .filter_map(|item| {
                item.pointer("/id/value")
                    .or_else(|| item.pointer("/text/id/value"))
                    .and_then(Value::as_str)
            })
            .collect();
        let missing: Vec<&String> = ids
            .iter()
            .filter(|id| !selected.contains(&id.as_str()))
            .collect();
        if !missing.is_empty() || selected.len() != ids.len() {
            bail!("selecting {ids:?} selected {selected:?}");
        }
        Ok(())
    }

    /// Runs one of the editor's actions, such as `pcbnew.InteractiveEdit.rotateCcw`, and fails
    /// unless KiCad answers `RAS_OK`. Two kinds of action can't make a pair, and each ends the
    /// session with an error naming it: one that doesn't return within 10 s (a dialog, or a move
    /// run inside the request), and one that returns but leaves an interactive tool running,
    /// which KiCad shows by answering the next request `AS_BUSY`. With `key_follows`, a key step
    /// comes next to end such a tool, so a running tool is let be; the pointer is put over the
    /// canvas first, where the tool reads it and where the key goes.
    pub fn run_action(&mut self, name: &str, key_follows: bool) -> anyhow::Result<()> {
        if key_follows {
            xtest::send(&self.display, Some(CANVAS), None)?;
        }
        let request = json!({
            "@type": "type.googleapis.com/kiapi.common.commands.RunAction",
            "action": name,
        });
        let reply = match self.api().request_within(&request, ACTION_FOR) {
            Ok(reply) => reply,
            Err(e) => {
                let timed_out = self.api().is_broken();
                self.stop();
                if timed_out {
                    bail!(
                        "the action {name} didn't return within {ACTION_FOR:?}: it opens a dialog \
                         or starts an interactive tool, so the pair can't be made with it"
                    );
                }
                return Err(e.context(format!("running the action {name}")));
            }
        };
        match reply.get("status").and_then(Value::as_str) {
            Some("RAS_OK") => {
                if !key_follows && self.busy()? {
                    self.stop();
                    bail!(
                        "the action {name} started an interactive tool, which waits for the \
                         mouse and leaves KiCad busy, so the pair can't be made with it; a `key` \
                         step after it may end the tool"
                    );
                }
                Ok(())
            }
            status => bail!(
                "the action {name} gave {}: {}",
                status.unwrap_or("no status"),
                match status {
                    Some("RAS_INVALID") => "the board editor has no such action",
                    _ => "KiCad didn't run it",
                }
            ),
        }
    }

    /// Presses the key `keysym` (an X keysym name, such as `Return`) on the editor's display,
    /// with the pointer where the last action left it, then waits up to 10 s for any tool it ends
    /// to finish. Fails, ending the session, if KiCad is still busy then.
    pub fn press_key(&mut self, keysym: &str) -> anyhow::Result<()> {
        xtest::send(&self.display, None, Some(keysym))?;
        let started = Instant::now();
        while self.busy()? {
            if started.elapsed() > ACTION_FOR {
                self.stop();
                bail!("KiCad was still busy {ACTION_FOR:?} after the key {keysym}");
            }
            sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    /// Whether the editor answers busy: `GetBoardBoundingBox` is read-only and checks whether
    /// a tool is running (`GetSelection` doesn't). It is asked once, with no retry: a tool
    /// waiting for the mouse stays busy for as long as it waits.
    fn busy(&mut self) -> anyhow::Result<bool> {
        let probe = json!({
            "@type": "type.googleapis.com/kiapi.board.commands.GetBoardBoundingBox",
            "board": self.document,
            "mode": "BBBM_ALL_ITEMS",
        });
        self.api().answers_busy(&probe)
    }

    /// The connection to the editor's API.
    pub fn api(&mut self) -> &mut KicadApi {
        self.api.as_mut().expect("the session is running")
    }

    /// Kills the editor, then the display, by their process groups.
    fn stop(&mut self) {
        self.api = None;
        if let Some(mut pcbnew) = self.pcbnew.take() {
            kicad_ipc::kill(&mut pcbnew);
        }
        if let Some(mut xvfb) = self.xvfb.take() {
            kicad_ipc::kill(&mut xvfb);
        }
    }
}

impl Drop for KicadGui {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The path of `program` on PATH, if it is there.
fn find_program(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

fn copy_dir(from: &Path, to: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let path = entry?.path();
        let target = to.join(path.file_name().context("a file name")?);
        if path.is_dir() {
            copy_dir(&path, &target)?;
        } else {
            fs::copy(&path, &target).with_context(|| format!("copying {}", path.display()))?;
        }
    }
    Ok(())
}
