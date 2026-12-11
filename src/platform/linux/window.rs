//! Native window creation and Cairo chrome painting for Linux.
//!
//! Layout: a Tao/GTK toplevel hosts a `GtkOverlay`.
//!
//! * main child: a `GtkFixed` with the base Cairo chrome and the content
//!   WebKitGTK views;
//! * first overlay: a `GtkDrawingArea` that captures pointer input while in
//!   view mode and paints hover/toast/tip decoration above the web views;
//! * second overlay: a `GtkFixed` that hosts transient HTML surfaces (context
//!   menu and prompts).
//!
//! Pass-through is toggled per mode so content views receive input only in
//! explicit input mode.

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Context, Result};
use gtk::glib;
use gtk::prelude::*;
use tao::event_loop::EventLoop;
use tao::platform::unix::{WindowBuilderExtUnix, WindowExtUnix};
use tao::window::{Window, WindowBuilder};

use crate::core::config::{
    self, detect_compositor, detect_session, DisplaySession, LinuxWindowBackend,
    PlatformCapabilities,
};
use crate::core::events::{AppEvent, Scene};
use crate::core::layout::Rect;
use crate::ui::renderer::{self, DrawOp, Layer, TextAlign};

pub struct LinuxWindow {
    pub window: Window,
    pub gtk_window: gtk::ApplicationWindow,
    pub overlay: gtk::Overlay,
    pub content_layer: gtk::Fixed,
    pub chrome: gtk::DrawingArea,
    /// Input-capturing decoration layer above the content views.
    pub capture: gtk::DrawingArea,
    /// Transient HTML overlays (menu/prompt).
    pub overlay_layer: gtk::Fixed,
}

/// Painting state shared with GTK's draw callbacks.
pub struct ViewState {
    pub scene: Scene,
    pub picking: bool,
}

