//! Main window creation, work-area handling and GDI paint helpers.

use std::mem::size_of;

use anyhow::{Context, Result};
use tao::dpi::{PhysicalPosition, PhysicalSize};
use tao::event_loop::EventLoop;
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Window, WindowBuilder};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromWindow, ScreenToClient, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, SetForegroundWindow, ShowWindow, SW_MINIMIZE, SW_RESTORE,
};

use crate::core::config::{self, Color};
use crate::core::events::{AppEvent, Scene};
use crate::ui::renderer;

use super::chrome;

pub struct MainWindow {
    pub window: Window,
    pub hwnd: HWND,
}

pub fn create(event_loop: &EventLoop<AppEvent>) -> Result<MainWindow> {
    let work = work_area_physical();
    let width = (work.right - work.left).max(320) as u32;
    let height = (work.bottom - work.top).max(240) as u32;

    let window = WindowBuilder::new()
        .with_title(config::APP_NAME)
        .with_decorations(true)
        .with_maximized(false)
        .with_resizable(true)
        .with_visible(true)
        .with_background_color((0, 0, 0, 255))
        .with_inner_size(PhysicalSize::new(width, height))
        .with_position(PhysicalPosition::new(work.left, work.top))
        .build(event_loop)
        .context("creating the main window")?;

    // Window creation can adjust for DPI/constraints; re-apply the exact work
    // area so a borderless window never covers the taskbar.
    apply_work_area(&window);

    let hwnd = HWND(window.hwnd() as _);
    Ok(MainWindow { window, hwnd })
}

/// Hidden transparent top-level window used to host the HTML context menu and
/// prompts.
///
/// The overlay gets its own window instead of being a child of the main one:
/// an opaque child would hide the GDI-painted cells, and clipping a full-window
/// child with `SetWindowRgn` made the menu flash while it resized. A transparent
/// top-level window only draws the menu/dialog pixels, so everything underneath
/// keeps rendering exactly as before.
///
/// It is owned by the main window, so it always floats above it, follows it when
/// it is minimized and never shows up in the taskbar.
pub fn create_overlay(event_loop: &EventLoop<AppEvent>, owner: HWND) -> Result<Window> {
    WindowBuilder::new()
        .with_title("")
        .with_decorations(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_visible(false)
        .with_owner_window(owner.0 as isize)
        .with_skip_taskbar(true)
        .with_undecorated_shadow(false)
        .with_inner_size(PhysicalSize::new(1, 1))
        .build(event_loop)
        .context("creating the HTML overlay window")
}

/// Move and size the overlay window to exactly cover the main window's client
/// area. Returns that area in logical pixels, which is the CSS viewport the
/// overlay document sees.
pub fn fit_overlay(overlay: &Window, main: &Window) -> (f64, f64) {
    let (x, y, width, height) = client_area(HWND(main.hwnd() as _));
    overlay.set_outer_position(PhysicalPosition::new(x, y));
    overlay.set_inner_size(PhysicalSize::new(width as u32, height as u32));
    let scale = main.scale_factor().max(0.1);
    (width as f64 / scale, height as f64 / scale)
}

/// Reposition and resize the window to the primary monitor work area.
pub fn apply_work_area(window: &Window) {
    let work = work_area_physical();
    let width = (work.right - work.left).max(320) as u32;
    let height = (work.bottom - work.top).max(240) as u32;
    let _ = window.set_outer_position(PhysicalPosition::new(work.left, work.top));
    let _ = window.set_inner_size(PhysicalSize::new(width, height));
}

pub fn work_area_physical() -> RECT {
    unsafe {
        let monitor = MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 720,
            }
        }
    }
}

/// Physical origin, width and height of the client area in screen pixels.
pub fn client_area(hwnd: HWND) -> (i32, i32, i32, i32) {
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_err() {
            return (0, 0, 1, 1);
        }
        let mut origin = POINT { x: 0, y: 0 };
        let _ = ClientToScreen(hwnd, &mut origin);
        (
            origin.x,
            origin.y,
            (rc.right - rc.left).max(1),
            (rc.bottom - rc.top).max(1),
        )
    }
}

/// Cursor position in logical coordinates relative to the main window.
pub fn cursor_logical(hwnd: HWND, scale: f64) -> (f64, f64) {
    let scale = scale.max(0.1);
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return (0.0, 0.0);
        }
        let _ = ScreenToClient(hwnd, &mut point);
        (point.x as f64 / scale, point.y as f64 / scale)
    }
}

pub fn paint(hwnd: HWND, scene: &Scene, scale: f64) {
    chrome::paint_base(hwnd, scene, scale);
}

/// Paint the current scene immediately, outside `WM_PAINT`.
///
/// Startup applies the first real scene before the event loop starts, so this
/// prevents the initial empty scene from leaving a black frame behind.
pub fn paint_now(hwnd: HWND, scene: &Scene, scale: f64) {
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ValidateRect(Some(hwnd), None);
    }
    chrome::paint_base(hwnd, scene, scale);
}

pub fn focus_main(hwnd: HWND) {
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

pub fn minimize(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
    }
}

pub fn restore(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

/// Keep the compiler honest about the shared renderer remaining platform
/// neutral; the Windows painter consumes the same display list as Linux.
#[allow(dead_code)]
fn _assert_renderer_layer(layer: renderer::Layer, color: Color) {
    let _ = (layer, color);
}
