//! Windows application runtime: Tao event loop, Win32 input, WebView2 content,
//! native embedding and the layered decoration window.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::Result;
use tao::event::{
    ElementState, Event, KeyEvent, MouseButton as TaoMouseButton, StartCause, WindowEvent,
};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::keyboard::{KeyCode, ModifiersState};
use tracing::{info, warn};

use crate::core::cell::CellKind;
use crate::core::config::{self, state_path, webview_data_dir};
use crate::core::events::{AppEvent, Effect, Key, MenuRequest, MouseButton, PromptRequest, Scene};
use crate::core::layout::Rect;
use crate::core::persistence::Persistence;
use crate::core::App;
use crate::ui::{menu, prompt};

use super::config_capabilities;
use super::{hotkeys, overlay, pick, power, programs, webviews, window};

pub fn run() -> Result<()> {
    init_tracing();

    let persistence = Persistence::new(state_path());
    let loaded = persistence.load();
    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = window::create(&event_loop)?;
    let overlay_window = window::create_overlay(&event_loop, window.hwnd)?;

    let mut capabilities = config_capabilities();
    if let Err(error) = hotkeys::install(window.hwnd, proxy.clone()) {
        warn!(%error, "global keyboard shortcuts unavailable");
        capabilities.can_intercept_global_input = false;
    }
    if let Err(error) = pick::install(window.hwnd, proxy.clone()) {
        warn!(%error, "window picking unavailable");
        capabilities.can_pick_external_windows = false;
    }
    info!(
        embed = capabilities.can_embed_external_windows,
        pick = capabilities.can_pick_external_windows,
        input = capabilities.can_intercept_global_input,
        "display capabilities"
    );

    let mut app = App::new(
        loaded.state,
        loaded.warnings,
        persistence,
        capabilities.clone(),
    );
    let mut runtime = WindowsRuntime::new(window, overlay_window, proxy.clone(), capabilities)?;

    // Measure after `WindowsRuntime::new` applied fullscreen. Reading the size
    // before that point yields the pre-fullscreen work area (taskbar excluded)
    // and paints a black strip along the bottom on the first frame.
    let scale = runtime.window.window.scale_factor();
    let size = runtime.window.window.inner_size();
    let effects = app.handle(AppEvent::Resized {
        width: size.width as f64 / scale,
        height: size.height as f64 / scale,
        scale,
    });
    runtime.apply(&mut app, effects);

    let effects = app.startup_effects();
    runtime.apply(&mut app, effects);
    // Paint the fully initialised scene once now. Without this the first
    // frame can still show the runtime's empty placeholder scene (black).
    runtime.paint_now();

    let mut last_tick = Instant::now();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(250));

        match event {
            Event::NewEvents(StartCause::Init) => {
                info!("Grid Display started");
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if last_tick.elapsed() >= Duration::from_millis(200) {
                    last_tick = Instant::now();
                    runtime.tick(&mut app);
                }
            }
            Event::WindowEvent {
                event, window_id, ..
            } if window_id == runtime.window.window.id() => match event {
                WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                    runtime.shutdown(&mut app);
                    std::process::exit(0);
                }
                WindowEvent::Resized(size) => {
                    if size.width == 0 || size.height == 0 {
                        return;
                    }
                    let scale = runtime.window.window.scale_factor();
                    runtime.scale = scale;
                    let effects = app.handle(AppEvent::Resized {
                        width: size.width as f64 / scale,
                        height: size.height as f64 / scale,
                        scale,
                    });
                    runtime.apply(&mut app, effects);
                }
                WindowEvent::ScaleFactorChanged { .. } => {
                    let scale = runtime.window.window.scale_factor();
                    let size = runtime.window.window.inner_size();
                    runtime.scale = scale;
                    let effects = app.handle(AppEvent::Resized {
                        width: size.width as f64 / scale,
                        height: size.height as f64 / scale,
                        scale,
                    });
                    runtime.apply(&mut app, effects);
                }
                WindowEvent::Focused(false) => {
                    let effects = app.handle(AppEvent::FocusLost);
                    runtime.apply(&mut app, effects);
                }
                WindowEvent::ModifiersChanged(modifiers) => {
                    runtime.modifiers = modifiers;
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    runtime.handle_keyboard(&mut app, event);
                }
                WindowEvent::CursorMoved { position, .. } => {
                    if runtime.scene.overlay_active
                        || runtime.picking_cell.is_some()
                        || runtime.scene.input_mode
                    {
                        return;
                    }
                    let effects = app.handle(AppEvent::PointerMoved {
                        x: position.x / runtime.scale.max(0.1),
                        y: position.y / runtime.scale.max(0.1),
                    });
                    runtime.apply(&mut app, effects);
                }
                WindowEvent::CursorLeft { .. } => {
                    if runtime.scene.overlay_active
                        || runtime.picking_cell.is_some()
                        || runtime.scene.input_mode
                    {
                        return;
                    }
                    let effects = app.handle(AppEvent::PointerLeft);
                    runtime.apply(&mut app, effects);
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button,
                    ..
                } => {
                    if runtime.scene.overlay_active {
                        // The overlay lives in its own window above the grid,
                        // so a press delivered to the main window came from
                        // outside it and should dismiss the overlay.
                        let effects = app.handle(AppEvent::OverlayCancelled);
                        runtime.apply(&mut app, effects);
                        return;
                    }
                    if runtime.picking_cell.is_some() || runtime.scene.input_mode {
                        return;
                    }
                    let Some(button) = map_button(button) else {
                        return;
                    };
                    let now = Instant::now();
                    if button == MouseButton::Left {
                        if let Some(previous) = runtime.last_left_click {
                            if now.duration_since(previous) < Duration::from_millis(250) {
                                return;
                            }
                        }
                        runtime.last_left_click = Some(now);
                    }
                    let (x, y) =
                        window::cursor_logical(runtime.window.hwnd, runtime.scale.max(0.1));
                    let effects = app.handle(AppEvent::PointerPressed { x, y, button });
                    runtime.apply(&mut app, effects);
                }
                _ => {}
            },
            Event::RedrawRequested(window_id) if window_id == runtime.window.window.id() => {
                runtime.paint();
            }
            Event::UserEvent(event) => {
                runtime.handle_user_event(&mut app, event);
            }
            Event::LoopDestroyed => {
                runtime.shutdown(&mut app);
            }
            _ => {}
        }
    });
}

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("grid_display=info,warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

pub struct WindowsRuntime {
    window: window::MainWindow,
    views: webviews::WebViews,
    programs: programs::ProgramManager,
    decor: overlay::DecorOverlay,
    power: power::PowerHold,
    proxy: EventLoopProxy<AppEvent>,
    scene: Scene,
    scale: f64,
    modifiers: ModifiersState,
    last_left_click: Option<Instant>,
    status_sent: HashMap<usize, Option<String>>,
    picking_cell: Option<usize>,
    pick_started: Option<Instant>,
    pick_tip: Option<overlay::LayeredWindow>,
    shutdown_done: bool,
}

impl WindowsRuntime {
    fn new(
        window: window::MainWindow,
        overlay_window: tao::window::Window,
        proxy: EventLoopProxy<AppEvent>,
        capabilities: config::PlatformCapabilities,
    ) -> Result<Self> {
        let views = webviews::WebViews::new(&webview_data_dir(), overlay_window)?;
        let decor = overlay::DecorOverlay::new(window.hwnd)?;
        let scale = window.window.scale_factor();
        let size = window.window.inner_size();
        let _ = capabilities;
        // Default to fullscreen (user request); F11 toggles.
        window
            .window
            .set_fullscreen(Some(tao::window::Fullscreen::Borderless(None)));
        Ok(Self {
            window,
            views,
            programs: programs::ProgramManager::new(),
            decor,
            power: power::PowerHold::acquire(),
            proxy,
            scene: Scene {
                area: Rect::new(
                    0.0,
                    0.0,
                    size.width as f64 / scale,
                    size.height as f64 / scale,
                ),
                rows: 2,
                cols: 2,
                cells: Vec::new(),
                zoom: None,
                hover: None,
                input_mode: false,
                overlay_active: false,
                toolbar_visible: true,
                fullscreen: true,
                preset_name: "Preset 1".to_string(),
                toast: None,
                scale,
            },
            scale,
            modifiers: ModifiersState::default(),
            last_left_click: None,
            status_sent: HashMap::new(),
            picking_cell: None,
            pick_started: None,
            pick_tip: None,
            shutdown_done: false,
        })
    }

    fn tick(&mut self, app: &mut App) {
        let statuses = self.programs.tick();
        self.emit_statuses(statuses);
        self.views.tick_keep_alive();

        if let Some(started) = self.pick_started {
            if started.elapsed() >= config::WINDOW_PICK_TIMEOUT {
                self.finish_pick();
                let _ = self.proxy.send_event(AppEvent::WindowPickCancelled);
            }
        }

        let effects = app.handle(AppEvent::Tick);
        self.apply(app, effects);
    }

    fn handle_keyboard(&mut self, app: &mut App, event: KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let ctrl = self.modifiers.control_key();
        let key = match event.physical_key {
            KeyCode::F1 => Key::F1,
            KeyCode::F2 => Key::F2,
            KeyCode::F11 => Key::F11,
            KeyCode::Escape => Key::Escape,
            KeyCode::Equal | KeyCode::NumpadAdd if ctrl => Key::ZoomIn,
            KeyCode::Minus | KeyCode::NumpadSubtract if ctrl => Key::ZoomOut,
            KeyCode::Digit0 if ctrl => Key::ZoomReset,
            KeyCode::Digit1 => Key::Digit(1),
            KeyCode::Digit2 => Key::Digit(2),
            KeyCode::Digit3 => Key::Digit(3),
            KeyCode::Digit4 => Key::Digit(4),
            KeyCode::Digit5 => Key::Digit(5),
            KeyCode::Digit6 => Key::Digit(6),
            KeyCode::Digit7 => Key::Digit(7),
            KeyCode::Digit8 => Key::Digit(8),
            KeyCode::Digit9 => Key::Digit(9),
            _ => return,
        };
        if hotkeys::is_installed() {
            return;
        }
        let effects = app.handle(AppEvent::Key {
            key,
            ctrl,
            alt: self.modifiers.alt_key(),
            repeat: event.repeat,
        });
        self.apply(app, effects);
    }

    fn handle_user_event(&mut self, app: &mut App, event: AppEvent) {
        match &event {
            AppEvent::WindowPicked { .. } => {
                if let Some(result) = pick::take_result() {
                    if let Some(cell) = self.picking_cell {
                        self.programs.set_pending_adopt(cell, result.hwnd);
                    }
                }
                self.finish_pick();
            }
            AppEvent::WindowPickCancelled => {
                let _ = pick::take_result();
                self.finish_pick();
            }
            AppEvent::WebNavigated { cell, url } => {
                self.views.note_navigation(*cell, url);
            }
            _ => {}
        }
        let effects = app.handle(event);
        self.apply(app, effects);
    }

    fn apply(&mut self, app: &mut App, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Scene(scene) => self.apply_scene(&scene),
                Effect::ShowMenu(request) => {
                    if let Err(error) = self.show_menu(&request) {
                        warn!(%error, "could not show menu");
                    }
                }
                Effect::ShowPrompt(request) => {
                    if let Err(error) = self.show_prompt(&request) {
                        warn!(%error, "could not show prompt");
                    }
                }
                Effect::CloseOverlay => self.close_overlay(),
                Effect::Toast(text) => {
                    app.toast(text);
                    let scene = app.scene();
                    self.apply_scene(&scene);
                }
                Effect::OpenFilePicker { .. } => self.open_file_picker(),
                Effect::StartWindowPick { cell } => self.start_pick(cell),
                Effect::CancelWindowPick => self.cancel_pick(),
                Effect::FocusContent { cell, input } => {
                    self.views.focus_cell(cell, input);
                    if input {
                        self.programs.focus_cell(cell);
                    } else {
                        window::focus_main(self.window.hwnd);
                    }
                }
                Effect::FocusMain => window::focus_main(self.window.hwnd),
                Effect::ResetContent => {
                    self.cancel_pick();
                    self.programs.reset_all();
                    self.views.clear();
                    self.status_sent.clear();
                }
                Effect::ResetCell { cell } => {
                    self.programs.reset_cell(cell);
                    self.views.remove_cell(cell);
                    self.status_sent.remove(&cell);
                }
                Effect::ZoomWebView { cell, action } => match self.views.zoom_cell(cell, action) {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        let message =
                            "Could not zoom this website because its web view is unavailable."
                                .to_string();
                        warn!(cell, "could not zoom web view: view is unavailable");
                        let _ = self.proxy.send_event(AppEvent::Notify(message));
                    }
                    Err(error) => {
                        warn!(%error, cell, "could not zoom web view");
                        let _ = self.proxy.send_event(AppEvent::Notify(format!(
                            "Failed to zoom website: {error}"
                        )));
                    }
                },
                Effect::ToggleFullscreen => {
                    let fs = self.window.window.fullscreen().is_none();
                    if fs {
                        self.window
                            .window
                            .set_fullscreen(Some(tao::window::Fullscreen::Borderless(None)));
                    } else {
                        self.window.window.set_fullscreen(None);
                        // Restore a normal decorated window with standard buttons.
                        self.window.window.set_maximized(false);
                        window::apply_work_area(&self.window.window);
                    }
                }
                Effect::MinimizeWindow => {
                    self.window.window.set_minimized(true);
                }
                Effect::HideWindow => {
                    // Safe/reversible hide behavior.
                    self.window.window.set_minimized(true);
                }
                Effect::Quit => {
                    self.shutdown(app);
                    std::process::exit(0);
                }
            }
        }
    }

    fn apply_scene(&mut self, scene: &Scene) {
        tracing::debug!(
            area_w = scene.area.width,
            area_h = scene.area.height,
            rows = scene.rows,
            cols = scene.cols,
            zoom = ?scene.zoom,
            input_mode = scene.input_mode,
            overlay = scene.overlay_active,
            "applying scene"
        );
        let base_changed = scene_base_signature(&self.scene) != scene_base_signature(scene)
            || (self.scene.area.width - scene.area.width).abs() > 0.1
            || (self.scene.area.height - scene.area.height).abs() > 0.1;
        let decor_changed = scene_decor_signature(&self.scene) != scene_decor_signature(scene);

        self.scene = scene.clone();
        self.scale = scene.scale.max(0.1);
        hotkeys::set_context(
            scene.input_mode,
            self.picking_cell.is_some(),
            scene.overlay_active,
            scene
                .zoomed()
                .is_some_and(|cell| cell.kind == CellKind::Web),
        );
        pick::set_active(self.picking_cell.is_some());

        let suppress = self.picking_cell.is_some();
        if let Err(error) = self
            .views
            .reconcile(scene, &self.window.window, &self.proxy, suppress)
        {
            warn!(%error, "could not reconcile web views");
            let _ = self
                .proxy
                .send_event(AppEvent::Notify(format!("Failed: {error}")));
        }

        let statuses = self.programs.reconcile(scene, self.window.hwnd, suppress);
        self.emit_statuses(statuses);

        if scene.overlay_active {
            self.views.focus_overlay();
        }

        if decor_changed || base_changed {
            self.refresh_decor();
        }
        if base_changed {
            self.window.window.request_redraw();
        }
    }

    fn paint(&mut self) {
        window::paint(self.window.hwnd, &self.scene, self.scale);
    }

    fn paint_now(&self) {
        window::paint_now(self.window.hwnd, &self.scene, self.scale);
    }

    fn refresh_decor(&mut self) {
        let wants = self.picking_cell.is_none()
            && !self.scene.overlay_active
            && (self.scene.toast.is_some()
                || self.scene.input_mode
                || (self.scene.zoom.is_none() && self.scene.hover.is_some()));
        if wants {
            if let Err(error) = self.decor.update(self.window.hwnd, &self.scene) {
                warn!(%error, "could not update decoration overlay");
            }
        } else {
            self.decor.hide();
        }
    }

    fn emit_statuses(&mut self, statuses: Vec<(usize, Option<String>)>) {
        for (cell, status) in statuses {
            self.set_status(cell, status);
        }
    }

    fn set_status(&mut self, cell: usize, status: Option<String>) {
        let previous = self.status_sent.get(&cell).cloned().unwrap_or(None);
        if previous == status {
            return;
        }
        self.status_sent.insert(cell, status.clone());
        let _ = self
            .proxy
            .send_event(AppEvent::ProgramStatus { cell, status });
    }

    fn show_menu(&mut self, request: &MenuRequest) -> Result<()> {
        let document = menu::build_html(request);
        self.views
            .show_overlay(&self.window.window, &document, &self.proxy)?;
        self.scene.overlay_active = true;
        self.decor.hide();
        hotkeys::set_context(
            self.scene.input_mode,
            self.picking_cell.is_some(),
            true,
            self.scene
                .zoomed()
                .is_some_and(|cell| cell.kind == CellKind::Web),
        );
        self.window.window.request_redraw();
        Ok(())
    }

    fn show_prompt(&mut self, request: &PromptRequest) -> Result<()> {
        let document = prompt::build_html(request);
        self.views
            .show_overlay(&self.window.window, &document, &self.proxy)?;
        self.scene.overlay_active = true;
        self.decor.hide();
        hotkeys::set_context(
            self.scene.input_mode,
            self.picking_cell.is_some(),
            true,
            self.scene
                .zoomed()
                .is_some_and(|cell| cell.kind == CellKind::Web),
        );
        self.window.window.request_redraw();
        Ok(())
    }

    fn close_overlay(&mut self) {
        tracing::debug!("closing overlay");
        self.views.close_overlay();
        self.scene.overlay_active = false;
        hotkeys::set_context(
            self.scene.input_mode,
            self.picking_cell.is_some(),
            false,
            self.scene
                .zoomed()
                .is_some_and(|cell| cell.kind == CellKind::Web),
        );
        window::focus_main(self.window.hwnd);
        self.refresh_decor();
        self.window.window.request_redraw();
    }

    fn open_file_picker(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_parent(&self.window.window)
            .set_title("Select program")
            .add_filter("Programs", &["exe", "com", "bat", "cmd", "lnk"])
            .add_filter("All files", &["*"])
            .pick_file();
        match picked {
            Some(path) => {
                let title = path
                    .file_stem()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                let _ = self
                    .proxy
                    .send_event(AppEvent::ProgramSelected { path, title });
            }
            None => {
                let _ = self.proxy.send_event(AppEvent::OverlayCancelled);
            }
        }
    }

    fn start_pick(&mut self, cell: usize) {
        if self.picking_cell.is_some() {
            self.finish_pick();
        }
        self.picking_cell = Some(cell);
        self.pick_started = Some(Instant::now());
        pick::set_active(true);

        // Hide content and chrome decoration before the main window is hidden.
        let scene = self.scene.clone();
        self.apply_scene(&scene);
        window::minimize(self.window.hwnd);
        match overlay::create_pick_tip(self.scale) {
            Ok(tip) => self.pick_tip = Some(tip),
            Err(error) => warn!(%error, "could not show the picking tip"),
        }
    }

    fn cancel_pick(&mut self) {
        if self.picking_cell.is_some() {
            self.finish_pick();
        }
    }

    fn finish_pick(&mut self) {
        pick::set_active(false);
        self.pick_tip.take();
        self.picking_cell = None;
        self.pick_started = None;
        window::restore(self.window.hwnd);
        self.decor.hide();
        self.window.window.request_redraw();
    }

    fn shutdown(&mut self, app: &mut App) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        self.finish_pick();
        self.programs.reset_all();
        self.views.clear();
        self.decor.destroy();
        hotkeys::uninstall();
        pick::uninstall();
        self.power.release();
        app.persist_now();
    }
}

