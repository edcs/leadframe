// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Input on an X display through the XTEST extension, for the board editor under Xvfb: pointer
//! moves, clicks, keys and typed text. Also the editor's canvas, found as the largest window the
//! editor maps, and the CLIPBOARD selection, owned for as long as a [`Clipboard`] lives so the
//! editor can paste its text. `libX11` and `libXtst` are opened when they are needed, not
//! linked, so xtask builds and runs without them.

use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle, sleep};
use std::time::Duration;

use anyhow::{Context, bail};

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *mut c_char;
}

const RTLD_NOW: c_int = 2;

type Display = c_void;
type Window = c_ulong;
type Atom = c_ulong;
type XOpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut Display;
type XCloseDisplay = unsafe extern "C" fn(*mut Display) -> c_int;
type XSync = unsafe extern "C" fn(*mut Display, c_int) -> c_int;
type XStringToKeysym = unsafe extern "C" fn(*const c_char) -> c_ulong;
type XKeysymToKeycode = unsafe extern "C" fn(*mut Display, c_ulong) -> u8;
type XKeycodeToKeysym = unsafe extern "C" fn(*mut Display, u8, c_int) -> c_ulong;
type XTestFakeKeyEvent = unsafe extern "C" fn(*mut Display, c_uint, c_int, c_ulong) -> c_int;
type XTestFakeButtonEvent = unsafe extern "C" fn(*mut Display, c_uint, c_int, c_ulong) -> c_int;
type XTestFakeMotionEvent =
    unsafe extern "C" fn(*mut Display, c_int, c_int, c_int, c_ulong) -> c_int;
type XDefaultRootWindow = unsafe extern "C" fn(*mut Display) -> Window;
type XQueryTree = unsafe extern "C" fn(
    *mut Display,
    Window,
    *mut Window,
    *mut Window,
    *mut *mut Window,
    *mut c_uint,
) -> c_int;
type XGetWindowAttributes =
    unsafe extern "C" fn(*mut Display, Window, *mut WindowAttributes) -> c_int;
type XTranslateCoordinates = unsafe extern "C" fn(
    *mut Display,
    Window,
    Window,
    c_int,
    c_int,
    *mut c_int,
    *mut c_int,
    *mut Window,
) -> c_int;
type XFree = unsafe extern "C" fn(*mut c_void) -> c_int;
type XInternAtom = unsafe extern "C" fn(*mut Display, *const c_char, c_int) -> Atom;
type XCreateSimpleWindow = unsafe extern "C" fn(
    *mut Display,
    Window,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_uint,
    c_ulong,
    c_ulong,
) -> Window;
type XSetSelectionOwner = unsafe extern "C" fn(*mut Display, Atom, Window, c_ulong) -> c_int;
type XGetSelectionOwner = unsafe extern "C" fn(*mut Display, Atom) -> Window;
type XPending = unsafe extern "C" fn(*mut Display) -> c_int;
type XNextEvent = unsafe extern "C" fn(*mut Display, *mut [c_long; 24]) -> c_int;
type XChangeProperty =
    unsafe extern "C" fn(*mut Display, Window, Atom, Atom, c_int, c_int, *const u8, c_int) -> c_int;
type XSendEvent =
    unsafe extern "C" fn(*mut Display, Window, c_int, c_long, *mut [c_long; 24]) -> c_int;

/// `XWindowAttributes`.
#[repr(C)]
struct WindowAttributes {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border_width: c_int,
    depth: c_int,
    visual: *mut c_void,
    root: Window,
    class: c_int,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    colormap: c_ulong,
    map_installed: c_int,
    map_state: c_int,
    all_event_masks: c_long,
    your_event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    screen: *mut c_void,
}

const IS_VIEWABLE: c_int = 2;

/// A shared library opened with `dlopen`, closed when dropped.
pub struct Library(*mut c_void);

