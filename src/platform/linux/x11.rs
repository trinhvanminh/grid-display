//! Best-effort X11 embedding and window picking.
//!
//! This code only runs when GDK selected the X11 backend. It uses a private
//! Xlib connection and never claims that Wayland surfaces can be reparented.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_uchar, c_uint, c_ulong, c_void};
use std::ptr;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use x11_dl::xlib::{self, Display, Window, XErrorEvent, XEvent, XWindowAttributes, Xlib};

use super::pick::PickControl;
use crate::core::layout::Rect;

pub struct X11 {
    xlib: Xlib,
    display: *mut Display,
    root: Window,
    toplevel: Window,
    embedded: HashMap<usize, Embedded>,
}

struct Embedded {
    window: Window,
    container: Window,
    original: Option<(i32, i32, u32, u32)>,
    visible: bool,
}

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub xid: u64,
    pub pid: Option<u32>,
    pub exe: Option<String>,
    pub title: String,
    pub class: String,
}

#[derive(Clone, Debug)]
pub struct PickResult {
    pub window: WindowInfo,
}

impl X11 {
    pub fn open(toplevel: u64) -> Result<Self> {
        let xlib = Xlib::open().context("opening Xlib")?;
        let display = unsafe { (xlib.XOpenDisplay)(ptr::null()) };
        if display.is_null() {
            return Err(anyhow!("cannot open X display"));
        }
        let root = unsafe { (xlib.XDefaultRootWindow)(display) };
        install_error_handler(&xlib);
        Ok(Self {
            xlib,
            display,
            root,
            toplevel: toplevel as Window,
            embedded: HashMap::new(),
        })
    }

    pub fn embed(&mut self, cell: usize, window: u64, bounds: Rect) -> Result<()> {
        let window = window as Window;
        if window == 0 || window == self.root {
            return Err(anyhow!("invalid window"));
        }
        if let Some(existing) = self.embedded.get_mut(&cell) {
            existing.visible = true;
            position_embedded(&self.xlib, self.display, existing, bounds);
            map_embedded(&self.xlib, self.display, existing);
            return Ok(());
        }

        let original = self.root_geometry(window);
        let (x, y, w, h) = physical(bounds);
        let container = unsafe {
            (self.xlib.XCreateSimpleWindow)(
                self.display,
                self.toplevel,
                x,
                y,
                w.max(1) as c_uint,
                h.max(1) as c_uint,
                0,
                0,
                0x0010_1010,
            )
        };
        if container == 0 {
            return Err(anyhow!("could not create embedding window"));
        }
        unsafe {
            (self.xlib.XSetWindowBackground)(self.display, container, 0x0010_1010);
            (self.xlib.XMapWindow)(self.display, container);
            (self.xlib.XReparentWindow)(self.display, window, container, 0, 0);
            (self.xlib.XMoveResizeWindow)(
                self.display,
                window,
                0,
                0,
                w.max(1) as c_uint,
                h.max(1) as c_uint,
            );
            (self.xlib.XMapWindow)(self.display, window);
            (self.xlib.XRaiseWindow)(self.display, container);
            (self.xlib.XSync)(self.display, 0);
        }
        self.embedded.insert(
            cell,
            Embedded {
                window,
                container,
                original,
                visible: true,
            },
        );
        Ok(())
    }

    pub fn set_bounds(&mut self, cell: usize, bounds: Rect) {
        if let Some(embedded) = self.embedded.get_mut(&cell) {
            position_embedded(&self.xlib, self.display, embedded, bounds);
        }
    }

    pub fn set_visible(&mut self, cell: usize, visible: bool) {
        if let Some(embedded) = self.embedded.get_mut(&cell) {
            if embedded.visible == visible {
                return;
            }
            embedded.visible = visible;
            unsafe {
                if visible {
                    (self.xlib.XMapWindow)(self.display, embedded.container);
                    (self.xlib.XMapWindow)(self.display, embedded.window);
                    (self.xlib.XRaiseWindow)(self.display, embedded.container);
                } else {
                    (self.xlib.XUnmapWindow)(self.display, embedded.container);
                }
                (self.xlib.XSync)(self.display, 0);
            }
        }
    }

