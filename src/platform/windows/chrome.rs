//! GDI chrome painting and the software-composited layered canvas.
//!
//! Base chrome (cell backgrounds, captions, empty-cell hints) is painted
//! directly into the main window's paint HDC. Decoration that has to float
//! above WebView2 and embedded child windows (hover outline, toast, picking
//! tip) is composited into a 32-bit premultiplied canvas and uploaded to a
//! layered window with `UpdateLayeredWindow`.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use anyhow::{Context, Result};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetUpdateRect,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, ValidateRect, AC_SRC_ALPHA, AC_SRC_OVER,
    ANTIALIASED_QUALITY, BACKGROUND_MODE, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION,
    FONT_QUALITY, FW_BOLD, FW_NORMAL, HDC, HGDIOBJ, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, UpdateLayeredWindow, ULW_ALPHA};

use crate::core::config::{self, Color};
use crate::core::events::Scene;
use crate::core::layout::Rect;
use crate::ui::renderer::{self, DrawOp, Layer, TextAlign};

use windows::Win32::Foundation::COLORREF as ColorRef;

/// Paint the base chrome layer inside `WM_PAINT` handling.
pub fn paint_base(hwnd: HWND, scene: &Scene, scale: f64) {
    // `Window::request_redraw` posts `WM_PAINT` through `RDW_INTERNALPAINT`, so
    // the message often has no update region at all. `BeginPaint` would then
    // hand back a DC clipped to nothing and the natively painted chrome would
    // stay black. Paint the whole scene with `GetDC` in that case.
    let has_update_region = unsafe { GetUpdateRect(hwnd, None, false) }.as_bool();
    let mut paint = PAINTSTRUCT::default();
    let hdc = if has_update_region {
        unsafe { BeginPaint(hwnd, &mut paint) }
    } else {
        unsafe { GetDC(Some(hwnd)) }
    };
    if hdc.is_invalid() {
        return;
    }

    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let width = (rc.right - rc.left).max(1);
    let height = (rc.bottom - rc.top).max(1);

    // Double-buffer to avoid visible flicker when the base layer redraws.
    unsafe {
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, width, height);
        if !mem.is_invalid() && !bmp.is_invalid() {
            let prev = SelectObject(mem, HGDIOBJ(bmp.0));
            // A freshly created DIB section starts opaque black; paint the
            // entire client area before compositing so empty cells use the
            // intended chrome color instead of showing raw bitmap black.
            let bg = CreateSolidBrush(colorref(crate::core::config::COLOR_BACKGROUND));
            FillRect(mem, &rc, bg);
            let _ = DeleteObject(bg.into());
            for op in renderer::render_layer(scene, Layer::Base) {
                draw_op(mem, op, scale);
            }
            let _ = BitBlt(hdc, 0, 0, width, height, Some(mem), 0, 0, SRCCOPY);
            SelectObject(mem, prev);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(mem);
        } else {
            for op in renderer::render_layer(scene, Layer::Base) {
                draw_op(hdc, op, scale);
            }
            if !bmp.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(bmp.0));
            }
            if !mem.is_invalid() {
                let _ = DeleteDC(mem);
            }
        }
    }

    if has_update_region {
        unsafe {
            let _ = EndPaint(hwnd, &paint);
        }
    } else {
        unsafe {
            let _ = ReleaseDC(Some(hwnd), hdc);
            let _ = ValidateRect(Some(hwnd), None);
        }
    }
}

fn draw_op(hdc: HDC, op: DrawOp, scale: f64) {
    match op {
        DrawOp::Fill(rect, color) => fill_rect(hdc, rect, color, scale),
        DrawOp::Stroke { rect, color, width } => stroke_rect(hdc, rect, color, width, scale),
        DrawOp::Text {
            rect,
            text,
            color,
            size,
            align,
            bold,
        } => draw_text(hdc, rect, &text, color, size, align, bold, scale),
        DrawOp::Toast {
            text,
            area,
            bottom_offset,
        } => draw_toast(hdc, &text, area, bottom_offset, scale),
    }
}

