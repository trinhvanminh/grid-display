//! WebView2 content and overlay views for the Windows runtime.
//!
//! Content views are created once per web cell and only hidden when zooming,
//! switching layouts or picking a window, so sessions and page state survive.
//! Overlay views (context menu and prompts) are short-lived HTML surfaces.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tao::event_loop::EventLoopProxy;
use tao::window::Window;
use webview2_com::{
    ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2Environment9, ICoreWebView2_11,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU,
    },
};
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{
    Rect as WryRect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
};

use crate::core::events::{AppEvent, Key, OverlayMessage, Scene, ZoomAction};
use crate::core::layout::Rect;
use crate::ui::parse_overlay_message;
use crate::webview::manager::{self, WebCellSpec};
use crate::webview::{parse_content_shortcut, CONTENT_SHORTCUTS_SCRIPT};

use super::window;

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
    profile: String,
}

pub struct WebViews {
    context: Option<WebContext>,
    contexts: HashMap<String, WebContext>,
    data_dir: PathBuf,
    content: HashMap<usize, ContentView>,
    overlay: Option<WebView>,
    /// Hidden transparent window that hosts `overlay`.
    overlay_window: Window,
}

impl WebViews {
    pub fn new(data_dir: &Path, overlay_window: Window) -> Result<Self> {
        if let Some(parent) = data_dir.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::create_dir_all(data_dir)
            .with_context(|| format!("creating webview data directory {}", data_dir.display()))?;
        Ok(Self {
            context: Some(WebContext::new(Some(data_dir.to_path_buf()))),
            contexts: HashMap::new(),
            data_dir: data_dir.to_path_buf(),
            content: HashMap::new(),
            overlay: None,
            overlay_window,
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
            let profile = spec.profile.trim().to_string();
            let recreate = self
                .content
                .get(&spec.cell)
                .is_some_and(|view| view.profile != profile);
            if recreate {
                self.content.remove(&spec.cell);
            }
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
                    if (view.zoom_factor - spec.zoom_factor).abs() > 0.001
                        && view.zoom_factor == 1.0
                        && (spec.zoom_factor - 1.0).abs() > 0.001
                    {
                        // apply saved zoom once for existing views that still have default zoom
                        if view.webview.zoom(spec.zoom_factor).is_ok() {
                            view.zoom_factor = spec.zoom_factor;
                        }
                    }
                    view.prevent_logout = spec.prevent_logout;
                    view.keep_alive_seconds = spec.keep_alive_seconds;
                    view.profile = profile;
                }
                None => {
                    let old = self.content.remove(&spec.cell);
                    let view = self.create_content(&spec, parent, proxy)?;
                    let mut zoom_factor = spec.zoom_factor;
                    if (zoom_factor - 1.0).abs() > 0.001 {
                        if let Err(error) = view.zoom(zoom_factor) {
                            tracing::warn!(%error, cell = spec.cell, "could not apply saved zoom");
                            zoom_factor = 1.0;
                        }
                    }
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
                            zoom_factor,
                            prevent_logout: spec.prevent_logout,
                            keep_alive_seconds: spec.keep_alive_seconds,
                            last_keep_alive: old.and_then(|v| v.last_keep_alive),
                            profile: spec.profile.clone(),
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
        let navigation_proxy = proxy.clone();
        let shortcut_proxy = proxy.clone();
        let profile = spec.profile.trim().to_string();
        tracing::debug!(
            cell,
            x = spec.bounds.x,
            y = spec.bounds.y,
            w = spec.bounds.width,
            h = spec.bounds.height,
            url = %spec.url,
            profile = %profile,
            "creating content web view"
        );
        let build = |ctx: &mut WebContext| {
            WebViewBuilder::new_with_web_context(ctx)
                .with_bounds(wry_rect(spec.bounds))
                .with_url(&spec.url)
                .with_focused(false)
                .with_initialization_script(CONTENT_SHORTCUTS_SCRIPT)
                .with_default_context_menus(true)
                .with_browser_accelerator_keys(true)
                .with_devtools(true)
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
                        let _ = navigation_proxy.send_event(AppEvent::WebNavigated { cell, url });
                    }
                    true
                })
                .build_as_child(parent)
                .context("creating WebView2 content view")
        };

