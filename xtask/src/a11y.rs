// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board editor's windows and widgets as the accessibility bus (AT-SPI) shows them, so a
//! pair can find a dialog's button, check box, text box or list by its label and click it
//! through XTEST. GTK puts every native widget on the bus; KiCad's canvas and other drawn
//! controls have no children there.
//!
//! `libatspi` keeps a cache that only its main loop updates, and connects to one bus per
//! process, so each look is a child process: `xtask kicad-gui-a11y`, with `AT_SPI_BUS_ADDRESS`
//! naming the session's bus, which prints the tree as JSON. `libatspi`, `libgobject` and
//! `libglib` are opened with `dlopen`, as XTEST's libraries are.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::process::Command;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::xtest::Library;

/// One widget: its role (`push button`, `check box`, `text`, `label`, `combo box`,
/// `menu item`, `table cell`...), its name (a button's or check box's label, a combo box's
/// current item), where it is on the screen, and its text if it has any.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Widget {
    pub role: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub checked: bool,
    pub focused: bool,
    pub enabled: bool,
    pub text: Option<String>,
    /// Whether it is on the screen. Only a table's cells are listed when they aren't: a long
    /// list's rows scrolled out of it, which a pair can read but not click.
    #[serde(default = "shown")]
    pub shown: bool,
    /// Whether it is selected, as a list's row is.
    #[serde(default)]
    pub selected: bool,
    /// Whether it can be expanded: a tree row with children.
    #[serde(default)]
    pub expandable: bool,
}

fn shown() -> bool {
    true
}

impl Widget {
    /// The middle of the widget, on the screen.
    pub fn centre(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }
}

/// A window the editor shows, with its widgets in tree order, those it doesn't show left out
/// but for a table's cells.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Window {
    pub title: String,
    pub widgets: Vec<Widget>,
}

/// The windows the editor (the application `pcbnew` on the bus at `bus`) shows, by asking a
/// child process.
pub fn windows(bus: &str) -> anyhow::Result<Vec<Window>> {
    let exe = std::env::current_exe().context("finding xtask's own binary")?;
    let out = Command::new(exe)
        .arg("kicad-gui-a11y")
        .env("AT_SPI_BUS_ADDRESS", bus)
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .output()
        .context("running xtask kicad-gui-a11y")?;
    if !out.status.success() {
        bail!(
            "xtask kicad-gui-a11y failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    serde_json::from_slice(&out.stdout).context("reading xtask kicad-gui-a11y's answer")
}

/// `xtask kicad-gui-a11y`: prints [`windows`]' answer for the bus `AT_SPI_BUS_ADDRESS` names.
pub fn print_windows() -> Result<(), String> {
    let found = look().map_err(|e| format!("{e:#}"))?;
    println!(
        "{}",
        serde_json::to_string(&found).map_err(|e| e.to_string())?
    );
    Ok(())
}

type Accessible = c_void;
type GetDesktop = unsafe extern "C" fn(c_int) -> *mut Accessible;
type ChildCount = unsafe extern "C" fn(*mut Accessible, *mut c_void) -> c_int;
type ChildAt = unsafe extern "C" fn(*mut Accessible, c_int, *mut c_void) -> *mut Accessible;
type GetString = unsafe extern "C" fn(*mut Accessible, *mut c_void) -> *mut c_char;
type GetIface = unsafe extern "C" fn(*mut Accessible) -> *mut c_void;
type StateContains = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type Extents = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void) -> *mut Rect;
type TextOf = unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut c_void) -> *mut c_char;
type Unref = unsafe extern "C" fn(*mut c_void);

/// `AtspiRect`.
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

// `AtspiStateType` and `AtspiCoordType` values.
const STATE_CHECKED: c_int = 4;
const STATE_EXPANDABLE: c_int = 9;
const STATE_FOCUSED: c_int = 12;
const STATE_SELECTED: c_int = 23;
const STATE_SENSITIVE: c_int = 24;
const STATE_SHOWING: c_int = 25;
const COORD_SCREEN: c_int = 0;

/// The functions of `libatspi` and GLib that a look needs.
struct Api {
    child_count: ChildCount,
    child_at: ChildAt,
    name: GetString,
    role_name: GetString,
    state_set: GetIface,
    contains: StateContains,
    component: GetIface,
    extents: Extents,
    text_iface: GetIface,
    text: TextOf,
    unref: Unref,
    free: Unref,
}

impl Api {
    /// A string `get` returns, freed after.
    ///
    /// # Safety
    /// `node` is a live accessible and `get` one of `libatspi`'s string getters.
    unsafe fn string(&self, get: GetString, node: *mut Accessible) -> String {
        // SAFETY: the caller vouches for `node` and `get`; a null error pointer is allowed.
        let s = unsafe { get(node, std::ptr::null_mut()) };
        if s.is_null() {
            return String::new();
        }
        // SAFETY: not null, so a C string `libatspi` gave us to free.
        let out = unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned();
        unsafe { (self.free)(s.cast()) };
        out
    }

