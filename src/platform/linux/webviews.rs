//! Content and overlay WebKitGTK views for the Linux runtime.
//!
//! Content views are created once per web cell and only hidden when zooming or
//! switching layouts, so page state and sessions survive. Overlay views
//! (context menu and prompts) are short-lived HTML surfaces.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use tao::event_loop::EventLoopProxy;
use webkit2gtk::{ContextMenuExt, ContextMenuItem, WebViewExt as WebKitViewExt};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{Rect as WryRect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtUnix};

use crate::core::events::{AppEvent, OverlayMessage, Scene, ZoomAction};
use crate::core::layout::Rect;
use crate::ui::parse_overlay_message;
use crate::webview::manager::{self, WebCellSpec};
use crate::webview::{parse_content_shortcut, CONTENT_SHORTCUTS_SCRIPT};

struct ContentView {
    webview: WebView,
    url: String,
    visible: bool,
    interactive: bool,
    bounds: Rect,
    zoom_factor: f64,
    prevent_logout: bool,
    keep_alive_seconds: u32,
    last_keep_alive: Option<Instant>,
}

const KEEP_ALIVE_SCRIPT: &str = r#"(function () {
  var t = document.body || document.documentElement;
  if (!t) return;
  t.dispatchEvent(new MouseEvent('mousemove', { bubbles: true, clientX: 1, clientY: 1 }));
  t.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Shift' }));
  t.dispatchEvent(new KeyboardEvent('keyup', { bubbles: true, key: 'Shift' }));
  try {
    fetch(location.href, { method: 'HEAD', cache: 'no-store', credentials: 'include' });
  } catch (e) { }
})();"#;

const ZOOM_STEP: f64 = 0.1;
const ZOOM_MIN: f64 = 0.25;
const ZOOM_MAX: f64 = 5.0;

#[derive(Clone, Copy)]
enum ZoomTarget {
    In,
    Out,
    Reset,
}

/// Apply a page zoom level, clamped to a range that keeps pages usable.
fn apply_zoom(view: &webkit2gtk::WebView, zoom: f64) {
    let zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    view.set_zoom_level(zoom);
    tracing::debug!(zoom, "web view zoom changed");
}

fn nudge_zoom(view: &webkit2gtk::WebView, delta: f64) {
    apply_zoom(view, view.zoom_level() + delta);
}

fn append_zoom_item(
    menu: &webkit2gtk::ContextMenu,
    view: &webkit2gtk::WebView,
    label: &str,
    target: ZoomTarget,
) {
    let action = gio::SimpleAction::new("grid-display-zoom", None);
    let view = view.clone();
    action.connect_activate(move |_, _| match target {
        ZoomTarget::In => nudge_zoom(&view, ZOOM_STEP),
        ZoomTarget::Out => nudge_zoom(&view, -ZOOM_STEP),
        ZoomTarget::Reset => apply_zoom(&view, 1.0),
    });
    menu.append(&ContextMenuItem::from_gaction(&action, label, None));
}