pub fn create(event_loop: &EventLoop<AppEvent>) -> Result<LinuxWindow> {
    let window = WindowBuilder::new()
        .with_title(config::APP_NAME)
        .with_decorations(false)
        .with_maximized(true)
        .with_visible(true)
        .with_default_vbox(false)
        .build(event_loop)
        .context("creating the main window")?;

    let gtk_window = window.gtk_window().clone();

    // A black window and an RGBA visual so the HTML overlay surfaces can be
    // transparent where they do not paint.
    if let Some(screen) = gtk::gdk::Screen::default() {
        if let Some(visual) = screen.rgba_visual() {
            gtk_window.set_visual(Some(&visual));
        }
        gtk_window.set_app_paintable(true);
        let provider = gtk::CssProvider::new();
        let _ = provider.load_from_data(
            b"window { background-color: #000000; }\n\
              .grid-overlay { background-color: transparent; }\n\
              .grid-capture { background-color: transparent; }",
        );
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let overlay = gtk::Overlay::new();
    gtk_window.add(&overlay);

    let content_layer = gtk::Fixed::new();
    content_layer.set_hexpand(true);
    content_layer.set_vexpand(true);
    overlay.add(&content_layer);

    let chrome = gtk::DrawingArea::new();
    chrome.set_can_focus(false);
    chrome.set_hexpand(true);
    chrome.set_vexpand(true);
    content_layer.put(&chrome, 0, 0);

    let capture = gtk::DrawingArea::new();
    capture.set_can_focus(false);
    capture.set_hexpand(true);
    capture.set_vexpand(true);
    capture.style_context().add_class("grid-capture");
    capture.set_events(
        gtk::gdk::EventMask::BUTTON_PRESS_MASK
            | gtk::gdk::EventMask::BUTTON_RELEASE_MASK
            | gtk::gdk::EventMask::POINTER_MOTION_MASK
            | gtk::gdk::EventMask::LEAVE_NOTIFY_MASK
            | gtk::gdk::EventMask::SCROLL_MASK,
    );
    overlay.add_overlay(&capture);
    overlay.set_overlay_pass_through(&capture, false);

    let overlay_layer = gtk::Fixed::new();
    overlay_layer.set_hexpand(true);
    overlay_layer.set_vexpand(true);
    overlay_layer.style_context().add_class("grid-overlay");
    overlay.add_overlay(&overlay_layer);
    overlay.set_overlay_pass_through(&overlay_layer, true);

    overlay.show();
    content_layer.show();
    chrome.show();
    capture.show();
    overlay_layer.show();

    Ok(LinuxWindow {
        window,
        gtk_window,
        overlay,
        content_layer,
        chrome,
        capture,
        overlay_layer,
    })
}

/// Hook the base Cairo chrome painter to the scene cache.
pub fn connect_painter(window: &LinuxWindow, state: Rc<RefCell<ViewState>>) {
    let scene = state.clone();
    window.chrome.connect_draw(move |_, cr| {
        let state = scene.borrow();
        paint(&state.scene, cr);
        glib::Propagation::Proceed
    });

    let scene = state;
    window.capture.connect_draw(move |_, cr| {
        let state = scene.borrow();
        paint_overlay(&state.scene, state.picking, cr);
        glib::Propagation::Proceed
    });
}

pub fn queue_draw(window: &LinuxWindow) {
    window.chrome.queue_draw();
    window.capture.queue_draw();
}

/// Whether the capture layer should take pointer events (view mode) or let
/// them reach the content web views (input mode / open overlay).
pub fn set_capture_active(window: &LinuxWindow, active: bool) {
    // `set_overlay_pass_through` alone is not enough for a `GtkDrawingArea`
    // that owns its own GDK window: GTK still routes pointer events to the
    // capture widget. Clearing its input shape makes the widget transparent
    // to the pointer while keeping it visible for hover/toast painting.
    if active {
        window.capture.input_shape_combine_region(None);
    } else {
        let empty =
            gtk::cairo::Region::create_rectangle(&gtk::cairo::RectangleInt::new(0, 0, 0, 0));
        window.capture.input_shape_combine_region(Some(&empty));
    }
    window
        .overlay
        .set_overlay_pass_through(&window.capture, !active);
}

pub fn set_size(window: &LinuxWindow, width: f64, height: f64) {
    let width = width.max(1.0) as i32;
    let height = height.max(1.0) as i32;
    window.chrome.set_size_request(width, height);
    window.capture.set_size_request(width, height);
    window.overlay_layer.set_size_request(width, height);
    window.content_layer.queue_resize();
    window.overlay_layer.queue_resize();
}

/// Detect capabilities from the real runtime backend selected by Tao/GDK.
pub fn detect_capabilities(is_wayland: bool, is_x11: bool) -> PlatformCapabilities {
    let session = detect_session();
    let compositor = detect_compositor();
    let niri = niri_available();
    let backend = if is_wayland {
        LinuxWindowBackend::Wayland
    } else if is_x11 {
        LinuxWindowBackend::X11
    } else {
        LinuxWindowBackend::Other
    };

    let mut caps = PlatformCapabilities::baseline(session);
    caps.backend = backend;
    caps.compositor = compositor;
    caps.supports_webview = true;
    // This build never grabs global input and uses in-window overlays rather
    // than layer-shell.
    caps.can_show_global_overlay = false;
    caps.can_intercept_global_input = false;

    if is_x11 {
        caps.can_embed_external_windows = true;
        caps.can_pick_external_windows = true;
        caps.embedding_note = if session == DisplaySession::Wayland {
            "Running through XWayland: only X11/XWayland windows can be embedded.".into()
        } else {
            "X11 embedding is best-effort; some applications refuse reparenting.".into()
        };
    } else if is_wayland {
        caps.can_embed_external_windows = false;
        caps.can_pick_external_windows = niri;
        caps.embedding_note = if niri {
            "Wayland cannot embed other applications. Niri IPC is used to pick and focus external windows.".into()
        } else {
            config::WAYLAND_EMBED_UNSUPPORTED.into()
        };
    } else {
        caps.embedding_note = "Unknown display backend; external embedding disabled.".into();
    }

    caps
}

pub fn niri_available() -> bool {
    std::env::var_os("NIRI_SOCKET").is_some() && command_exists("niri")
}

pub fn command_exists(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let candidate = dir.join(name);
                candidate.is_file()
            })
        })
        .unwrap_or(false)
}

/// Repaint the base chrome (background, cells, captions, empty hints).
pub fn paint(scene: &Scene, cr: &gtk::cairo::Context) {
    for op in renderer::render_layer(scene, Layer::Base) {
        draw_op(cr, op);
    }
}

/// Decoration painted above content web views: hover border, toast and the
/// window-picking tip.
pub fn paint_overlay(scene: &Scene, picking: bool, cr: &gtk::cairo::Context) {
    for op in renderer::render_layer(scene, Layer::Overlay) {
        draw_op(cr, op);
    }
    if picking {
        draw_pick_tip(cr, scene.area);
    }
}

fn draw_op(cr: &gtk::cairo::Context, op: DrawOp) {
    match op {
        DrawOp::Fill(rect, color) => fill_rect(cr, rect, color),
        DrawOp::Stroke { rect, color, width } => stroke_rect(cr, rect, color, width),
        DrawOp::Text {
            rect,
            text,
            color,
            size,
            align,
            bold,
        } => draw_text(cr, rect, &text, color, size, align, bold),
        DrawOp::Toast {
            text,
            area,
            bottom_offset,
        } => draw_toast(cr, &text, area, bottom_offset),
    }
}