impl Library {
    pub fn open(name: &str) -> anyhow::Result<Library> {
        let c = CString::new(name)?;
        // SAFETY: `c` is a valid C string; the handle is checked and closed on drop.
        let handle = unsafe { dlopen(c.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            bail!("can't open {name}: {}", last_error());
        }
        Ok(Library(handle))
    }

    /// The address of `symbol`, as a function of type `F`.
    ///
    /// # Safety
    /// `F` must be the symbol's real function type.
    pub unsafe fn get<F: Copy>(&self, symbol: &str) -> anyhow::Result<F> {
        let c = CString::new(symbol)?;
        // SAFETY: the handle is open and `c` is a valid C string.
        let address = unsafe { dlsym(self.0, c.as_ptr()) };
        if address.is_null() {
            bail!("no {symbol}: {}", last_error());
        }
        // SAFETY: the caller vouches for `F`, a function pointer the size of a pointer.
        Ok(unsafe { std::mem::transmute_copy::<*mut c_void, F>(&address) })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the handle came from `dlopen` and is closed once.
        unsafe { dlclose(self.0) };
    }
}

fn last_error() -> String {
    // SAFETY: `dlerror` gives a C string or null.
    let e = unsafe { dlerror() };
    if e.is_null() {
        "unknown error".to_string()
    } else {
        // SAFETY: not null, so a C string `dlerror` owns.
        unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned()
    }
}

/// One thing a person does with the pointer or keyboard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input<'a> {
    /// The pointer moves to a point on the first screen.
    Move(i32, i32),
    /// The pointer moves to a point and a button (1 left, 3 right) is pressed and released.
    Click(i32, i32, u32),
    /// A key is pressed and released, with modifiers held: X keysym names joined by `+`, the
    /// modifiers `ctrl`, `shift` or `alt` first, such as `ctrl+shift+v` or `Return`.
    Key(&'a str),
    /// Each character is typed in turn, with Shift where the keyboard needs it.
    Text(&'a str),
}

/// Sends `inputs` to `display` (such as `:3`) in order, as a person would, with a short pause
/// after each so the editor sees them as separate events.
pub fn send(display: &str, inputs: &[Input]) -> anyhow::Result<()> {
    let x11 = Library::open("libX11.so.6")?;
    let xtst = Library::open("libXtst.so.6")?;
    // SAFETY: each type is the function's prototype in Xlib.h or XTest.h.
    let (open, close, sync, to_keysym, to_keycode, keysym_of, key, button, motion) = unsafe {
        (
            x11.get::<XOpenDisplay>("XOpenDisplay")?,
            x11.get::<XCloseDisplay>("XCloseDisplay")?,
            x11.get::<XSync>("XSync")?,
            x11.get::<XStringToKeysym>("XStringToKeysym")?,
            x11.get::<XKeysymToKeycode>("XKeysymToKeycode")?,
            x11.get::<XKeycodeToKeysym>("XKeycodeToKeysym")?,
            xtst.get::<XTestFakeKeyEvent>("XTestFakeKeyEvent")?,
            xtst.get::<XTestFakeButtonEvent>("XTestFakeButtonEvent")?,
            xtst.get::<XTestFakeMotionEvent>("XTestFakeMotionEvent")?,
        )
    };
    let name = CString::new(display)?;
    // SAFETY: the display is checked for null and closed before returning; every call gets it
    // and plain values.
    unsafe {
        let dpy = open(name.as_ptr());
        if dpy.is_null() {
            bail!("can't open the X display {display}");
        }
        let code_of = |keysym: c_ulong, label: &str| -> anyhow::Result<c_uint> {
            let code = to_keycode(dpy, keysym);
            if code == 0 {
                bail!("the display has no key for {label:?}");
            }
            Ok(c_uint::from(code))
        };
        let named = |name: &str| -> anyhow::Result<c_ulong> {
            let c = CString::new(name)?;
            let value = to_keysym(c.as_ptr());
            if value == 0 {
                bail!("{name:?} isn't an X keysym");
            }
            Ok(value)
        };
        let press = |codes: &[c_uint]| -> anyhow::Result<()> {
            for &code in codes {
                if key(dpy, code, 1, 0) == 0 {
                    bail!("the display has no XTEST extension");
                }
            }
            for &code in codes.iter().rev() {
                key(dpy, code, 0, 0);
            }
            sync(dpy, 0);
            Ok(())
        };
        let result = (|| {
            for input in inputs {
                match *input {
                    Input::Move(x, y) => {
                        if motion(dpy, 0, x, y, 0) == 0 {
                            bail!("the display has no XTEST extension");
                        }
                        sync(dpy, 0);
                    }
                    Input::Click(x, y, b) => {
                        if motion(dpy, 0, x, y, 0) == 0 {
                            bail!("the display has no XTEST extension");
                        }
                        sync(dpy, 0);
                        sleep(Duration::from_millis(100));
                        button(dpy, b, 1, 0);
                        button(dpy, b, 0, 0);
                        sync(dpy, 0);
                    }
                    Input::Key(combo) => {
                        let mut codes = Vec::new();
                        let parts: Vec<&str> = combo.split('+').collect();
                        let (last, modifiers) = parts.split_last().context("an empty key")?;
                        for m in modifiers {
                            let sym = match m.to_ascii_lowercase().as_str() {
                                "ctrl" | "control" => "Control_L",
                                "shift" => "Shift_L",
                                "alt" => "Alt_L",
                                other => bail!("{other:?} in {combo:?} isn't ctrl, shift or alt"),
                            };
                            codes.push(code_of(named(sym)?, sym)?);
                        }
                        codes.push(code_of(named(last)?, last)?);
                        press(&codes)?;
                    }
                    Input::Text(text) => {
                        let shift = code_of(named("Shift_L")?, "Shift_L")?;
                        for ch in text.chars() {
                            // Latin-1 characters are their own keysyms.
                            let sym = match u32::from(ch) {
                                c @ (0x20..=0x7e | 0xa0..=0xff) => c_ulong::from(c),
                                _ => bail!("can't type {ch:?}: only Latin-1 text is typed"),
                            };
                            let code = code_of(sym, &ch.to_string())?;
                            let keycode = u8::try_from(code).unwrap_or(0);
                            if keysym_of(dpy, keycode, 0) == sym {
                                press(&[code])?;
                            } else if keysym_of(dpy, keycode, 1) == sym {
                                press(&[shift, code])?;
                            } else {
                                bail!("the keyboard has no plain or shifted key for {ch:?}");
                            }
                            sleep(Duration::from_millis(20));
                        }
                    }
                }
                sleep(Duration::from_millis(100));
            }
            Ok(())
        })();
        close(dpy);
        result
    }
    .with_context(|| format!("sending input to the X display {display}"))
}

/// The largest window mapped under a top-level window of `display`, as (x, y, width, height)
/// on the screen: the board editor's canvas, whose OpenGL surface is a window of its own.
pub fn canvas(display: &str) -> anyhow::Result<(i32, i32, i32, i32)> {
    let x11 = Library::open("libX11.so.6")?;
    // SAFETY: each type is the function's prototype in Xlib.h.
    let (open, close, root_of, query, attributes, translate, free) = unsafe {
        (
            x11.get::<XOpenDisplay>("XOpenDisplay")?,
            x11.get::<XCloseDisplay>("XCloseDisplay")?,
            x11.get::<XDefaultRootWindow>("XDefaultRootWindow")?,
            x11.get::<XQueryTree>("XQueryTree")?,
            x11.get::<XGetWindowAttributes>("XGetWindowAttributes")?,
            x11.get::<XTranslateCoordinates>("XTranslateCoordinates")?,
            x11.get::<XFree>("XFree")?,
        )
    };
    let name = CString::new(display)?;
    // SAFETY: the display is checked and closed; the children lists are freed with XFree.
    unsafe {
        let dpy = open(name.as_ptr());
        if dpy.is_null() {
            bail!("can't open the X display {display}");
        }
        let root = root_of(dpy);
        let children = |w: Window| -> Vec<Window> {
            let (mut r, mut p, mut list, mut n) = (0, 0, std::ptr::null_mut(), 0);
            if query(dpy, w, &mut r, &mut p, &mut list, &mut n) == 0 || list.is_null() {
                return Vec::new();
            }
            let out = std::slice::from_raw_parts(list, n as usize).to_vec();
            free(list.cast());
            out
        };
        let viewable = |w: Window| -> Option<(c_int, c_int)> {
            let mut a: WindowAttributes = std::mem::zeroed();
            (attributes(dpy, w, &mut a) != 0 && a.map_state == IS_VIEWABLE)
                .then_some((a.width, a.height))
        };
        let mut best: Option<(i64, Window, c_int, c_int)> = None;
        let mut stack: Vec<Window> = children(root)
            .into_iter()
            .filter(|&w| viewable(w).is_some())
            .flat_map(&children)
            .collect();
        while let Some(w) = stack.pop() {
            if let Some((width, height)) = viewable(w) {
                let area = i64::from(width) * i64::from(height);
                if best.is_none_or(|b| area > b.0) {
                    best = Some((area, w, width, height));
                }
                stack.extend(children(w));
            }
        }
        let found = best.map(|(_, w, width, height)| {
            let (mut x, mut y, mut child) = (0, 0, 0);
            translate(dpy, w, root, 0, 0, &mut x, &mut y, &mut child);
            (x, y, width, height)
        });
        close(dpy);
        found.with_context(|| format!("no window on {display} has a child window"))
    }
}

/// The CLIPBOARD selection of a display, owned by a window of xtask's, which hands `text` to
/// any program that asks until it is dropped.
pub struct Clipboard {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<anyhow::Result<()>>>,
}

impl Clipboard {
    /// Takes the CLIPBOARD selection of `display` and serves `text` as UTF8_STRING, STRING,
    /// TEXT and text/plain from a thread of its own. Returns once the selection is owned.
    pub fn own(display: &str, text: &str) -> anyhow::Result<Clipboard> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (display, text, flag) = (display.to_string(), text.to_string(), stop.clone());
        let thread = thread::spawn(move || serve(&display, text.as_bytes(), &flag, ready_tx));
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Clipboard {
                stop,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                match thread.join() {
                    Ok(Err(e)) => Err(e),
                    _ => bail!("the clipboard owner didn't start"),
                }
            }
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

const SELECTION_REQUEST: c_long = 30;
const SELECTION_NOTIFY: c_long = 31;
const XA_ATOM: Atom = 4;
const PROP_MODE_REPLACE: c_int = 0;

fn serve(
    display: &str,
    text: &[u8],
    stop: &AtomicBool,
    ready: std::sync::mpsc::Sender<anyhow::Result<()>>,
) -> anyhow::Result<()> {
    let setup = || -> anyhow::Result<_> {
        let x11 = Library::open("libX11.so.6")?;
        // SAFETY: each type is the function's prototype in Xlib.h.
        let fns = unsafe {
            (
                x11.get::<XOpenDisplay>("XOpenDisplay")?,
                x11.get::<XCloseDisplay>("XCloseDisplay")?,
                x11.get::<XDefaultRootWindow>("XDefaultRootWindow")?,
                x11.get::<XInternAtom>("XInternAtom")?,
                x11.get::<XCreateSimpleWindow>("XCreateSimpleWindow")?,
                x11.get::<XSetSelectionOwner>("XSetSelectionOwner")?,
                x11.get::<XGetSelectionOwner>("XGetSelectionOwner")?,
                x11.get::<XPending>("XPending")?,
                x11.get::<XNextEvent>("XNextEvent")?,
                x11.get::<XChangeProperty>("XChangeProperty")?,
                x11.get::<XSendEvent>("XSendEvent")?,
                x11.get::<XSync>("XSync")?,
            )
        };
        Ok((x11, fns))
    };
    let (_x11, fns) = match setup() {
        Ok(v) => v,
        Err(e) => {
            ready.send(Err(anyhow::anyhow!("{e:#}"))).ok();
            return Err(e);
        }
    };
    let (
        open,
        close,
        root_of,
        intern,
        create,
        set_owner,
        get_owner,
        pending,
        next,
        change,
        send_event,
        sync,
    ) = fns;
    let name = CString::new(display)?;
    // SAFETY: the display is checked and closed; each event is read into a buffer the size of
    // an XEvent, and only the fields of the event type it says it is are read.
    unsafe {
        let dpy = open(name.as_ptr());
        if dpy.is_null() {
            let e = anyhow::anyhow!("can't open the X display {display}");
            ready.send(Err(anyhow::anyhow!("{e}"))).ok();
            return Err(e);
        }
        let atom = |n: &str| {
            let c = CString::new(n).expect("an atom name");
            intern(dpy, c.as_ptr(), 0)
        };
        let clipboard = atom("CLIPBOARD");
        let targets = atom("TARGETS");
        let texts = [
            atom("UTF8_STRING"),
            atom("STRING"),
            atom("TEXT"),
            atom("text/plain;charset=utf-8"),
            atom("text/plain"),
        ];
        let window = create(dpy, root_of(dpy), 0, 0, 1, 1, 0, 0, 0);
        set_owner(dpy, clipboard, window, 0);
        sync(dpy, 0);
        if get_owner(dpy, clipboard) != window {
            close(dpy);
            let e = anyhow::anyhow!("couldn't take the CLIPBOARD selection of {display}");
            ready.send(Err(anyhow::anyhow!("{e}"))).ok();
            return Err(e);
        }
        ready.send(Ok(())).ok();
        let mut event = [0 as c_long; 24];
        while !stop.load(Ordering::Relaxed) {
            if pending(dpy) == 0 {
                sleep(Duration::from_millis(10));
                continue;
            }
            next(dpy, &mut event);
            if event[0] & 0xffff_ffff != SELECTION_REQUEST {
                continue;
            }
            // XSelectionRequestEvent: type, serial, send_event, display, owner, requestor,
            // selection, target, property, time; each a long's width.
            let (requestor, selection, target, property, time) = (
                event[5] as Window,
                event[6] as Atom,
                event[7] as Atom,
                event[8] as Atom,
                event[9] as c_ulong,
            );
            // An old client names no property and expects the target's.
            let property = if property == 0 { target } else { property };
            let answered = if target == targets {
                let list: Vec<c_ulong> = std::iter::once(targets).chain(texts).collect();
                change(
                    dpy,
                    requestor,
                    property,
                    XA_ATOM,
                    32,
                    PROP_MODE_REPLACE,
                    list.as_ptr().cast(),
                    list.len() as c_int,
                );
                true
            } else if texts.contains(&target) {
                // TEXT and text/plain name no encoding of their own (ICCCM): the reply's type
                // says which, so STRING answers as STRING and the rest as UTF8_STRING. The text
                // goes in one property, with no INCR transfer: fine for a copy of a few items,
                // but a text past the server's request size (about 256 KiB) would fail.
                let kind = if target == texts[1] {
                    texts[1]
                } else {
                    texts[0]
                };
                change(
                    dpy,
                    requestor,
                    property,
                    kind,
                    8,
                    PROP_MODE_REPLACE,
                    text.as_ptr(),
                    text.len() as c_int,
                );
                true
            } else {
                false
            };
            // XSelectionEvent: type, serial, send_event, display, requestor, selection, target,
            // property, time.
            let mut reply = [0 as c_long; 24];
            reply[0] = SELECTION_NOTIFY;
            reply[4] = requestor as c_long;
            reply[5] = selection as c_long;
            reply[6] = target as c_long;
            reply[7] = if answered { property as c_long } else { 0 };
            reply[8] = time as c_long;
            send_event(dpy, requestor, 0, 0, &mut reply);
            sync(dpy, 0);
        }
        close(dpy);
    }
    Ok(())
}