    pub fn unembed(&mut self, cell: usize, restore: bool) {
        let Some(embedded) = self.embedded.remove(&cell) else {
            return;
        };
        unsafe {
            if restore {
                if let Some((x, y, w, h)) = embedded.original {
                    (self.xlib.XReparentWindow)(self.display, embedded.window, self.root, x, y);
                    (self.xlib.XMoveResizeWindow)(
                        self.display,
                        embedded.window,
                        x,
                        y,
                        w.max(1),
                        h.max(1),
                    );
                } else {
                    (self.xlib.XReparentWindow)(self.display, embedded.window, self.root, 0, 0);
                }
                (self.xlib.XMapWindow)(self.display, embedded.window);
                (self.xlib.XRaiseWindow)(self.display, embedded.window);
            }
            (self.xlib.XDestroyWindow)(self.display, embedded.container);
            (self.xlib.XSync)(self.display, 0);
        }
    }

    /// Find the top-level window of a launched program. Matching is by process
    /// id first, then by executable/class stem because launchers often spawn a
    /// separate process for the real UI.
    pub fn owner_window_for_pid_or_class(&mut self, pid: u32, stem: &str) -> Option<u64> {
        let windows = self.client_list();
        let self_pid = std::process::id();
        let needle = stem.to_ascii_lowercase();

        for &window in windows.iter().rev() {
            let window_pid = self.window_pid(window);
            if window_pid == Some(self_pid) {
                continue;
            }
            if window_pid == Some(pid) {
                return Some(window);
            }
        }
        if needle.is_empty() {
            return None;
        }
        for &window in windows.iter().rev() {
            let window_pid = self.window_pid(window);
            if window_pid == Some(self_pid) {
                continue;
            }
            let class = window_class(&self.xlib, self.display, window).to_ascii_lowercase();
            let title = window_title(&self.xlib, self.display, window).to_ascii_lowercase();
            if class.contains(&needle) || title.contains(&needle) {
                return Some(window);
            }
            if let Some(exe) = window_pid.and_then(exe_name) {
                if exe.to_ascii_lowercase().contains(&needle) {
                    return Some(window);
                }
            }
        }
        None
    }

    pub fn window_exists(&mut self, window: u64) -> bool {
        let window = window as Window;
        let mut attrs: XWindowAttributes = unsafe { std::mem::zeroed() };
        let ok = unsafe { (self.xlib.XGetWindowAttributes)(self.display, window, &mut attrs) };
        // An unmapped parent makes the child "unviewable" rather than destroyed.
        ok != 0 && attrs.map_state != xlib::IsUnmapped
    }

    fn root_geometry(&mut self, window: Window) -> Option<(i32, i32, u32, u32)> {
        let mut attrs: XWindowAttributes = unsafe { std::mem::zeroed() };
        let ok = unsafe { (self.xlib.XGetWindowAttributes)(self.display, window, &mut attrs) };
        if ok == 0 {
            return None;
        }
        let mut x = 0;
        let mut y = 0;
        let mut child = 0;
        unsafe {
            (self.xlib.XTranslateCoordinates)(
                self.display,
                window,
                self.root,
                0,
                0,
                &mut x,
                &mut y,
                &mut child,
            );
        }
        Some((x, y, attrs.width.max(1) as u32, attrs.height.max(1) as u32))
    }

    fn client_list(&mut self) -> Vec<Window> {
        let atom = atom(&self.xlib, self.display, "_NET_CLIENT_LIST");
        if atom != 0 {
            let windows = get_long_property(&self.xlib, self.display, self.root, atom);
            if !windows.is_empty() {
                return windows.into_iter().map(|w| w as Window).collect();
            }
        }
        // Fallback: direct children of the root window.
        let mut root_return = 0;
        let mut parent_return = 0;
        let mut children: *mut Window = ptr::null_mut();
        let mut count: c_uint = 0;
        let ok = unsafe {
            (self.xlib.XQueryTree)(
                self.display,
                self.root,
                &mut root_return,
                &mut parent_return,
                &mut children,
                &mut count,
            )
        };
        if ok == 0 || children.is_null() {
            return Vec::new();
        }
        let list = unsafe { std::slice::from_raw_parts(children, count as usize) }.to_vec();
        unsafe {
            (self.xlib.XFree)(children as *mut c_void);
        }
        list
    }