fn draw_pick_tip(cr: &gtk::cairo::Context, area: Rect) {
    let text = config::PICK_WINDOW_HINT;
    let layout = make_layout(cr, text, 12.0, false, None, TextAlign::Center);
    let (text_width, text_height) = layout.pixel_size();
    let width = (text_width as f64 + 32.0).min((area.width - 24.0).max(40.0));
    let height = (text_height as f64 + 14.0).max(30.0);
    let x = area.x + (area.width - width) / 2.0;
    let y = area.y + 16.0;

    set_color(cr, config::Color::rgba(0x20, 0x20, 0x20, 235));
    rounded_rect(cr, Rect::new(x, y, width, height), 4.0);
    let _ = cr.fill();

    set_color(cr, config::COLOR_TOAST_TEXT);
    cr.move_to(
        x + (width - text_width as f64) / 2.0,
        y + (height - text_height as f64) / 2.0,
    );
    pangocairo::functions::show_layout(cr, &layout);
}

fn set_color(cr: &gtk::cairo::Context, color: config::Color) {
    let (r, g, b, a) = color.as_f64();
    cr.set_source_rgba(r, g, b, a);
}

fn fill_rect(cr: &gtk::cairo::Context, rect: Rect, color: config::Color) {
    if rect.is_empty() {
        return;
    }
    set_color(cr, color);
    cr.rectangle(rect.x, rect.y, rect.width, rect.height);
    let _ = cr.fill();
}

fn stroke_rect(cr: &gtk::cairo::Context, rect: Rect, color: config::Color, width: f64) {
    if rect.is_empty() || width <= 0.0 {
        return;
    }
    let inset = width / 2.0;
    set_color(cr, color);
    cr.set_line_width(width);
    cr.rectangle(
        rect.x + inset,
        rect.y + inset,
        (rect.width - width).max(0.0),
        (rect.height - width).max(0.0),
    );
    let _ = cr.stroke();
}

fn make_layout(
    cr: &gtk::cairo::Context,
    text: &str,
    size: f64,
    bold: bool,
    width: Option<f64>,
    align: TextAlign,
) -> gtk::pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    let mut description = gtk::pango::FontDescription::new();
    description.set_family(renderer::ui_font_family());
    description.set_absolute_size(size * gtk::pango::SCALE as f64);
    if bold {
        description.set_weight(gtk::pango::Weight::Bold);
    }
    layout.set_font_description(Some(&description));
    layout.set_text(text);
    layout.set_single_paragraph_mode(true);
    if let Some(width) = width {
        layout.set_width((width.max(0.0) * gtk::pango::SCALE as f64) as i32);
        layout.set_ellipsize(gtk::pango::EllipsizeMode::End);
        layout.set_alignment(match align {
            TextAlign::Left => gtk::pango::Alignment::Left,
            TextAlign::Center => gtk::pango::Alignment::Center,
            TextAlign::Right => gtk::pango::Alignment::Right,
        });
    }
    layout
}

fn draw_text(
    cr: &gtk::cairo::Context,
    rect: Rect,
    text: &str,
    color: config::Color,
    size: f64,
    align: TextAlign,
    bold: bool,
) {
    if text.is_empty() || rect.is_empty() {
        return;
    }
    let layout = make_layout(cr, text, size, bold, Some(rect.width), align);
    let (_, height) = layout.pixel_size();
    let y = rect.y + ((rect.height - height as f64) / 2.0).max(0.0);
    set_color(cr, color);
    cr.move_to(rect.x, y);
    pangocairo::functions::show_layout(cr, &layout);
}

fn draw_toast(cr: &gtk::cairo::Context, text: &str, area: Rect, bottom_offset: f64) {
    let layout = make_layout(cr, text, 12.0, false, None, TextAlign::Center);
    let (text_width, text_height) = layout.pixel_size();
    let width = (text_width as f64 + 32.0).min((area.width - 24.0).max(40.0));
    let height = (text_height as f64 + 14.0).max(30.0);
    let x = area.x + (area.width - width) / 2.0;
    let y = area.y + area.height - bottom_offset - height;
    if width <= 0.0 || height <= 0.0 {
        return;
    }

    set_color(cr, config::COLOR_TOAST_BG);
    rounded_rect(cr, Rect::new(x, y, width, height), 4.0);
    let _ = cr.fill();

    set_color(cr, config::COLOR_TOAST_TEXT);
    cr.move_to(
        x + (width - text_width as f64) / 2.0,
        y + (height - text_height as f64) / 2.0,
    );
    pangocairo::functions::show_layout(cr, &layout);
}

fn rounded_rect(cr: &gtk::cairo::Context, rect: Rect, radius: f64) {
    let r = radius.min(rect.width / 2.0).min(rect.height / 2.0).max(0.0);
    cr.new_sub_path();
    cr.arc(
        rect.x + rect.width - r,
        rect.y + r,
        r,
        -std::f64::consts::FRAC_PI_2,
        0.0,
    );
    cr.arc(
        rect.x + rect.width - r,
        rect.y + rect.height - r,
        r,
        0.0,
        std::f64::consts::FRAC_PI_2,
    );
    cr.arc(
        rect.x + r,
        rect.y + rect.height - r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );
    cr.arc(
        rect.x + r,
        rect.y + r,
        r,
        std::f64::consts::PI,
        3.0 * std::f64::consts::FRAC_PI_2,
    );
    cr.close_path();
}