/// WebKitGTK has no browser chrome, so page zoom shortcuts and context-menu
/// entries that browsers normally provide must be installed on the web view.
fn install_zoom_controls(view: &webkit2gtk::WebView, cell: usize) {
    let key_view = view.clone();
    view.connect_key_press_event(move |_, event| {
        if !event.state().contains(gdk::ModifierType::CONTROL_MASK) {
            return glib::Propagation::Proceed;
        }
        match event.keyval() {
            gdk::keys::constants::plus
            | gdk::keys::constants::equal
            | gdk::keys::constants::KP_Add => nudge_zoom(&key_view, ZOOM_STEP),
            gdk::keys::constants::minus | gdk::keys::constants::KP_Subtract => {
                nudge_zoom(&key_view, -ZOOM_STEP)
            }
            gdk::keys::constants::_0 | gdk::keys::constants::KP_0 => apply_zoom(&key_view, 1.0),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });

    let scroll_view = view.clone();
    view.connect_scroll_event(move |_, event| {
        if !event.state().contains(gdk::ModifierType::CONTROL_MASK) {
            return glib::Propagation::Proceed;
        }
        let (dx, dy) = event.delta();
        let delta = match event.direction() {
            gdk::ScrollDirection::Up => ZOOM_STEP,
            gdk::ScrollDirection::Down => -ZOOM_STEP,
            gdk::ScrollDirection::Smooth if dy < 0.0 || dx < 0.0 => ZOOM_STEP,
            gdk::ScrollDirection::Smooth if dy > 0.0 || dx > 0.0 => -ZOOM_STEP,
            _ => return glib::Propagation::Proceed,
        };
        nudge_zoom(&scroll_view, delta);
        glib::Propagation::Stop
    });

    let menu_view = view.clone();
    view.connect_context_menu(move |_, menu, _event, _hit_test| {
        tracing::debug!(cell, "webkit context menu shown");
        menu.append(&ContextMenuItem::new_separator());
        append_zoom_item(menu, &menu_view, "Zoom In", ZoomTarget::In);
        append_zoom_item(menu, &menu_view, "Zoom Out", ZoomTarget::Out);
        append_zoom_item(menu, &menu_view, "Reset Zoom", ZoomTarget::Reset);
        false
    });
}

pub struct WebViews {
    context: Option<WebContext>,
    content: HashMap<usize, ContentView>,
    overlay: Option<WebView>,
}

impl WebViews {
    pub fn new(data_dir: &Path) -> Result<Self> {
        if let Some(parent) = data_dir.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::create_dir_all(data_dir)
            .with_context(|| format!("creating webview data directory {}", data_dir.display()))?;
        Ok(Self {
            context: Some(WebContext::new(Some(data_dir.to_path_buf()))),
            content: HashMap::new(),
            overlay: None,
        })
    }

    pub fn reconcile(
        &mut self,
        scene: &Scene,
        parent: &gtk::Fixed,
        proxy: &EventLoopProxy<AppEvent>,
        suppress_content: bool,
    ) -> Result<()> {
        let specs = manager::web_cells(scene);

        // Drop web views for cells that no longer host a web page.
        let desired: HashSet<usize> = specs.iter().map(|s| s.cell).collect();
        let stale: Vec<usize> = self
            .content
            .keys()
            .copied()
            .filter(|cell| !desired.contains(cell))
            .collect();
        for cell in stale {
            self.content.remove(&cell);
        }

        for spec in specs {
            let visible = spec.visible && !suppress_content;
            match self.content.get_mut(&spec.cell) {
                Some(view) => {
                    if !manager::same_url(&view.url, &spec.url) {
                        if let Err(error) = view.webview.load_url(&spec.url) {
                            tracing::warn!(%error, cell = spec.cell, "could not navigate web view");
                        } else {
                            view.url = spec.url.clone();
                        }
                    }
                    if view.bounds != spec.bounds {
                        apply_bounds(&view.webview, spec.bounds)?;
                        view.bounds = spec.bounds;
                    }
                    if view.visible != visible {
                        view.webview.set_visible(visible)?;
                        view.visible = visible;
                    }
                    if view.interactive != spec.interactive {
                        set_interactive(&view.webview, spec.interactive);
                        view.interactive = spec.interactive;
                    }
                    view.prevent_logout = spec.prevent_logout;
                    view.keep_alive_seconds = spec.keep_alive_seconds;
                }
                None => {
                    let view = self.create_content(&spec, parent, proxy)?;
                    set_interactive(&view, spec.interactive);
                    if !visible {
                        view.set_visible(false)?;
                    }
                    self.content.insert(
                        spec.cell,
                        ContentView {
                            webview: view,
                            url: spec.url.clone(),
                            visible,
                            interactive: spec.interactive,
                            bounds: spec.bounds,
                            zoom_factor: 1.0,
                            prevent_logout: spec.prevent_logout,
                            keep_alive_seconds: spec.keep_alive_seconds,
                            last_keep_alive: None,
                        },
                    );
                }
            }
        }

        Ok(())
    }

    /// Record a navigation that the page itself initiated so the next scene
    /// reconciliation does not call `load_url` a second time.
    pub fn note_navigation(&mut self, cell: usize, url: &str) {
        if let Some(view) = self.content.get_mut(&cell) {
            view.url = url.to_string();
        }
    }

    fn create_content(
        &mut self,
        spec: &WebCellSpec,
        parent: &gtk::Fixed,
        proxy: &EventLoopProxy<AppEvent>,
    ) -> Result<WebView> {
        let cell = spec.cell;
        let proxy = proxy.clone();
        let shortcut_proxy = proxy.clone();
        let mut context = self.context.take().expect("web context");
        tracing::debug!(
            cell,
            x = spec.bounds.x,
            y = spec.bounds.y,
            w = spec.bounds.width,
            h = spec.bounds.height,
            url = %spec.url,
            "creating content web view"
        );
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_bounds(wry_rect(spec.bounds))
            .with_url(&spec.url)
            .with_initialization_script(CONTENT_SHORTCUTS_SCRIPT)
            .with_ipc_handler(move |request: wry::http::Request<String>| {
                if let Some((key, ctrl)) = parse_content_shortcut(request.body()) {
                    let _ = shortcut_proxy.send_event(AppEvent::Key {
                        key,
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                }
            })
            .with_on_page_load_handler(|event, url| {
                let stage = match event {
                    wry::PageLoadEvent::Started => "started",
                    wry::PageLoadEvent::Finished => "finished",
                };
                tracing::debug!(stage, %url, "page load event");
            })
            .with_navigation_handler(move |url| {
                if !url.starts_with("about:")
                    && !url.starts_with("data:")
                    && !url.starts_with("blob:")
                {
                    let _ = proxy.send_event(AppEvent::WebNavigated { cell, url });
                }
                true
            });
        let result = builder.build_gtk(parent);
        self.context = Some(context);
        let webview = result.context("creating WebKitGTK web view")?;
        {
            use wry::WebViewExtUnix;
            let widget = webview.webview();
            tracing::debug!(
                cell,
                mapped = widget.is_mapped(),
                visible = widget.is_visible(),
                width = widget.allocated_width(),
                height = widget.allocated_height(),
                "content web view built"
            );
            install_zoom_controls(&widget, cell);
        }
        Ok(webview)
    }

    /// Replace the current overlay with an interactive HTML surface.
    pub fn show_overlay(
        &mut self,
        parent: &gtk::Fixed,
        bounds: Rect,
        document: &str,
        proxy: &EventLoopProxy<AppEvent>,
    ) -> Result<()> {
        self.close_overlay();
        let webview = self.build_overlay(parent, bounds, document, Some(proxy.clone()))?;
        webview.set_visible(true)?;
        webview.focus().ok();
        self.overlay = Some(webview);
        Ok(())
    }

    fn build_overlay(
        &mut self,
        parent: &gtk::Fixed,
        bounds: Rect,
        document: &str,
        proxy: Option<EventLoopProxy<AppEvent>>,
    ) -> Result<WebView> {
        let mut context = self.context.take().expect("web context");
        let mut builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_bounds(wry_rect(bounds))
            .with_html(document)
            .with_on_page_load_handler(|event, url| {
                let stage = match event {
                    wry::PageLoadEvent::Started => "started",
                    wry::PageLoadEvent::Finished => "finished",
                };
                tracing::debug!(stage, %url, "overlay page load event");
            })
            .with_transparent(true);
        if let Some(proxy) = proxy {
            builder = builder.with_ipc_handler(move |request: wry::http::Request<String>| {
                tracing::debug!(body = request.body(), "overlay ipc");
                if let Some(message) = parse_overlay_message(request.body()) {
                    let event = match message {
                        OverlayMessage::Menu(command) => AppEvent::MenuCommand(command),
                        OverlayMessage::PromptOk(values) => AppEvent::PromptResult {
                            accepted: true,
                            values,
                        },
                        OverlayMessage::PromptCancel => AppEvent::OverlayCancelled,
                    };
                    let _ = proxy.send_event(event);
                }
            });
        }
        let result = builder.build_gtk(parent);
        self.context = Some(context);
        result.context("creating HTML overlay")
    }

    pub fn close_overlay(&mut self) {
        if let Some(view) = self.overlay.take() {
            use wry::WebViewExtUnix;
            let widget = view.webview();
            widget.set_visible(false);
            widget.set_can_focus(false);
            // The overlay is often closed from inside its own IPC callback, so
            // tearing the WebKit view down immediately can dispatch into a
            // half-destroyed widget. Unparent and drop it on the next idle turn
            // instead; this also releases focus before a replacement overlay is
            // focused.
            if let Some(parent) = widget.parent() {
                if let Some(container) = parent.downcast_ref::<gtk::Container>() {
                    container.remove(widget.upcast_ref::<gtk::Widget>());
                }
            }
            glib::idle_add_local_once(move || drop(view));
        }
    }

    pub fn focus_overlay(&self) {
        if let Some(view) = &self.overlay {
            use wry::WebViewExtUnix;
            let widget = view.webview();
            widget.set_can_focus(true);
            widget.grab_focus();
        }
    }

    pub fn focus_cell(&self, cell: usize, input: bool) {
        if let Some(view) = self.content.get(&cell) {
            set_interactive(&view.webview, input);
            if input {
                view.webview.focus().ok();
            }
        }
    }

    pub fn zoom_cell(&mut self, cell: usize, action: ZoomAction) -> Result<Option<f64>> {
        let Some(view) = self.content.get_mut(&cell) else {
            return Ok(None);
        };
        let factor = manager::next_zoom_factor(view.zoom_factor, action);
        view.webview
            .zoom(factor)
            .context("changing web view zoom")?;
        view.zoom_factor = factor;
        Ok(Some(factor))
    }

    pub fn tick_keep_alive(&mut self) {
        let now = Instant::now();
        for (cell, view) in &mut self.content {
            if !view.prevent_logout || !view.visible {
                continue;
            }
            let secs = view.keep_alive_seconds.clamp(10, 3600) as u64;
            let due = view
                .last_keep_alive
                .map(|last| now.duration_since(last) >= Duration::from_secs(secs))
                .unwrap_or(true);
            if !due {
                continue;
            }
            view.last_keep_alive = Some(now);
            if let Err(error) = view.webview.evaluate_script(KEEP_ALIVE_SCRIPT) {
                tracing::debug!(%error, cell, "keep-alive script failed");
            } else {
                tracing::debug!(cell, "keep-alive tick");
            }
        }
    }

    pub fn clear(&mut self) {
        self.close_overlay();
        self.content.clear();
    }
}

fn set_interactive(webview: &WebView, interactive: bool) {
    use wry::WebViewExtUnix;
    let widget = webview.webview();
    widget.set_can_focus(interactive);
    widget.set_focus_on_click(interactive);
}

fn apply_bounds(webview: &WebView, bounds: Rect) -> Result<()> {
    webview
        .set_bounds(wry_rect(bounds))
        .context("resizing web view")
}

fn wry_rect(rect: Rect) -> WryRect {
    WryRect {
        position: LogicalPosition::new(rect.x, rect.y).into(),
        size: LogicalSize::new(rect.width, rect.height).into(),
    }
}
