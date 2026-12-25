// Ported from KiCad: none (Leadframe's own build tooling; a client of KiCad's IPC API)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's board editor as a reference: `pcbnew-nightly` on a virtual display (Xvfb), driven
//! through the API server it runs. The headless server refuses `RunAction` and the selection
//! requests, so edits made by the editor's own actions need the GUI.
//!
//! Each session gets a directory in `target/tmp/kicad-gui/`: a copy of `xtask/kicad-gui-config/`
//! as `KICAD_CONFIG_HOME` (the API server on, a 0.1 mm grid, magnetic snapping off, a 90°
//! rotation step, library tables so the first-run wizard stays shut: the footprint one names
//! KiCad's stock table, the others are empty), and `TMPDIR`,
//! where the editor puts its socket (`kicad/api.sock`). Input goes to the display through XTEST
//! (see `xtest`): keys, for a tool the API can't end, such as duplicate's move, and clicks and
//! typing for the editor's menus and dialogs. Those widgets are found by their labels on an
//! accessibility bus of the session's own (see `a11y`): a `dbus-daemon` with AT-SPI's bus
//! configuration and `at-spi2-registryd`, which GTK in the editor joins through
//! `AT_SPI_BUS_ADDRESS`.

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde_json::{Value, json};

use crate::a11y::{self, Widget};
use crate::kicad_ipc::{self, KicadApi};
use crate::xtest::{self, Clipboard, Input};
use lf_conformance::setup_checks::ShownWidget;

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
/// How long a window or widget may take to appear, and the editor to settle after input.
const WAIT_FOR: Duration = Duration::from_secs(10);
/// How long GTK ignores clicks on a menu it has just opened, with a margin.
const MENU_SHELL_TIMEOUT: Duration = Duration::from_millis(600);
/// AT-SPI's own bus configuration, which the session's bus copies with its socket moved.
const A11Y_CONF: &str = "/usr/share/defaults/at-spi2/accessibility.conf";
const DBUS_DAEMON: &str = "/usr/bin/dbus-daemon";
const REGISTRYD: &str = "/usr/libexec/at-spi2-registryd";

/// A board editor on a virtual display, and a connection to its API. Dropping it kills the
/// editor, then the display.
pub struct KicadGui {
    xvfb: Option<Child>,
    pcbnew: Option<Child>,
    /// The session's accessibility bus and its registry.
    bus: Option<Child>,
    registry: Option<Child>,
    api: Option<KicadApi>,
    document: Value,
    /// The X display the editor is on, such as `:3`.
    display: String,
    /// The accessibility bus's address.
    bus_address: String,
    /// The title the last `window` step waited for, where widgets are looked for first.
    scope: Option<String>,
    /// The CLIPBOARD selection, while a `clipboard` step's text is on it.
    clipboard: Option<Clipboard>,
}