fn fill_rect(hdc: HDC, rect: Rect, color: Color, scale: f64) {
    if rect.is_empty() {
        return;
    }
    let rc = phys_rect(rect, scale);
    unsafe {
        let brush = CreateSolidBrush(colorref(color));
        FillRect(hdc, &rc, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn stroke_rect(hdc: HDC, rect: Rect, color: Color, width: f64, scale: f64) {
    if rect.is_empty() || width <= 0.0 {
        return;
    }
    let width = (width * scale).round().max(1.0);
    // FrameRect only draws one pixel; draw four solid edges so the 2px hover
    // outline matches the Linux renderer.
    let top = Rect::new(rect.x, rect.y, rect.width, width / scale);
    let bottom = Rect::new(
        rect.x,
        rect.y + rect.height - width / scale,
        rect.width,
        width / scale,
    );
    let left = Rect::new(rect.x, rect.y, width / scale, rect.height);
    let right = Rect::new(
        rect.x + rect.width - width / scale,
        rect.y,
        width / scale,
        rect.height,
    );
    for edge in [top, bottom, left, right] {
        fill_rect(hdc, edge, color, scale);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    hdc: HDC,
    rect: Rect,
    text: &str,
    color: Color,
    size: f64,
    align: TextAlign,
    bold: bool,
    scale: f64,
) {
    if text.is_empty() || rect.is_empty() {
        return;
    }
    let rc = phys_rect(rect, scale);
    draw_text_in_rect(hdc, &rc, text, color, size, align, bold, scale);
}

fn draw_toast(hdc: HDC, text: &str, area: Rect, bottom_offset: f64, scale: f64) {
    let (text_width, text_height) = measure_text(text, 12.0, false, scale);
    let width = (text_width + 32.0).min((area.width - 24.0).max(40.0));
    let height = (text_height + 14.0).max(30.0);
    let x = area.x + (area.width - width) / 2.0;
    let y = area.y + area.height - bottom_offset - height;
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    // The real toast is drawn by the layered overlay; this fallback keeps the
    // base paint path complete if the overlay window is unavailable.
    fill_rect(
        hdc,
        Rect::new(x, y, width, height),
        config::COLOR_TOAST_BG,
        scale,
    );
    let rc = phys_rect(Rect::new(x, y, width, height), scale);
    draw_text_in_rect(
        hdc,
        &rc,
        text,
        config::COLOR_TOAST_TEXT,
        12.0,
        TextAlign::Center,
        false,
        scale,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_text_in_rect(
    hdc: HDC,
    rc: &RECT,
    text: &str,
    color: Color,
    size: f64,
    align: TextAlign,
    bold: bool,
    scale: f64,
) {
    let font = create_font(size, bold, scale);
    if font.is_invalid() {
        return;
    }
    unsafe {
        let previous = SelectObject(hdc, HGDIOBJ(font.0));
        let previous_color = SetTextColor(hdc, colorref(color));
        let previous_mode = SetBkMode(hdc, TRANSPARENT);
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut bounds = *rc;
        let mut format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        format |= match align {
            TextAlign::Left => DT_LEFT,
            TextAlign::Center => DT_CENTER,
            TextAlign::Right => DT_RIGHT,
        };
        DrawTextW(hdc, &mut wide, &mut bounds, format);
        SetBkMode(hdc, BACKGROUND_MODE(previous_mode as u32));
        SetTextColor(hdc, previous_color);
        SelectObject(hdc, previous);
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}

fn create_font(size: f64, bold: bool, scale: f64) -> windows::Win32::Graphics::Gdi::HFONT {
    let height = -((size * scale).round() as i32).max(1);
    let face = wide_null("Segoe UI");
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            if bold {
                FW_BOLD.0 as i32
            } else {
                FW_NORMAL.0 as i32
            },
            0,
            0,
            0,
            DEFAULT_CHARSET,
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            ANTIALIASED_QUALITY,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

/// Measure text in logical pixels using the same font as painting.
pub fn measure_text(text: &str, size: f64, bold: bool, scale: f64) -> (f64, f64) {
    let font = create_font(size, bold, scale);
    if font.is_invalid() {
        return (text.chars().count() as f64 * size * 0.55, size + 2.0);
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let previous = SelectObject(mem, HGDIOBJ(font.0));
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        DrawTextW(
            mem,
            &mut wide,
            &mut bounds,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(mem, previous);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let width = (bounds.right - bounds.left) as f64 / scale.max(0.01);
        let height = (bounds.bottom - bounds.top) as f64 / scale.max(0.01);
        (width, height)
    }
}

/// A premultiplied BGRA pixel buffer used for layered-window decoration.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
        }
    }

    pub fn fill_rounded(&mut self, rect: Rect, radius: f64, color: Color, scale: f64) {
        let x = rect.x * scale;
        let y = rect.y * scale;
        let w = rect.width * scale;
        let h = rect.height * scale;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let radius = radius.max(0.0) * scale;
        let x0 = x.floor().max(0.0) as i64;
        let y0 = y.floor().max(0.0) as i64;
        let x1 = ((x + w).ceil() as i64).min(self.width as i64);
        let y1 = ((y + h).ceil() as i64).min(self.height as i64);
        for py in y0..y1 {
            for px in x0..x1 {
                let coverage = rounded_coverage(px as f64, py as f64, x, y, w, h, radius);
                if coverage > 0.0 {
                    self.blend(px as u32, py as u32, color, coverage);
                }
            }
        }
    }

    pub fn stroke(&mut self, rect: Rect, width: f64, color: Color, scale: f64) {
        let width = width.max(0.0);
        if rect.is_empty() || width <= 0.0 {
            return;
        }
        let top = Rect::new(rect.x, rect.y, rect.width, width);
        let bottom = Rect::new(rect.x, rect.y + rect.height - width, rect.width, width);
        let left = Rect::new(rect.x, rect.y, width, rect.height);
        let right = Rect::new(rect.x + rect.width - width, rect.y, width, rect.height);
        for edge in [top, bottom, left, right] {
            self.fill_rounded(edge, 0.0, color, scale);
        }
    }

    /// Draw text inside `rect` (logical coordinates) by rasterising a coverage
    /// mask with GDI and compositing it into the premultiplied canvas.
    #[allow(clippy::too_many_arguments)]
    pub fn text_in(
        &mut self,
        rect: Rect,
        text: &str,
        size: f64,
        color: Color,
        align: TextAlign,
        bold: bool,
        scale: f64,
    ) {
        if text.is_empty() || rect.is_empty() {
            return;
        }
        let scale = scale.max(0.1);
        let width = ((rect.width * scale).round().max(1.0)) as u32;
        let height = ((rect.height * scale).round().max(1.0)) as u32;
        let offset_x = (rect.x * scale).round() as i64;
        let offset_y = (rect.y * scale).round() as i64;
        if let Some(mask) = text_mask(text, size, bold, width, height, align, scale) {
            let color = if color.a == 0 {
                config::COLOR_TOAST_TEXT
            } else {
                color
            };
            for y in 0..mask.height {
                for x in 0..mask.width {
                    let coverage = mask.data[y as usize * mask.width as usize + x as usize];
                    if coverage > 0 {
                        let px = offset_x + x as i64;
                        let py = offset_y + y as i64;
                        if px >= 0 && py >= 0 {
                            self.blend(px as u32, py as u32, color, coverage as f64 / 255.0);
                        }
                    }
                }
            }
        }
    }

    fn blend(&mut self, x: u32, y: u32, color: Color, coverage: f64) {
        if x >= self.width || y >= self.height {
            return;
        }
        let alpha = (color.a as f64 / 255.0) * coverage;
        if alpha <= 0.0 {
            return;
        }
        let inverse = 1.0 - alpha;
        let index = ((y as usize * self.width as usize) + x as usize) * 4;
        let channels = [color.b, color.g, color.r];
        for (offset, channel) in channels.iter().enumerate() {
            let value = *channel as f64 * alpha + self.pixels[index + offset] as f64 * inverse;
            self.pixels[index + offset] = value.round().clamp(0.0, 255.0) as u8;
        }
        let value = 255.0 * alpha + self.pixels[index + 3] as f64 * inverse;
        self.pixels[index + 3] = value.round().clamp(0.0, 255.0) as u8;
    }
}

struct TextMask {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

fn text_mask(
    text: &str,
    size: f64,
    bold: bool,
    width: u32,
    height: u32,
    align: TextAlign,
    scale: f64,
) -> Option<TextMask> {
    let font = create_font(size, bold, scale);
    if font.is_invalid() {
        return None;
    }
    let width = width.max(1);
    let height = height.max(1);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = ptr::null_mut();
        let bitmap = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return None;
        }
        let previous = SelectObject(mem, HGDIOBJ(bitmap.0));
        let previous_color = SetTextColor(mem, COLORREF(0x00ff_ffff));
        let previous_mode = SetBkMode(mem, TRANSPARENT);
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        let mut format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        format |= match align {
            TextAlign::Left => DT_LEFT,
            TextAlign::Center => DT_CENTER,
            TextAlign::Right => DT_RIGHT,
        };
        DrawTextW(mem, &mut wide, &mut bounds, format);

        let mut data = vec![0u8; width as usize * height as usize];
        let source = std::slice::from_raw_parts(bits as *const u8, data.len() * 4);
        for index in 0..data.len() {
            let b = source[index * 4];
            let g = source[index * 4 + 1];
            let r = source[index * 4 + 2];
            data[index] = r.max(g).max(b);
        }

        SetBkMode(mem, BACKGROUND_MODE(previous_mode as u32));
        SetTextColor(mem, previous_color);
        SelectObject(mem, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        Some(TextMask {
            width,
            height,
            data,
        })
    }
}

fn rounded_coverage(px: f64, py: f64, x: f64, y: f64, w: f64, h: f64, radius: f64) -> f64 {
    let radius = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    let cx = px + 0.5;
    let cy = py + 0.5;
    if cx < x || cy < y || cx >= x + w || cy >= y + h {
        return 0.0;
    }
    if radius <= 0.5 {
        return 1.0;
    }
    let near_left = cx < x + radius;
    let near_right = cx > x + w - radius;
    let near_top = cy < y + radius;
    let near_bottom = cy > y + h - radius;
    if !((near_left || near_right) && (near_top || near_bottom)) {
        return 1.0;
    }
    let corner_x = if near_left {
        x + radius
    } else {
        x + w - radius
    };
    let corner_y = if near_top { y + radius } else { y + h - radius };
    let dx = cx - corner_x;
    let dy = cy - corner_y;
    if dx * dx + dy * dy <= radius * radius {
        1.0
    } else {
        0.0
    }
}

/// Upload a canvas to a layered window at `dst` (screen coordinates).
pub fn update_layered(hwnd: HWND, canvas: &Canvas, dst: POINT) -> Result<()> {
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: canvas.width as i32,
                biHeight: -(canvas.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = ptr::null_mut();
        let bitmap = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .context("creating the layered window bitmap")?;
        if bits.is_null() {
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            anyhow::bail!("layered window bitmap has no pixels");
        }
        ptr::copy_nonoverlapping(canvas.pixels.as_ptr(), bits as *mut u8, canvas.pixels.len());
        let previous = SelectObject(mem, HGDIOBJ(bitmap.0));
        let size = SIZE {
            cx: canvas.width as i32,
            cy: canvas.height as i32,
        };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let result = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&dst),
            Some(&size),
            Some(mem),
            Some(&source),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(mem, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        result.context("updating the layered window")
    }
}

pub fn colorref(color: Color) -> ColorRef {
    ColorRef((color.r as u32) | ((color.g as u32) << 8) | ((color.b as u32) << 16))
}

fn phys_rect(rect: Rect, scale: f64) -> RECT {
    let x = (rect.x * scale).round() as i32;
    let y = (rect.y * scale).round() as i32;
    let width = (rect.width * scale).round().max(1.0) as i32;
    let height = (rect.height * scale).round().max(1.0) as i32;
    RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

pub fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[allow(dead_code)]
fn _assert_font_types(_: FONT_CHARSET, _: FONT_QUALITY) {}