        let view = if profile.is_empty() {
            let mut context = self.context.take().expect("web context");
            let result = build(&mut context);
            self.context = Some(context);
            result?
        } else {
            let ctx = self.contexts.entry(profile.clone()).or_insert_with(|| {
                let mut dir = self.data_dir.clone();
                dir.push("profiles");
                dir.push(sanitize_profile_name(&profile));
                let _ = std::fs::create_dir_all(&dir);
                WebContext::new(Some(dir))
            });
            build(ctx)?
        };
        if let Err(error) = install_grid_context_menu(&view, proxy) {
            tracing::warn!(%error, cell, "could not extend WebView2 context menu");
        }
        Ok(view)
    }

    /// Replace the current overlay with an interactive HTML surface covering
    /// the whole client area. It lives in its own transparent top-level window,
    /// so the grid underneath is never hidden or repainted.
    pub fn show_overlay(
        &mut self,
        parent: &Window,
        document: &str,
        proxy: &EventLoopProxy<AppEvent>,
    ) -> Result<()> {
        self.close_overlay();
        let (width, height) = window::fit_overlay(&self.overlay_window, parent);
        let bounds = Rect::new(0.0, 0.0, width, height);
        let webview = build_overlay(
            &mut self.context,
            &self.overlay_window,
            bounds,
            document,
            proxy,
        )?;
        self.overlay_window.set_visible(true);
        self.overlay_window.set_focus();
        webview.focus().ok();
        self.overlay = Some(webview);
        Ok(())
    }

    pub fn close_overlay(&mut self) {
        // Hide the window before dropping the WebView so its last frame is
        // never drawn over a half-torn-down child window.
        self.overlay_window.set_visible(false);
        if let Some(view) = self.overlay.take() {
            let _ = view.set_visible(false);
            drop(view);
        }
    }

    pub fn focus_overlay(&self) {
        self.overlay_window.set_focus();
        if let Some(view) = &self.overlay {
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

    pub fn zoom_cell(&mut self, cell: usize, action: ZoomAction) -> Result<Option<f64>> {
        let Some(view) = self.content.get_mut(&cell) else {
            return Ok(None);
        };
        let factor = manager::next_zoom_factor(view.zoom_factor, action);
        view.webview
            .zoom(factor)
            .context("changing web view zoom")?;
        view.zoom_factor = factor;
        tracing::debug!(cell, zoom = factor, "web view zoom changed");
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

    pub fn remove_cell(&mut self, cell: usize) {
        self.content.remove(&cell);
    }

    pub fn clear(&mut self) {
        self.close_overlay();
        self.content.clear();
    }
}

fn sanitize_profile_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push_str("default");
    }
    out.truncate(64);
    out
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

fn install_grid_context_menu(webview: &WebView, proxy: &EventLoopProxy<AppEvent>) -> Result<()> {
    let environment = webview
        .environment()
        .cast::<ICoreWebView2Environment9>()
        .context("WebView2 runtime does not support custom context menu items")?;
    let core = webview
        .webview()
        .cast::<ICoreWebView2_11>()
        .context("WebView2 runtime does not support context menu events")?;
    let devtools_core = webview
        .webview()
        .cast::<ICoreWebView2>()
        .context("WebView2 runtime does not support developer tools")?;
    let proxy = proxy.clone();
    let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
        if let Some(args) = args {
            if let Err(error) =
                append_grid_context_menu(&environment, &args, &proxy, &devtools_core)
            {
                tracing::warn!(%error, "could not add Grid Display context menu items");
            }
        }
        Ok(())
    }));
    let mut token = 0;
    unsafe {
        core.add_ContextMenuRequested(&handler, &mut token)
            .context("registering the WebView2 context menu handler")?;
    }
    Ok(())
}

fn append_grid_context_menu(
    environment: &ICoreWebView2Environment9,
    args: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ContextMenuRequestedEventArgs,
    proxy: &EventLoopProxy<AppEvent>,
    devtools_core: &ICoreWebView2,
) -> windows::core::Result<()> {
    unsafe {
        let menu_items = args.MenuItems()?;
        let mut count = 0;
        menu_items.Count(&mut count)?;

        let separator_label = HSTRING::new();
        let separator = environment.CreateContextMenuItem(
            PCWSTR(separator_label.as_ptr()),
            None,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
        )?;
        menu_items.InsertValueAtIndex(count, &separator)?;

        let submenu_label = HSTRING::from("Grid Display");
        let submenu = environment.CreateContextMenuItem(
            PCWSTR(submenu_label.as_ptr()),
            None,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU,
        )?;
        let items = submenu.Children()?;
        add_grid_context_item(
            environment,
            &items,
            0,
            "Toggle input mode (F2)",
            Key::F2,
            proxy,
        )?;
        add_devtools_context_item(environment, &items, 1, devtools_core)?;
        menu_items.InsertValueAtIndex(count + 1, &submenu)?;
    }
    Ok(())
}

fn add_grid_context_item(
    environment: &ICoreWebView2Environment9,
    items: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ContextMenuItemCollection,
    index: u32,
    label: &str,
    key: Key,
    proxy: &EventLoopProxy<AppEvent>,
) -> windows::core::Result<()> {
    let label = HSTRING::from(label);
    unsafe {
        let item = environment.CreateContextMenuItem(
            PCWSTR(label.as_ptr()),
            None,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        )?;
        let proxy = proxy.clone();
        let handler = CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
            let _ = proxy.send_event(AppEvent::Key {
                key,
                ctrl: false,
                alt: false,
                repeat: false,
            });
            Ok(())
        }));
        let mut token = 0;
        item.add_CustomItemSelected(&handler, &mut token)?;
        items.InsertValueAtIndex(index, &item)?;
    }
    Ok(())
}

fn add_devtools_context_item(
    environment: &ICoreWebView2Environment9,
    items: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ContextMenuItemCollection,
    index: u32,
    devtools_core: &ICoreWebView2,
) -> windows::core::Result<()> {
    let label = HSTRING::from("Open developer tools");
    unsafe {
        let item = environment.CreateContextMenuItem(
            PCWSTR(label.as_ptr()),
            None,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        )?;
        let devtools_core = devtools_core.clone();
        let handler = CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
            devtools_core.OpenDevToolsWindow()?;
            Ok(())
        }));
        let mut token = 0;
        item.add_CustomItemSelected(&handler, &mut token)?;
        items.InsertValueAtIndex(index, &item)?;
    }
    Ok(())
}

fn build_overlay(
    context: &mut Option<WebContext>,
    parent: &Window,
    bounds: Rect,
    document: &str,
    proxy: &EventLoopProxy<AppEvent>,
) -> Result<WebView> {
    let mut ctx = context.take().expect("web context");
    let proxy = proxy.clone();
    let builder = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_bounds(wry_rect(bounds))
        .with_html(document)
        .with_transparent(true)
        .with_focused(true)
        .with_on_page_load_handler(|event, url| {
            let stage = match event {
                wry::PageLoadEvent::Started => "started",
                wry::PageLoadEvent::Finished => "finished",
            };
            tracing::debug!(stage, %url, "overlay page load event");
        })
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
    *context = Some(ctx);
    result.context("creating HTML overlay")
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