    fn window_pid(&mut self, window: Window) -> Option<u32> {
        let atom = atom(&self.xlib, self.display, "_NET_WM_PID");
        if atom == 0 {
            return None;
        }
        let values = get_long_property(&self.xlib, self.display, window, atom);
        values.first().map(|value| *value as u32)
    }
}

fn position_embedded(xlib: &Xlib, display: *mut Display, embedded: &Embedded, bounds: Rect) {
    let (x, y, w, h) = physical(bounds);
    unsafe {
        (xlib.XMoveResizeWindow)(
            display,
            embedded.container,
            x,
            y,
            w.max(1) as c_uint,
            h.max(1) as c_uint,
        );
        (xlib.XMoveResizeWindow)(
            display,
            embedded.window,
            0,
            0,
            w.max(1) as c_uint,
            h.max(1) as c_uint,
        );
        (xlib.XSync)(display, 0);
    }
}

fn map_embedded(xlib: &Xlib, display: *mut Display, embedded: &Embedded) {
    unsafe {
        (xlib.XMapWindow)(display, embedded.container);
        (xlib.XMapWindow)(display, embedded.window);
        (xlib.XRaiseWindow)(display, embedded.container);
        (xlib.XSync)(display, 0);
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        let cells: Vec<usize> = self.embedded.keys().copied().collect();
        for cell in cells {
            self.unembed(cell, true);
        }
        unsafe {
            (self.xlib.XCloseDisplay)(self.display);
        }
    }
}

fn install_error_handler(xlib: &Xlib) {
    unsafe extern "C" fn ignore(_: *mut Display, _: *mut XErrorEvent) -> c_int {
        0
    }
    unsafe {
        (xlib.XSetErrorHandler)(Some(ignore));
    }
}

fn atom(xlib: &Xlib, display: *mut Display, name: &str) -> c_ulong {
    let Ok(name) = CString::new(name) else {
        return 0;
    };
    unsafe { (xlib.XInternAtom)(display, name.as_ptr(), 0) }
}

fn get_long_property(
    xlib: &Xlib,
    display: *mut Display,
    window: Window,
    property: c_ulong,
) -> Vec<c_ulong> {
    let mut actual_type: c_ulong = 0;
    let mut actual_format: c_int = 0;
    let mut nitems: c_ulong = 0;
    let mut bytes_after: c_ulong = 0;
    let mut prop: *mut c_uchar = ptr::null_mut();
    let status = unsafe {
        (xlib.XGetWindowProperty)(
            display,
            window,
            property,
            0,
            4096,
            0,
            xlib::AnyPropertyType as c_ulong,
            &mut actual_type,
            &mut actual_format,
            &mut nitems,
            &mut bytes_after,
            &mut prop,
        )
    };
    if status != 0 || prop.is_null() {
        if !prop.is_null() {
            unsafe {
                (xlib.XFree)(prop as *mut c_void);
            }
        }
        return Vec::new();
    }
    let values = if actual_format == 32 {
        let slice = unsafe { std::slice::from_raw_parts(prop as *const c_ulong, nitems as usize) };
        slice.to_vec()
    } else {
        Vec::new()
    };
    unsafe {
        (xlib.XFree)(prop as *mut c_void);
    }
    values
}