impl KicadGui {
    /// Starts `Xvfb :<free display>` and `pcbnew-nightly <board>` on it, with KICAD_CONFIG_HOME
    /// a copy of `xtask/kicad-gui-config/` in target/tmp (API server on, grid 0.1 mm, magnetic
    /// snapping off, rotation angle 90°), TMPDIR there too, and waits for `GetOpenDocuments`.
    pub fn start(board: &Path) -> anyhow::Result<KicadGui> {
        for program in [XVFB, PCBNEW, DBUS_DAEMON, REGISTRYD] {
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
            bus: None,
            registry: None,
            api: None,
            document: Value::Null,
            display: String::new(),
            bus_address: String::new(),
            scope: None,
            clipboard: None,
        };
        gui.start_bus(&session, &tmp)?;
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
            .env("AT_SPI_BUS_ADDRESS", &gui.bus_address)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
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
        self.settle()?;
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

    /// Starts the session's accessibility bus (`dbus-daemon` with AT-SPI's configuration, its
    /// socket in `tmp`) and `at-spi2-registryd` on it, and waits for the registry to say it runs.
    fn start_bus(&mut self, session: &Path, tmp: &Path) -> anyhow::Result<()> {
        let conf = fs::read_to_string(A11Y_CONF)
            .with_context(|| format!("reading {A11Y_CONF}, from at-spi2-core"))?;
        let listen = format!("<listen>unix:dir={}</listen>", tmp.display());
        let Some(at) = conf.find("<listen>") else {
            bail!("{A11Y_CONF} has no <listen>");
        };
        let close = conf[at..]
            .find("</listen>")
            .context("an unclosed <listen>")?
            + at
            + 9;
        let conf = format!("{}{listen}{}", &conf[..at], &conf[close..]);
        let conf_path = session.join("a11y.conf");
        fs::write(&conf_path, conf)?;
        let mut bus = Command::new(DBUS_DAEMON)
            .arg(format!("--config-file={}", conf_path.display()))
            .args(["--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(session.join("a11y-bus.log"))?)
            .process_group(0)
            .spawn()
            .context("starting the accessibility bus")?;
        let out = bus.stdout.take();
        self.bus = Some(bus);
        let mut address = String::new();
        BufReader::new(out.context("dbus-daemon's stdout")?).read_line(&mut address)?;
        self.bus_address = address.trim().to_string();
        if self.bus_address.is_empty() {
            bail!(
                "the accessibility bus gave no address; see {}",
                session.join("a11y-bus.log").display()
            );
        }
        let mut registry = Command::new(REGISTRYD)
            .env("AT_SPI_BUS_ADDRESS", &self.bus_address)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(session.join("a11y-registry.log"))?)
            .process_group(0)
            .spawn()
            .context("starting at-spi2-registryd")?;
        let out = registry.stdout.take();
        self.registry = Some(registry);
        // It prints one line once it owns its name on the bus.
        let mut line = String::new();
        BufReader::new(out.context("at-spi2-registryd's stdout")?).read_line(&mut line)?;
        if !line.contains("running") {
            bail!(
                "at-spi2-registryd didn't start: {line:?}; see {}",
                session.join("a11y-registry.log").display()
            );
        }
        Ok(())
    }

    /// Runs one of the editor's actions, such as `pcbnew.InteractiveEdit.rotateCcw`, and fails
    /// unless KiCad answers `RAS_OK`. Two kinds of action can't make a pair, and each ends the
    /// session with an error naming it: one that doesn't return within 10 s (a dialog, or a move
    /// run inside the request), and one that returns but leaves an interactive tool running,
    /// which KiCad shows by answering the next request `AS_BUSY`. With `input_follows`, a step
    /// that gives the editor input comes next, which may end such a tool, so a running tool is
    /// let be; the pointer is put over the canvas first, where the tool reads it and where a key
    /// goes.
    pub fn run_action(&mut self, name: &str, input_follows: bool) -> anyhow::Result<()> {
        self.settle()?;
        if input_follows {
            xtest::send(&self.display, &[Input::Move(CANVAS.0, CANVAS.1)])?;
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
                         or starts an interactive tool, so the pair can't be made with it; its \
                         hotkey or menu item may"
                    );
                }
                return Err(e.context(format!("running the action {name}")));
            }
        };
        match reply.get("status").and_then(Value::as_str) {
            Some("RAS_OK") => {
                if !input_follows && self.busy()? {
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

    /// Presses a key, with any modifiers (`shift+r`), on the editor's display, with the pointer
    /// where it is. Whatever the key starts is waited for by the next step that needs the editor
    /// idle (see [`KicadGui::settle`]).
    pub fn press_key(&mut self, combo: &str) -> anyhow::Result<()> {
        xtest::send(&self.display, &[Input::Key(combo)])
    }

    /// Types `text` into whatever has the focus.
    pub fn type_text(&mut self, text: &str) -> anyhow::Result<()> {
        xtest::send(&self.display, &[Input::Text(text)])
    }

    /// Puts `text` on the display's clipboard, where it stays until the session ends or another
    /// `clipboard` step replaces it.
    pub fn set_clipboard(&mut self, text: &str) -> anyhow::Result<()> {
        self.clipboard = None;
        self.clipboard = Some(Clipboard::own(&self.display, text)?);
        Ok(())
    }

    /// Clicks the editor's canvas (the largest window it maps) at the fractions `fx` and `fy`
    /// of its width and height from its top left corner, with the right button if `right`.
    ///
    /// XTEST's click goes where the pointer is when the X server gets it, so it first waits up
    /// to 10 s for the window of the last `window` step to go, as a dialog the step before
    /// closed or hid may still cover the canvas. (Other windows may stay: a tool such as the
    /// item picker shows a small window of its own beside the pointer.) After input (`after_input`), such as Ctrl+V or a dialog's button
    /// that hands over to the canvas, it also waits for the tool that input starts to run: until
    /// KiCad answers busy.
    pub fn click_canvas(
        &mut self,
        fx: f64,
        fy: f64,
        right: bool,
        after_input: bool,
    ) -> anyhow::Result<()> {
        let started = Instant::now();
        loop {
            let windows = a11y::windows(&self.bus_address)?;
            let open = self
                .scope
                .clone()
                .filter(|t| windows.iter().any(|w| w.title.contains(t.as_str())));
            if open.is_none() && (!after_input || self.busy()?) {
                break;
            }
            if started.elapsed() > WAIT_FOR {
                bail!(
                    "the canvas wasn't ready for a click within {WAIT_FOR:?}: {}",
                    match open {
                        Some(title) => format!("the editor still shows {title:?}"),
                        None => "no tool started".to_string(),
                    }
                );
            }
            sleep(Duration::from_millis(100));
        }
        let (x, y, w, h) = xtest::canvas(&self.display)?;
        let at = |origin: i32, size: i32, f: f64| origin + (f64::from(size) * f).round() as i32;
        let button = if right { 3 } else { 1 };
        xtest::send(
            &self.display,
            &[Input::Click(at(x, w, fx), at(y, h, fy), button)],
        )
    }

    /// Waits up to 10 s for the editor to show a window whose title holds `title`, and makes it
    /// the first place the steps after look for their widgets.
    pub fn wait_window(&mut self, title: &str) -> anyhow::Result<()> {
        let started = Instant::now();
        loop {
            let windows = a11y::windows(&self.bus_address)?;
            if windows.iter().any(|w| w.title.contains(title)) {
                self.scope = Some(title.to_string());
                return Ok(());
            }
            if started.elapsed() > WAIT_FOR {
                bail!(
                    "no window titled {title:?} within {WAIT_FOR:?}; the editor shows {:?}",
                    windows.iter().map(|w| &w.title).collect::<Vec<_>>()
                );
            }
            sleep(Duration::from_millis(200));
        }
    }

    /// The one widget `pick` finds, waiting up to 10 s for it: in the window of the last `window`
    /// step first, then in any window the editor shows. `pick` is given a window's widgets in
    /// tree order and gives the indices of those it wants. Fails if it finds several.
    fn find(
        &mut self,
        what: &str,
        pick: impl Fn(&[Widget]) -> Vec<usize>,
    ) -> anyhow::Result<Widget> {
        let started = Instant::now();
        loop {
            // Only what is on the screen can be clicked or typed in.
            let mut windows = a11y::windows(&self.bus_address)?;
            for w in &mut windows {
                w.widgets.retain(|widget| widget.shown);
            }
            let scoped = self
                .scope
                .as_deref()
                .and_then(|t| windows.iter().find(|w| w.title.contains(t)));
            let mut found: Vec<Widget> = scoped
                .map(|w| {
                    pick(&w.widgets)
                        .into_iter()
                        .map(|i| w.widgets[i].clone())
                        .collect()
                })
                .unwrap_or_default();
            if found.is_empty() {
                found = windows
                    .iter()
                    .flat_map(|w| pick(&w.widgets).into_iter().map(|i| w.widgets[i].clone()))
                    .collect();
            }
            match found.len() {
                1 => return Ok(found.remove(0)),
                0 if started.elapsed() < WAIT_FOR => sleep(Duration::from_millis(200)),
                0 => {
                    // What there is instead: the named widgets of the windows looked in.
                    let mut named: Vec<String> = Vec::new();
                    for w in scoped.into_iter().chain(&windows).take(3) {
                        for widget in &w.widgets {
                            let line = format!("{} {:?}", widget.role, widget.name);
                            if !widget.name.is_empty() && !named.contains(&line) {
                                named.push(line);
                            }
                        }
                    }
                    named.truncate(80);
                    bail!(
                        "no {what} within {WAIT_FOR:?}; the editor shows the windows {:?}, with \
                         {named:?}",
                        windows.iter().map(|w| &w.title).collect::<Vec<_>>()
                    )
                }
                n => bail!("{n} widgets are {what}: {found:?}"),
            }
        }
    }

    /// Clicks the widget named `name` (with the role `role`, if given), with the right button if
    /// `right`, `offset` pixels right of and below its middle.
    pub fn click(
        &mut self,
        name: &str,
        role: Option<&str>,
        right: bool,
        (dx, dy): (i32, i32),
    ) -> anyhow::Result<()> {
        let what = match role {
            Some(role) => format!("a {role} named {name:?}"),
            None => format!("a widget named {name:?}"),
        };
        let widget = self.find(&what, |ws| {
            (0..ws.len())
                .filter(|&i| ws[i].name == name && role.is_none_or(|r| ws[i].role == r))
                .collect()
        })?;
        if !widget.enabled {
            bail!("{what} is greyed out");
        }
        let (x, y) = widget.centre();
        xtest::send(
            &self.display,
            &[Input::Click(x + dx, y + dy, if right { 3 } else { 1 })],
        )
    }

    /// Clicks the first widget with the role `role` from the widget named `label` on, in tree
    /// order: a control with no name of its own, such as KiCad's net picker, that a label names.
    pub fn click_after(&mut self, label: &str, role: &str) -> anyhow::Result<()> {
        let widget = self.after_label(label, &[role])?;
        let (x, y) = widget.centre();
        xtest::send(&self.display, &[Input::Click(x, y, 1)])
    }

    /// The first widget with one of `roles` from the widget named `label` on, in tree order: the
    /// text box or drop-down list a label names, or the widget itself when it has the role, as a
    /// search box named by its placeholder does.
    fn after_label(&mut self, label: &str, roles: &[&str]) -> anyhow::Result<Widget> {
        let what = format!("a {} after {label:?}", roles.join(" or "));
        self.find(&what, |ws| {
            ws.iter()
                .position(|w| w.name == label || w.text.as_deref() == Some(label))
                .and_then(|at| (at..ws.len()).find(|&i| roles.contains(&ws[i].role.as_str())))
                .into_iter()
                .collect()
        })
    }

    /// The text box after the widget named `label`, past `skip` others, in tree order.
    fn text_after(&mut self, label: &str, skip: usize) -> anyhow::Result<Widget> {
        if skip == 0 {
            return self.after_label(label, &["text"]);
        }
        let what = format!("text box {} after {label:?}", skip + 1);
        self.find(&what, |ws| {
            ws.iter()
                .position(|w| w.name == label || w.text.as_deref() == Some(label))
                .and_then(|at| (at..ws.len()).filter(|&i| ws[i].role == "text").nth(skip))
                .into_iter()
                .collect()
        })
    }

    /// The cells of the table after the label `label`, in the table's order, rows scrolled out
    /// of it included: those after the label up to the first widget that isn't a cell. Waits up
    /// to 10 s for the table to have cells and to give the same cells on two looks running.
    pub fn table(&mut self, label: &str) -> anyhow::Result<Vec<String>> {
        let started = Instant::now();
        let mut last: Option<Vec<String>> = None;
        loop {
            let windows = a11y::windows(&self.bus_address)?;
            let cells: Vec<String> = windows
                .iter()
                .find_map(|w| {
                    let at = w.widgets.iter().position(|x| x.shown && x.name == label)?;
                    let rest = &w.widgets[at + 1..];
                    // The table itself, then its cells.
                    let rest = rest.iter().skip_while(|x| x.role != "table cell");
                    Some(
                        rest.take_while(|x| x.role == "table cell")
                            .map(|x| x.name.clone())
                            .collect(),
                    )
                })
                .unwrap_or_default();
            if !cells.is_empty() && last.as_ref() == Some(&cells) {
                return Ok(cells);
            }
            if started.elapsed() > WAIT_FOR {
                bail!("no table with steady cells after {label:?} within {WAIT_FOR:?}");
            }
            last = Some(cells);
            sleep(Duration::from_millis(200));
        }
    }

    /// What the window whose title holds `title` shows: its labels, text boxes, drop-down lists,
    /// spin boxes, check boxes and radio buttons on the screen, in tree order, once two looks
    /// running give the same. Waits up to 10 s for that.
    pub fn widgets(&mut self, title: &str) -> anyhow::Result<Vec<ShownWidget>> {
        let started = Instant::now();
        let mut last: Option<Vec<ShownWidget>> = None;
        loop {
            let windows = a11y::windows(&self.bus_address)?;
            let Some(window) = windows.iter().find(|w| w.title.contains(title)) else {
                bail!(
                    "no window titled {title:?}; the editor shows {:?}",
                    windows.iter().map(|w| &w.title).collect::<Vec<_>>()
                );
            };
            let shown: Vec<ShownWidget> = window
                .widgets
                .iter()
                .filter(|w| w.shown && SHOWN_ROLES.contains(&w.role.as_str()))
                // A label without text names nothing.
                .filter(|w| w.role != "label" || !w.name.is_empty())
                .map(|w| ShownWidget {
                    role: w.role.clone(),
                    name: w.name.clone(),
                    value: match w.role.as_str() {
                        "check box" | "radio button" | "toggle button" => {
                            if w.checked { "ticked" } else { "unticked" }.to_string()
                        }
                        // A label's text is its name.
                        "label" => String::new(),
                        _ => w.text.clone().unwrap_or_default(),
                    },
                    enabled: w.enabled,
                })
                .collect();
            if !shown.is_empty() && last.as_ref() == Some(&shown) {
                return Ok(shown);
            }
            if started.elapsed() > WAIT_FOR {
                bail!("the widgets of {title:?} didn't settle within {WAIT_FOR:?}");
            }
            last = Some(shown);
            sleep(Duration::from_millis(300));
        }
    }

    /// The rows of the footprint chooser's tree, in its order, rows scrolled out of it included:
    /// for each, whether it is a library (a row that can expand) and whether it is selected.
    /// Its cells have no names (KiCad draws them itself), so only these states can be read.
    fn chooser_rows(&mut self) -> anyhow::Result<Vec<ChooserRow>> {
        let windows = a11y::windows(&self.bus_address)?;
        let Some(window) = windows.iter().find(|w| w.title.contains(CHOOSER)) else {
            bail!("the footprint chooser isn't open");
        };
        let Some(at) = window.widgets.iter().position(|w| w.role == "tree table") else {
            bail!("the footprint chooser shows no tree");
        };
        let rest = &window.widgets[at + 1..];
        let columns = rest
            .iter()
            .take_while(|w| w.role == "table column header")
            .count()
            .max(1);
        let cells: Vec<&Widget> = rest
            .iter()
            .skip_while(|w| w.role == "table column header")
            .take_while(|w| w.role == "table cell")
            .collect();
        Ok(cells
            .chunks(columns)
            .map(|row| ChooserRow {
                library: row[0].expandable,
                selected: row.iter().any(|c| c.selected),
            })
            .collect())
    }

    /// Waits up to 10 s for the chooser's rows to differ from `before` and give the same rows
    /// on two looks running: the tree after a search, which KiCad runs 200 ms after the last
    /// key.
    fn chooser_rows_after(&mut self, before: &[ChooserRow]) -> anyhow::Result<Vec<ChooserRow>> {
        let started = Instant::now();
        let mut last: Option<Vec<ChooserRow>> = None;
        loop {
            sleep(Duration::from_millis(250));
            let rows = self.chooser_rows()?;
            if rows != before && last.as_ref().is_some_and(|l| same_shape(l, &rows)) {
                return Ok(rows);
            }
            if started.elapsed() > WAIT_FOR {
                bail!("the footprint chooser's tree didn't settle within {WAIT_FOR:?}");
            }
            last = Some(rows);
        }
    }

    /// The footprint KiCad's chooser lists `index`-th (from 0) for `query`, as `Lib:Name`, or
    /// `None` when it lists fewer.
    ///
    /// Opens the chooser (Place > Place Footprints), types the query, and moves the selection
    /// from the search box with Up and Down to the `index`-th footprint row, library rows
    /// skipped. Return picks it, and the place tool selects the footprint it attaches to the
    /// pointer, which `GetSelection` gives while the tool runs. Two Escapes cancel it, so the
    /// board doesn't change. Each pick goes in the chooser's history, whose "Recently Used"
    /// group heads the tree after: `picked` footprints picked before in this session, all
    /// matching the query, so the group must hold `min(picked, 7)` of them, and is skipped.
    pub fn chooser_pick(
        &mut self,
        query: &str,
        index: usize,
        picked: usize,
    ) -> anyhow::Result<Option<String>> {
        self.menu(&["Place", "Place Footprints"])?;
        self.wait_window(CHOOSER)?;
        // The tree as it opens, before the search.
        let mut before = self.chooser_rows()?;
        loop {
            sleep(Duration::from_millis(250));
            let again = self.chooser_rows()?;
            if again == before && !again.is_empty() {
                break;
            }
            before = again;
        }
        self.fill("Search", query, 0)?;
        let rows = self.chooser_rows_after(&before)?;

        // The rows by library: each library row and the footprint rows under it.
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            if row.library {
                groups.push(Vec::new());
            } else if let Some(group) = groups.last_mut() {
                group.push(at);
            } else {
                bail!("the chooser's tree starts with a footprint row, outside any library");
            }
        }
        let recent = picked.min(RECENT_SHOWN);
        if recent > 0 {
            let first = groups.first().map_or(0, Vec::len);
            if first != recent {
                bail!(
                    "after {picked} pick(s) the chooser's first group should be Recently Used \
                     with {recent} footprint(s), but it has {first}"
                );
            }
            groups.remove(0);
        }
        let Some(&target) = groups.iter().flatten().nth(index) else {
            // Cancel closes the chooser, and Escape ends the place tool.
            self.click("Cancel", Some("button"), false, (0, 0))?;
            self.wait_gone(CHOOSER)?;
            xtest::send(&self.display, &[Input::Key("Escape")])?;
            self.settle()?;
            return Ok(None);
        };

        let started = Instant::now();
        loop {
            let rows = self.chooser_rows()?;
            let selected = rows.iter().position(|r| r.selected);
            if selected == Some(target) {
                break;
            }
            if started.elapsed() > WAIT_FOR {
                bail!("the chooser's selection is on row {selected:?}, not {target}");
            }
            let keys: Vec<Input> = match selected {
                // With nothing selected, Down selects KiCad's current row.
                None => vec![Input::Key("Down")],
                Some(at) if at < target => vec![Input::Key("Down"); target - at],
                Some(at) => vec![Input::Key("Up"); at - target],
            };
            xtest::send(&self.display, &keys)?;
            sleep(Duration::from_millis(200));
        }
        xtest::send(&self.display, &[Input::Key("Return")])?;

        let started = Instant::now();
        let lib_id = loop {
            let windows = a11y::windows(&self.bus_address)?;
            if !windows.iter().any(|w| w.title.contains(CHOOSER)) {
                let header = json!({"document": self.document});
                let reply = self.api().request(&json!({
                    "@type": "type.googleapis.com/kiapi.common.commands.GetSelection",
                    "header": header,
                }))?;
                let id = reply.pointer("/items/0/definition/id");
                if let Some((lib, name)) = id.and_then(|id| {
                    Some((
                        id.get("library_nickname")?.as_str()?,
                        id.get("entry_name")?.as_str()?,
                    ))
                }) {
                    break format!("{lib}:{name}");
                }
            }
            if started.elapsed() > WAIT_FOR {
                bail!("no footprint followed the pointer {WAIT_FOR:?} after picking row {target}");
            }
            sleep(Duration::from_millis(200));
        };
        // The first Escape drops the footprint, the second ends the place tool.
        xtest::send(&self.display, &[Input::Key("Escape")])?;
        sleep(Duration::from_millis(300));
        xtest::send(&self.display, &[Input::Key("Escape")])?;
        self.settle()?;
        Ok(Some(lib_id))
    }

    /// Waits up to 10 s for no window titled with `title` to show.
    pub fn wait_gone(&mut self, title: &str) -> anyhow::Result<()> {
        let started = Instant::now();
        while a11y::windows(&self.bus_address)?
            .iter()
            .any(|w| w.title.contains(title))
        {
            if started.elapsed() > WAIT_FOR {
                bail!("the window {title:?} stayed open for {WAIT_FOR:?}");
            }
            sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    /// Replaces the text of the text box after the label `label`, past `skip` others, with
    /// `text`: a click in it, Ctrl+A and the text typed. Fails unless the box then holds `text`.
    pub fn fill(&mut self, label: &str, text: &str, skip: usize) -> anyhow::Result<()> {
        let field = self.text_after(label, skip)?;
        let (x, y) = field.centre();
        xtest::send(
            &self.display,
            &[
                Input::Click(x, y, 1),
                Input::Key("ctrl+a"),
                Input::Text(text),
            ],
        )?;
        let started = Instant::now();
        loop {
            let now = self.text_after(label, skip)?;
            if now.text.as_deref() == Some(text) {
                return Ok(());
            }
            if started.elapsed() > WAIT_FOR {
                bail!(
                    "the text box after {label:?} holds {:?}, not {text:?}",
                    now.text
                );
            }
            sleep(Duration::from_millis(200));
        }
    }

    /// Ticks (`value` true) or unticks the check box named `name`, or selects the radio button,
    /// by clicking it if it isn't so already. Fails unless it is so after.
    pub fn check(&mut self, name: &str, value: bool) -> anyhow::Result<()> {
        let pick = |ws: &[Widget]| -> Vec<usize> {
            (0..ws.len())
                .filter(|&i| {
                    ws[i].name == name
                        && matches!(ws[i].role.as_str(), "check box" | "radio button")
                })
                .collect()
        };
        let what = format!("a check box or radio button named {name:?}");
        let widget = self.find(&what, pick)?;
        if widget.checked != value {
            if !widget.enabled {
                bail!("{what} is greyed out");
            }
            let (x, y) = widget.centre();
            xtest::send(&self.display, &[Input::Click(x, y, 1)])?;
        }
        let started = Instant::now();
        while self.find(&what, pick)?.checked != value {
            if started.elapsed() > WAIT_FOR {
                bail!(
                    "{what} isn't {} after a click",
                    if value { "ticked" } else { "unticked" }
                );
            }
            sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    /// Picks `item` in the drop-down list after the label `label`: a click opens it, and a
    /// click on the item picks it. Fails unless the list then shows `item`.
    pub fn choose(&mut self, label: &str, item: &str) -> anyhow::Result<()> {
        let list = self.after_label(label, &["combo box"])?;
        if list.name == item {
            return Ok(());
        }
        let (x, y) = list.centre();
        xtest::send(&self.display, &[Input::Click(x, y, 1)])?;
        let entry = self.find(&format!("a menu item named {item:?}"), |ws| {
            (0..ws.len())
                .filter(|&i| ws[i].name == item && ws[i].role == "menu item")
                .collect()
        })?;
        let (x, y) = entry.centre();
        xtest::send(&self.display, &[Input::Click(x, y, 1)])?;
        let started = Instant::now();
        loop {
            let now = self.after_label(label, &["combo box"])?;
            if now.name == item {
                return Ok(());
            }
            if started.elapsed() > WAIT_FOR {
                bail!(
                    "the list after {label:?} shows {:?}, not {item:?}",
                    now.name
                );
            }
            sleep(Duration::from_millis(200));
        }
    }

    /// Opens the menu bar's menu `path[0]` and clicks each item of `path` after it in turn. A
    /// submenu is opened with the Right key, as GTK opens one on a click only while the
    /// pointer moves.
    pub fn menu(&mut self, path: &[&str]) -> anyhow::Result<()> {
        let Some((leaf, menus)) = path.split_last() else {
            bail!("an empty menu path");
        };
        for (at, name) in menus.iter().enumerate() {
            let widget = self.find(&format!("a menu named {name:?}"), |ws| {
                (0..ws.len())
                    .filter(|&i| ws[i].name == *name && ws[i].role == "menu")
                    .collect()
            })?;
            let (x, y) = widget.centre();
            let mut inputs = vec![Input::Click(x, y, 1)];
            if at > 0 {
                inputs.push(Input::Key("Right"));
            }
            xtest::send(&self.display, &inputs)?;
            let opened = Instant::now();
            self.steady(path[at + 1])?;
            // GTK ignores a click on a menu it opened less than `MENU_SHELL_TIMEOUT` (500 ms)
            // before (`gtk_menu_shell_button_release`), so this much has to pass whatever the
            // look shows.
            if let Some(left) = MENU_SHELL_TIMEOUT.checked_sub(opened.elapsed()) {
                sleep(left);
            }
        }
        self.click(leaf, None, false, (0, 0))
    }

    /// Waits up to 10 s for the one widget named `name` to stay in the same place on two looks
    /// 150 ms apart: GTK places a menu once it is mapped, and its items' places before that are
    /// stale.
    fn steady(&mut self, name: &str) -> anyhow::Result<()> {
        let started = Instant::now();
        let what = format!("a widget named {name:?}");
        let mut last = None;
        loop {
            let widget = self.find(&what, |ws| {
                (0..ws.len()).filter(|&i| ws[i].name == name).collect()
            })?;
            let place = (widget.x, widget.y, widget.width, widget.height);
            if last == Some(place) {
                return Ok(());
            }
            if started.elapsed() > WAIT_FOR {
                bail!("{what} kept moving for {WAIT_FOR:?}");
            }
            last = Some(place);
            sleep(Duration::from_millis(150));
        }
    }

    /// Waits up to 10 s for the editor to be idle: no window open but the editor's own, and no
    /// tool running (KiCad doesn't answer busy). Steps that use the API, and the save at the
    /// end, wait for this, so a dialog or tool that input started has finished first.
    pub fn settle(&mut self) -> anyhow::Result<()> {
        let started = Instant::now();
        loop {
            let windows = a11y::windows(&self.bus_address)?;
            let others: Vec<&String> = windows
                .iter()
                .map(|w| &w.title)
                .filter(|t| !t.ends_with("PCB Editor"))
                .collect();
            if others.is_empty() && !self.busy()? {
                self.scope = None;
                return Ok(());
            }
            if started.elapsed() > WAIT_FOR {
                self.stop();
                bail!(
                    "KiCad wasn't idle {WAIT_FOR:?} after the last step: {}",
                    if others.is_empty() {
                        "a tool is still running".to_string()
                    } else {
                        format!("it still shows {others:?}")
                    }
                );
            }
            sleep(Duration::from_millis(200));
        }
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

    /// Kills the editor, the display and the accessibility bus, by their process groups.
    fn stop(&mut self) {
        self.api = None;
        self.clipboard = None;
        for child in [
            &mut self.pcbnew,
            &mut self.xvfb,
            &mut self.registry,
            &mut self.bus,
        ] {
            if let Some(mut child) = child.take() {
                kicad_ipc::kill(&mut child);
            }
        }
    }
}

impl Drop for KicadGui {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The roles a `save_widgets` step writes: the controls a page shows values in, and the labels
/// that name them.
const SHOWN_ROLES: &[&str] = &[
    "label",
    "text",
    "combo box",
    "spin button",
    "check box",
    "radio button",
    "toggle button",
    "table cell",
];

/// The footprint chooser's window title, which goes on with the number of items it loaded.
const CHOOSER: &str = "Footprint Chooser";
/// How many footprints the chooser's "Recently Used" group shows at most: its history keeps 8,
/// less one (`AddFootprintToHistory` in `pcbnew/footprint_chooser_frame.cpp`).
const RECENT_SHOWN: usize = 7;

/// A row of the footprint chooser's tree.
#[derive(Debug, Clone, PartialEq)]
struct ChooserRow {
    /// A library row, which can expand, rather than a footprint.
    library: bool,
    selected: bool,
}

/// Whether two looks at the tree give the same rows, whatever is selected.
fn same_shape(a: &[ChooserRow], b: &[ChooserRow]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.library == y.library)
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