fn scene_base_signature(scene: &Scene) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    let _ = write!(
        s,
        "rows{}cols{}zoom{:?}tb{}fs{}preset{}w{:.0}h{:.0}s{:.2}",
        scene.rows,
        scene.cols,
        scene.zoom,
        scene.toolbar_visible,
        scene.fullscreen,
        scene.preset_name,
        scene.area.width,
        scene.area.height,
        scene.scale
    );
    for c in &scene.cells {
        let _ = write!(
            s,
            "|i{}k{}t{}n{}cap{}st{}v{}",
            c.index,
            c.kind.as_str(),
            c.target,
            c.title,
            c.caption.as_deref().unwrap_or(""),
            c.status.as_deref().unwrap_or(""),
            c.visible
        );
        let o = c.geometry.outer;
        let _ = write!(s, "@{:.0},{:.0},{:.0},{:.0}", o.x, o.y, o.width, o.height);
        if let Some(cap) = c.geometry.caption {
            let _ = write!(
                s,
                "c{:.0},{:.0},{:.0},{:.0}",
                cap.x, cap.y, cap.width, cap.height
            );
        }
    }
    s
}

fn scene_decor_signature(scene: &Scene) -> String {
    format!(
        "hover:{:?}|zoom:{:?}|input:{}|overlay:{}|toast:{:?}|fs:{}|tb:{}|w{:.0}h{:.0}|s{:.2}",
        scene.hover,
        scene.zoom,
        scene.input_mode,
        scene.overlay_active,
        scene.toast.as_deref(),
        scene.fullscreen,
        scene.toolbar_visible,
        scene.area.width,
        scene.area.height,
        scene.scale
    )
}

fn map_button(button: TaoMouseButton) -> Option<MouseButton> {
    match button {
        TaoMouseButton::Left => Some(MouseButton::Left),
        TaoMouseButton::Right => Some(MouseButton::Right),
        _ => None,
    }
}