fn get_bytes(
    xlib: &Xlib,
    display: *mut Display,
    window: Window,
    property: c_ulong,
) -> Option<Vec<u8>> {
    if property == 0 {
        return None;
    }
    let mut actual_type: c_ulong = 0;
    let mut actual_format: c_int = 0;
    let mut nitems: c_ulong = 0;
    let mut bytes_after: c_ulong = 0;
    let mut prop: *mut c_uchar = ptr::null_mut();
    let status = unsafe {
        (xlib.XGetWindowProperty)(
            display,
            window,
            property,
            0,
            4096,
            0,
            xlib::AnyPropertyType as c_ulong,
            &mut actual_type,
            &mut actual_format,
            &mut nitems,
            &mut bytes_after,
            &mut prop,
        )
    };
    if status != 0 || prop.is_null() || actual_format != 8 {
        if !prop.is_null() {
            unsafe {
                (xlib.XFree)(prop as *mut c_void);
            }
        }
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(prop, nitems as usize) }.to_vec();
    unsafe {
        (xlib.XFree)(prop as *mut c_void);
    }
    Some(bytes)
}

fn window_title(xlib: &Xlib, display: *mut Display, window: Window) -> String {
    let atom = atom(xlib, display, "_NET_WM_NAME");
    if let Some(bytes) = get_bytes(xlib, display, window, atom) {
        if let Ok(text) = String::from_utf8(bytes) {
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    let mut name: *mut c_char = ptr::null_mut();
    let ok = unsafe { (xlib.XFetchName)(display, window, &mut name) };
    if ok != 0 && !name.is_null() {
        let text = unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .to_string();
        unsafe {
            (xlib.XFree)(name as *mut c_void);
        }
        return text;
    }
    String::new()
}

fn window_class(xlib: &Xlib, display: *mut Display, window: Window) -> String {
    let atom = atom(xlib, display, "WM_CLASS");
    let Some(bytes) = get_bytes(xlib, display, window, atom) else {
        return String::new();
    };
    let mut parts = bytes.split(|b| *b == 0).filter(|part| !part.is_empty());
    let _instance = parts.next();
    parts
        .next()
        .map(|part| String::from_utf8_lossy(part).to_string())
        .unwrap_or_default()
}

fn exe_path(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .map(|path| path.to_string_lossy().to_string())
}

fn exe_name(pid: u32) -> Option<String> {
    exe_path(pid).map(|path| path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string())
}

fn physical(rect: Rect) -> (i32, i32, u32, u32) {
    (
        rect.x.round() as i32,
        rect.y.round() as i32,
        rect.width.max(1.0).round() as u32,
        rect.height.max(1.0).round() as u32,
    )
}

/// Interactive picker. Runs on a background thread with its own X connection.
pub fn pick_window(control: &PickControl) -> Result<PickResult> {
    control.reset();
    let xlib = Xlib::open().context("opening Xlib for picking")?;
    let display = unsafe { (xlib.XOpenDisplay)(ptr::null()) };
    if display.is_null() {
        return Err(anyhow!("cannot open X display"));
    }
    install_error_handler(&xlib);
    let root = unsafe { (xlib.XDefaultRootWindow)(display) };

    let result;
    unsafe {
        let cursor = (xlib.XCreateFontCursor)(display, 34); // XC_crosshair
        let grab = (xlib.XGrabPointer)(
            display,
            root,
            0,
            (xlib::ButtonPressMask | xlib::ButtonReleaseMask | xlib::PointerMotionMask) as c_uint,
            xlib::GrabModeAsync,
            xlib::GrabModeAsync,
            0,
            cursor,
            0,
        );
        let key_grab = (xlib.XGrabKeyboard)(
            display,
            root,
            0,
            xlib::GrabModeAsync,
            xlib::GrabModeAsync,
            0,
        );
        result = if grab != 0 || key_grab != 0 {
            Err(anyhow!("could not grab the pointer"))
        } else {
            pick_loop(&xlib, display, root, control)
        };
        (xlib.XUngrabPointer)(display, 0);
        (xlib.XUngrabKeyboard)(display, 0);
        (xlib.XFreeCursor)(display, cursor);
        (xlib.XSync)(display, 0);
        (xlib.XCloseDisplay)(display);
    }
    result
}

fn pick_loop(
    xlib: &Xlib,
    display: *mut Display,
    root: Window,
    control: &PickControl,
) -> Result<PickResult> {
    let escape = keycode(xlib, display, 0xff1b); // XK_Escape
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if control.is_cancelled() {
            return Err(anyhow!("window picking was cancelled"));
        }
        if Instant::now() > deadline {
            return Err(anyhow!("window picking timed out"));
        }
        while unsafe { (xlib.XPending)(display) } > 0 {
            let mut event: XEvent = unsafe { std::mem::zeroed() };
            unsafe {
                (xlib.XNextEvent)(display, &mut event);
            }
            match event.get_type() {
                xlib::ButtonPress => {
                    let (x, y, button) = unsafe {
                        let button = &event.button;
                        (button.x_root, button.y_root, button.button)
                    };
                    if button == 3 {
                        return Err(anyhow!("window picking was cancelled"));
                    }
                    let Some(window) = client_at_point(xlib, display, root, x, y) else {
                        return Err(anyhow!("no application window under the pointer"));
                    };
                    let info = window_info(xlib, display, window);
                    if info.pid == Some(std::process::id()) {
                        return Err(anyhow!("own-window"));
                    }
                    return Ok(PickResult { window: info });
                }
                xlib::KeyPress => {
                    let pressed = unsafe { event.key.keycode };
                    if pressed == escape as u32 {
                        return Err(anyhow!("window picking was cancelled"));
                    }
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn window_info(xlib: &Xlib, display: *mut Display, window: Window) -> WindowInfo {
    let pid = window_pid(xlib, display, window);
    WindowInfo {
        xid: window,
        pid,
        exe: pid.and_then(exe_path),
        title: window_title(xlib, display, window),
        class: window_class(xlib, display, window),
    }
}

fn window_pid(xlib: &Xlib, display: *mut Display, window: Window) -> Option<u32> {
    let atom = atom(xlib, display, "_NET_WM_PID");
    if atom == 0 {
        return None;
    }
    let values = get_long_property(xlib, display, window, atom);
    values.first().map(|value| *value as u32)
}

fn keycode(xlib: &Xlib, display: *mut Display, keysym: c_ulong) -> c_uchar {
    unsafe { (xlib.XKeysymToKeycode)(display, keysym) }
}

fn client_at_point(
    xlib: &Xlib,
    display: *mut Display,
    root: Window,
    x: i32,
    y: i32,
) -> Option<Window> {
    let atom = atom(xlib, display, "_NET_CLIENT_LIST");
    let mut windows: Vec<Window> = Vec::new();
    if atom != 0 {
        windows = get_long_property(xlib, display, root, atom)
            .into_iter()
            .map(|w| w as Window)
            .collect();
    }
    if windows.is_empty() {
        let mut root_return = 0;
        let mut parent_return = 0;
        let mut children: *mut Window = ptr::null_mut();
        let mut count: c_uint = 0;
        let ok = unsafe {
            (xlib.XQueryTree)(
                display,
                root,
                &mut root_return,
                &mut parent_return,
                &mut children,
                &mut count,
            )
        };
        if ok == 0 || children.is_null() {
            return None;
        }
        windows = unsafe { std::slice::from_raw_parts(children, count as usize) }.to_vec();
        unsafe {
            (xlib.XFree)(children as *mut c_void);
        }
    }

    for window in windows.into_iter().rev() {
        let mut attrs: XWindowAttributes = unsafe { std::mem::zeroed() };
        let ok = unsafe { (xlib.XGetWindowAttributes)(display, window, &mut attrs) };
        if ok == 0 || attrs.map_state != xlib::IsViewable {
            continue;
        }
        let mut wx = 0;
        let mut wy = 0;
        let mut child = 0;
        unsafe {
            (xlib.XTranslateCoordinates)(display, window, root, 0, 0, &mut wx, &mut wy, &mut child);
        }
        if x >= wx && y >= wy && x < wx + attrs.width && y < wy + attrs.height {
            return Some(window);
        }
    }
    None
}
