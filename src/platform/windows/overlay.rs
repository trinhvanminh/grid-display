//! Click-through layered windows used for decoration above native children.
//!
//! WebView2 and embedded application windows are real child HWNDs, so GDI
//! painting in the main window is always underneath them. Hover borders,
//! toasts and the picking tip therefore live in separate top-level layered
//! windows with `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`: they float above the
//! native children without taking focus or clicks.

use std::mem::size_of;

use anyhow::{Context, Result};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, ShowWindow, CS_HREDRAW,
    CS_VREDRAW, HWND_TOPMOST, SW_HIDE, SW_SHOWNA, WM_PAINT, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::core::config::{self, Color};
use crate::core::events::Scene;
use crate::core::layout::Rect;
use crate::ui::renderer::TextAlign;

use super::chrome::{self, Canvas};
use super::window;

const DECOR_CLASS: &str = "GridDisplayDecorationWindow";
const TOAST_RADIUS: f64 = 6.0;

unsafe extern "system" fn layered_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> LRESULT {
    let _ = msg;
    let _ = wparam;
    let _ = lparam;
    // Layered windows are updated wholesale with UpdateLayeredWindow; the only
    // interesting message is a paint request from the system. Validate it so
    // Windows does not spin on an unpainted update region.
    if msg == WM_PAINT {
        let mut paint = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
        let hdc = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut paint);
        if !hdc.is_invalid() {
            let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &paint);
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn ensure_class() -> Result<windows::Win32::Foundation::HINSTANCE> {
    unsafe {
        let module = GetModuleHandleW(None).context("querying the module handle")?;
        let instance = windows::Win32::Foundation::HINSTANCE(module.0);
        let class_name = chrome::wide_null(DECOR_CLASS);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(layered_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: Default::default(),
            hCursor: Default::default(),
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hIconSm: Default::default(),
        };
        // A duplicate registration fails harmlessly; the existing class is
        // identical and can be reused.
        RegisterClassExW(&class);
        Ok(instance)
    }
}

/// A top-level layered, click-through, no-activate window.
pub struct LayeredWindow {
    hwnd: HWND,
    shown: bool,
}

impl LayeredWindow {
    pub fn create(owner: Option<HWND>, topmost: bool) -> Result<Self> {
        let instance = ensure_class()?;
        let class_name = chrome::wide_null(DECOR_CLASS);
        let mut ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if topmost {
            ex_style |= WS_EX_TOPMOST;
        }
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                owner,
                None,
                Some(instance),
                None,
            )
            .context("creating a layered decoration window")?
        };
        Ok(Self { hwnd, shown: false })
    }

    pub fn update(&mut self, canvas: &Canvas, dst: POINT) -> Result<()> {
        chrome::update_layered(self.hwnd, canvas, dst)?;
        if !self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNA);
            }
            self.shown = true;
        }
        Ok(())
    }

    pub fn hide(&mut self) {
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
        }
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        self.shown = false;
    }
}

impl Drop for LayeredWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// Hover border and toast decoration for the main window.
pub struct DecorOverlay {
    window: LayeredWindow,
}

impl DecorOverlay {
    pub fn new(main: HWND) -> Result<Self> {
        let window = LayeredWindow::create(Some(main), false)?;
        Ok(Self { window })
    }

    /// Rebuild the decoration canvas from the scene and upload it above the
    /// main window's client area.
    pub fn update(&mut self, main: HWND, scene: &Scene) -> Result<()> {
        let (origin_x, origin_y, width, height) = window::client_area(main);
        let scale = scene.scale.max(0.1);
        let mut canvas = Canvas::new(width.max(1) as u32, height.max(1) as u32);

        if !scene.overlay_active {
            if scene.zoom.is_none() {
                if let Some(index) = scene.hover {
                    if let Some(cell) = scene.cells.get(index) {
                        if cell.visible {
                            canvas.stroke(
                                cell.geometry.border,
                                config::INNER_PADDING,
                                config::COLOR_HOVER,
                                scale,
                            );
                        }
                    }
                }
            }

            let status = scene
                .toast
                .as_deref()
                .or_else(|| scene.input_mode.then_some(config::INPUT_MODE_HINT));
            if let Some(text) = status {
                draw_toast(&mut canvas, text, scene.area, scale);
            }
        }

        self.window.update(
            &canvas,
            POINT {
                x: origin_x,
                y: origin_y,
            },
        )
    }

    pub fn hide(&mut self) {
        self.window.hide();
    }

    pub fn destroy(&mut self) {
        self.window.destroy();
    }
}

fn draw_toast(canvas: &mut Canvas, text: &str, area: Rect, scale: f64) {
    let (text_width, text_height) = chrome::measure_text(text, config::UI_FONT_SIZE, false, scale);
    let width = (text_width + 32.0).min((area.width - 24.0).max(40.0));
    let height = (text_height + 14.0).max(30.0);
    let x = area.x + (area.width - width) / 2.0;
    let y = area.y + area.height - config::TOAST_BOTTOM_OFFSET - height;
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let rect = Rect::new(x, y, width, height);
    canvas.fill_rounded(rect, TOAST_RADIUS, config::COLOR_TOAST_BG, scale);
    canvas.text_in(
        rect,
        text,
        config::UI_FONT_SIZE,
        config::COLOR_TOAST_TEXT,
        TextAlign::Center,
        false,
        scale,
    );
}

/// Draw the top-centre picking tip into a standalone layered window.
pub fn create_pick_tip(scale: f64) -> Result<LayeredWindow> {
    let mut window = LayeredWindow::create(None, true)?;
    let scale = scale.max(0.1);
    let text = config::PICK_WINDOW_HINT;
    let (text_width, text_height) = chrome::measure_text(text, config::UI_FONT_SIZE, false, scale);
    let width = (text_width + 44.0).max(260.0);
    let height = (text_height + 20.0).max(38.0);
    let mut canvas = Canvas::new(
        (width * scale).round().max(1.0) as u32,
        (height * scale).round().max(1.0) as u32,
    );
    let rect = Rect::new(0.0, 0.0, width, height);
    canvas.fill_rounded(rect, 8.0, config::COLOR_TOAST_BG, scale);
    canvas.text_in(
        rect,
        text,
        config::UI_FONT_SIZE,
        config::COLOR_TOAST_TEXT,
        TextAlign::Center,
        false,
        scale,
    );
    let work = window::work_area_physical();
    let work_width = (work.right - work.left).max(1);
    let physical_width = (width * scale).round() as i32;
    let dst = POINT {
        x: work.left + (work_width - physical_width) / 2,
        y: work.top + 40,
    };
    window.update(&canvas, dst)?;
    Ok(window)
}

/// Keep the unused `HWND_TOPMOST` import meaningful to readers: top-most
/// behaviour comes from `WS_EX_TOPMOST` in the extended style.
#[allow(dead_code)]
fn _topmost_marker() -> HWND {
    HWND_TOPMOST
}

#[allow(dead_code)]
fn _color_marker(color: Color) -> Color {
    color
}
