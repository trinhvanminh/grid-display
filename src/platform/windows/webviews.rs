//! WebView2 content and overlay views for the Windows runtime.
//!
//! Content views are created once per web cell and only hidden when zooming,
//! switching layouts or picking a window, so sessions and page state survive.
//! Overlay views (context menu and prompts) are short-lived HTML surfaces.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use tao::event_loop::EventLoopProxy;
use tao::window::Window;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{Rect as WryRect, WebContext, WebView, WebViewBuilder, WebViewExtWindows};

use crate::core::events::{AppEvent, OverlayMessage, Scene};
use crate::core::layout::Rect;
use crate::ui::parse_overlay_message;
use crate::webview::manager::{self, WebCellSpec};

struct ContentView {
    webview: WebView,
    url: String,
    visible: bool,
    interactive: bool,
    bounds: Rect,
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
        parent: &Window,
        proxy: &EventLoopProxy<AppEvent>,
        suppress_content: bool,
    ) -> Result<()> {
        let specs = manager::web_cells(scene);

        let desired: HashSet<usize> = specs.iter().map(|spec| spec.cell).collect();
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
            let interactive = spec.interactive && !suppress_content;
            match self.content.get_mut(&spec.cell) {
                Some(view) => {
                    if !manager::same_url(&view.url, &spec.url) {
                        if let Err(error) = view.webview.load_url(&spec.url) {
                            tracing::warn!(
                                %error,
                                cell = spec.cell,
                                "could not navigate web view"
                            );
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
                    if view.interactive != interactive {
                        set_interactive(&view.webview, interactive);
                        view.interactive = interactive;
                    }
                }
                None => {
                    let view = self.create_content(&spec, parent, proxy)?;
                    set_interactive(&view, interactive);
                    if !visible {
                        view.set_visible(false)?;
                    }
                    self.content.insert(
                        spec.cell,
                        ContentView {
                            webview: view,
                            url: spec.url.clone(),
                            visible,
                            interactive,
                            bounds: spec.bounds,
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
        parent: &Window,
        proxy: &EventLoopProxy<AppEvent>,
    ) -> Result<WebView> {
        let cell = spec.cell;
        let proxy = proxy.clone();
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
            .with_focused(false)
            .with_navigation_handler(move |url| {
                if !url.starts_with("about:")
                    && !url.starts_with("data:")
                    && !url.starts_with("blob:")
                {
                    let _ = proxy.send_event(AppEvent::WebNavigated { cell, url });
                }
                true
            });
        let result = builder.build_as_child(parent);
        self.context = Some(context);
        result.context("creating WebView2 content view")
    }

    /// Replace the current overlay with an interactive HTML surface covering
    /// the whole client area.
    pub fn show_overlay(
        &mut self,
        parent: &Window,
        bounds: Rect,
        document: &str,
        proxy: &EventLoopProxy<AppEvent>,
    ) -> Result<()> {
        self.close_overlay();
        let webview = self.build_overlay(parent, bounds, document, proxy)?;
        webview.set_visible(true)?;
        let hwnd = webview.hwnd();
        unsafe {
            let _ = EnableWindow(hwnd, true);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        webview.focus().ok();
        self.overlay = Some(webview);
        Ok(())
    }

    fn build_overlay(
        &mut self,
        parent: &Window,
        bounds: Rect,
        document: &str,
        proxy: &EventLoopProxy<AppEvent>,
    ) -> Result<WebView> {
        let mut context = self.context.take().expect("web context");
        let proxy = proxy.clone();
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_bounds(wry_rect(bounds))
            .with_html(document)
            .with_transparent(true)
            .with_focused(true)
            .with_ipc_handler(move |request: wry::http::Request<String>| {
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
        let result = builder.build_as_child(parent);
        self.context = Some(context);
        result.context("creating HTML overlay")
    }

    pub fn close_overlay(&mut self) {
        if let Some(view) = self.overlay.take() {
            let _ = view.set_visible(false);
            let hwnd = view.hwnd();
            unsafe {
                let _ = EnableWindow(hwnd, false);
            }
            drop(view);
        }
    }

    /// Raise the overlay above recently created content child windows.
    pub fn bring_overlay_to_front(&self) {
        if let Some(view) = &self.overlay {
            let hwnd = view.hwnd();
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn focus_overlay(&self) {
        if let Some(view) = &self.overlay {
            let hwnd = view.hwnd();
            unsafe {
                let _ = EnableWindow(hwnd, true);
            }
            if let Err(error) = view.focus() {
                tracing::warn!(%error, "could not focus the HTML overlay");
            }
        }
    }

    pub fn focus_cell(&self, cell: usize, input: bool) {
        if let Some(view) = self.content.get(&cell) {
            set_interactive(&view.webview, input);
            if input {
                let hwnd = view.webview.hwnd();
                unsafe {
                    let _ = EnableWindow(hwnd, true);
                }
                if let Err(error) = view.webview.focus() {
                    tracing::warn!(%error, "could not focus the content web view");
                }
            }
        }
    }

    pub fn remove_cell(&mut self, cell: usize) {
        self.content.remove(&cell);
    }

    pub fn clear(&mut self) {
        self.close_overlay();
        self.content.clear();
    }
}

fn set_interactive(webview: &WebView, interactive: bool) {
    let hwnd = webview.hwnd();
    unsafe {
        // A disabled child window is skipped by hit testing, so view-mode
        // mouse input reaches the main window (hover and zoom handling).
        let _ = EnableWindow(hwnd, interactive);
        if interactive {
            let _ = SetFocus(Some(hwnd));
        }
    }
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