    /// Walks `node` and the children it shows, adding each to `out`. In a table (`in_table`)
    /// every cell is added, those it doesn't show marked so.
    ///
    /// # Safety
    /// `node` is a live accessible, released by the caller.
    unsafe fn walk(&self, node: *mut Accessible, in_table: bool, out: &mut Vec<Widget>) {
        // SAFETY: `node` is live; every object got here is released before returning.
        unsafe {
            let states = (self.state_set)(node);
            let has = |state| !states.is_null() && (self.contains)(states, state) != 0;
            let (showing, checked, focused, enabled) = (
                has(STATE_SHOWING),
                has(STATE_CHECKED),
                has(STATE_FOCUSED),
                has(STATE_SENSITIVE),
            );
            let (selected, expandable) = (has(STATE_SELECTED), has(STATE_EXPANDABLE));
            if !states.is_null() {
                (self.unref)(states);
            }
            if !showing && !in_table {
                return;
            }
            let (mut x, mut y, mut width, mut height) = (0, 0, 0, 0);
            let component = (self.component)(node);
            if !component.is_null() {
                let rect = (self.extents)(component, COORD_SCREEN, std::ptr::null_mut());
                if !rect.is_null() {
                    (x, y, width, height) = ((*rect).x, (*rect).y, (*rect).width, (*rect).height);
                    (self.free)(rect.cast());
                }
                (self.unref)(component);
            }
            let mut text = None;
            let iface = (self.text_iface)(node);
            if !iface.is_null() {
                let s = (self.text)(iface, 0, -1, std::ptr::null_mut());
                if !s.is_null() {
                    text = Some(CStr::from_ptr(s).to_string_lossy().into_owned());
                    (self.free)(s.cast());
                }
                (self.unref)(iface);
            }
            // A row scrolled out of a list says it shows but has no place on the screen.
            let on_screen = showing && x != c_int::MIN;
            if !on_screen && !in_table {
                return;
            }
            let role = self.string(self.role_name, node);
            out.push(Widget {
                name: self.string(self.name, node),
                role: role.clone(),
                x,
                y,
                width,
                height,
                checked,
                focused,
                enabled,
                text,
                shown: on_screen,
                selected,
                expandable,
            });
            if !on_screen {
                return;
            }
            let table = matches!(role.as_str(), "table" | "tree table" | "tree");
            // The menu bar's closed menus aren't shown, so it costs little to walk.
            let count = (self.child_count)(node, std::ptr::null_mut());
            for i in 0..count.max(0) {
                let child = (self.child_at)(node, i, std::ptr::null_mut());
                if !child.is_null() {
                    self.walk(child, table, out);
                    (self.unref)(child);
                }
            }
        }
    }
}

fn look() -> anyhow::Result<Vec<Window>> {
    let atspi = Library::open("libatspi.so.0")?;
    let gobject = Library::open("libgobject-2.0.so.0")?;
    let glib = Library::open("libglib-2.0.so.0")?;
    // SAFETY: each type is the function's prototype in the atspi, GObject or GLib headers.
    let (init, desktop, api) = unsafe {
        (
            atspi.get::<unsafe extern "C" fn() -> c_int>("atspi_init")?,
            atspi.get::<GetDesktop>("atspi_get_desktop")?,
            Api {
                child_count: atspi.get("atspi_accessible_get_child_count")?,
                child_at: atspi.get("atspi_accessible_get_child_at_index")?,
                name: atspi.get("atspi_accessible_get_name")?,
                role_name: atspi.get("atspi_accessible_get_role_name")?,
                state_set: atspi.get("atspi_accessible_get_state_set")?,
                contains: atspi.get("atspi_state_set_contains")?,
                component: atspi.get("atspi_accessible_get_component_iface")?,
                extents: atspi.get("atspi_component_get_extents")?,
                text_iface: atspi.get("atspi_accessible_get_text_iface")?,
                text: atspi.get("atspi_text_get_text")?,
                unref: gobject.get("g_object_unref")?,
                free: glib.get("g_free")?,
            },
        )
    };
    let mut found = Vec::new();
    // SAFETY: `atspi_init` comes first; every accessible got is released.
    unsafe {
        if init() > 1 {
            bail!("atspi_init failed");
        }
        let root = desktop(0);
        if root.is_null() {
            bail!("the accessibility bus has no desktop: is AT_SPI_BUS_ADDRESS right?");
        }
        for a in 0..(api.child_count)(root, std::ptr::null_mut()).max(0) {
            let app = (api.child_at)(root, a, std::ptr::null_mut());
            if app.is_null() {
                continue;
            }
            if api.string(api.name, app) == "pcbnew" {
                for w in 0..(api.child_count)(app, std::ptr::null_mut()).max(0) {
                    let window = (api.child_at)(app, w, std::ptr::null_mut());
                    if window.is_null() {
                        continue;
                    }
                    let mut widgets = Vec::new();
                    api.walk(window, false, &mut widgets);
                    if !widgets.is_empty() {
                        found.push(Window {
                            title: widgets[0].name.clone(),
                            widgets,
                        });
                    }
                    (api.unref)(window);
                }
            }
            (api.unref)(app);
        }
        (api.unref)(root);
    }
    Ok(found)
}
