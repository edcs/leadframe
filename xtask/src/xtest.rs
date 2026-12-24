// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Key presses on an X display through the XTEST extension, for the board editor under Xvfb.
//! `libX11` and `libXtst` are opened when a key is pressed, not linked, so xtask builds and runs
//! without them; only a pair with a `key` step needs them.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_ulong, c_void};

use anyhow::{Context, bail};

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *mut c_char;
}

const RTLD_NOW: c_int = 2;

type Display = c_void;
type XOpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut Display;
type XCloseDisplay = unsafe extern "C" fn(*mut Display) -> c_int;
type XSync = unsafe extern "C" fn(*mut Display, c_int) -> c_int;
type XStringToKeysym = unsafe extern "C" fn(*const c_char) -> c_ulong;
type XKeysymToKeycode = unsafe extern "C" fn(*mut Display, c_ulong) -> u8;
type XTestFakeKeyEvent = unsafe extern "C" fn(*mut Display, c_uint, c_int, c_ulong) -> c_int;
type XTestFakeMotionEvent =
    unsafe extern "C" fn(*mut Display, c_int, c_int, c_int, c_ulong) -> c_int;

/// A shared library opened with `dlopen`, closed when dropped.
struct Library(*mut c_void);

impl Library {
    fn open(name: &str) -> anyhow::Result<Library> {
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
    unsafe fn get<F: Copy>(&self, symbol: &str) -> anyhow::Result<F> {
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

/// On `display` (such as `:3`), moves the pointer to `pointer` on the first screen, if given,
/// then presses and releases the key `keysym` (an X keysym name, such as `Return`), if given,
/// as a person would.
pub fn send(
    display: &str,
    pointer: Option<(i32, i32)>,
    keysym: Option<&str>,
) -> anyhow::Result<()> {
    let x11 = Library::open("libX11.so.6")?;
    let xtst = Library::open("libXtst.so.6")?;
    // SAFETY: each type is the function's prototype in Xlib.h or XTest.h.
    let (open, close, sync, to_keysym, to_keycode, key, motion) = unsafe {
        (
            x11.get::<XOpenDisplay>("XOpenDisplay")?,
            x11.get::<XCloseDisplay>("XCloseDisplay")?,
            x11.get::<XSync>("XSync")?,
            x11.get::<XStringToKeysym>("XStringToKeysym")?,
            x11.get::<XKeysymToKeycode>("XKeysymToKeycode")?,
            xtst.get::<XTestFakeKeyEvent>("XTestFakeKeyEvent")?,
            xtst.get::<XTestFakeMotionEvent>("XTestFakeMotionEvent")?,
        )
    };
    let name = CString::new(display)?;
    let sym = CString::new(keysym.unwrap_or(""))?;
    // SAFETY: the display is checked for null and closed before returning; every call gets it
    // and plain values.
    unsafe {
        let dpy = open(name.as_ptr());
        if dpy.is_null() {
            bail!("can't open the X display {display}");
        }
        let result = (|| {
            if let Some((x, y)) = pointer
                && motion(dpy, 0, x, y, 0) == 0
            {
                bail!("the display has no XTEST extension");
            }
            if let Some(keysym) = keysym {
                let value = to_keysym(sym.as_ptr());
                if value == 0 {
                    bail!("{keysym:?} isn't an X keysym");
                }
                let code = c_uint::from(to_keycode(dpy, value));
                if code == 0 {
                    bail!("the display has no key for {keysym:?}");
                }
                if key(dpy, code, 1, 0) == 0 || key(dpy, code, 0, 0) == 0 {
                    bail!("the display has no XTEST extension");
                }
            }
            sync(dpy, 0);
            Ok(())
        })();
        close(dpy);
        result
    }
    .with_context(|| format!("sending input to the X display {display}"))
}
