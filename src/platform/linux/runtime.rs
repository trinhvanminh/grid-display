//! Linux application runtime: Tao event loop, GTK input handling, WebKitGTK
//! content, X11 embedding/picking, Niri IPC and a session inhibitor.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use gtk::glib;
use gtk::prelude::*;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::unix::EventLoopWindowTargetExtUnix;
use tracing::{info, warn};

use crate::core::cell::CellKind;
use crate::core::config::{self, state_path, webview_data_dir};
use crate::core::events::{AppEvent, Effect, Key, MenuRequest, MouseButton, PromptRequest, Scene};
use crate::core::layout::Rect;
use crate::core::persistence::Persistence;
use crate::core::App;
use crate::ui::{menu, prompt};

use super::niri;
use super::pick::PickControl;
use super::power::PowerInhibitor;
use super::webviews::WebViews;
use super::window::{self, LinuxWindow, ViewState};
use super::x11::X11;

const COMPOSITOR_STATUS: &str = "Compositor-managed window on Wayland. Click to focus.";
const NO_WINDOW_STATUS: &str = "No embeddable window was found for this program.";

pub fn run() -> Result<()> {
    init_tracing();

    let persistence = Persistence::new(state_path());
    let loaded = persistence.load();
    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = window::create(&event_loop)?;

    let is_wayland = event_loop.is_wayland();
    let is_x11 = event_loop.is_x11();
    let capabilities = window::detect_capabilities(is_wayland, is_x11);
    info!(
        backend = ?capabilities.backend,
        embed = capabilities.can_embed_external_windows,
        pick = capabilities.can_pick_external_windows,
        "display capabilities"
    );

    let mut app = App::new(
        loaded.state,
        loaded.warnings,
        persistence,
        capabilities.clone(),
    );

    let mut runtime = LinuxRuntime::new(window, proxy.clone(), capabilities)?;
    runtime.install_input();

    // Measure after `LinuxRuntime::new` applied fullscreen; pre-fullscreen
    // dimensions would leave the first scene too small.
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
                    runtime.tick();
                    let effects = app.handle(AppEvent::Tick);
                    runtime.apply(&mut app, effects);
                }
            }
            Event::WindowEvent {
                event, window_id, ..
            } if window_id == runtime.window.window.id() => match event {
                WindowEvent::CloseRequested => {
                    let effects = app.handle(AppEvent::Quit);
                    runtime.apply(&mut app, effects);
                    std::process::exit(0);
                }
                WindowEvent::Resized(size) => {
                    let scale = runtime.window.window.scale_factor();
                    runtime.update_scale(scale);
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
                    runtime.update_scale(scale);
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
                WindowEvent::Destroyed => {
                    let effects = app.handle(AppEvent::Quit);
                    runtime.apply(&mut app, effects);
                    std::process::exit(0);
                }
                _ => {}
            },
            Event::UserEvent(event) => {
                tracing::debug!(?event, "user event");
                match &event {
                    AppEvent::WindowPicked { .. } | AppEvent::WindowPickCancelled => {
                        runtime.finish_pick();
                    }
                    AppEvent::WebNavigated { cell, url } => {
                        runtime.views.note_navigation(*cell, url);
                    }
                    _ => {}
                }
                let effects = app.handle(event);
                runtime.apply(&mut app, effects);
            }
            Event::LoopDestroyed => {
                runtime.shutdown();
                app.persist_now();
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

struct ProgramInstance {
    target: String,
    child: Option<Child>,
    /// True for windows that existed before Grid Display attached to them.
    adopted: bool,
    xid: Option<u64>,
    embedded: bool,
    found: Arc<Mutex<Option<u64>>>,
    search_done: Arc<AtomicBool>,
    searched: bool,
    failed: bool,
    closed: bool,
}

struct PendingPick {
    cell: usize,
    xid: Option<u64>,
}

pub struct LinuxRuntime {
    window: LinuxWindow,
    views: WebViews,
    proxy: EventLoopProxy<AppEvent>,
    view_state: Rc<RefCell<ViewState>>,
    x11: Option<X11>,
    programs: HashMap<usize, ProgramInstance>,
    status_sent: HashMap<usize, Option<String>>,
    pending_pick: Arc<Mutex<Option<PendingPick>>>,
    pick_control: PickControl,
    picking_cell: Option<usize>,
    power: PowerInhibitor,
    scale: f64,
    fullscreen: bool,
    embed_supported: bool,
}

impl LinuxRuntime {
    fn new(
        window: LinuxWindow,
        proxy: EventLoopProxy<AppEvent>,
        capabilities: config::PlatformCapabilities,
    ) -> Result<Self> {
        let views = WebViews::new(&webview_data_dir())?;
        // Default to fullscreen (user request); F11 toggles.
        window.gtk_window.fullscreen();
        let scale = window.window.scale_factor();
        let size = window.window.inner_size();
        let view_state = Rc::new(RefCell::new(ViewState {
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
            picking: false,
        }));
        window::connect_painter(&window, view_state.clone());

        Ok(Self {
            window,
            views,
            proxy,
            view_state,
            x11: None,
            programs: HashMap::new(),
            status_sent: HashMap::new(),
            pending_pick: Arc::new(Mutex::new(None)),
            pick_control: PickControl::default(),
            picking_cell: None,
            power: PowerInhibitor::acquire(),
            scale,
            fullscreen: true,
            embed_supported: capabilities.can_embed_external_windows,
        })
    }

    fn update_scale(&mut self, scale: f64) {
        self.scale = scale;
        self.view_state.borrow_mut().scene.scale = scale;
    }

    fn apply(&mut self, app: &mut App, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Scene(scene) => self.apply_scene(scene),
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
                    self.view_state.borrow_mut().scene.toast = Some(text);
                    window::queue_draw(&self.window);
                }
                Effect::OpenFilePicker { cell } => {
                    // Use GTK's in-process chooser rather than rfd's portal
                    // dialog: the portal round-trip can block forever on
                    // compositors with an incomplete file-chooser backend.
                    let dialog = gtk::FileChooserDialog::with_buttons(
                        Some("Select program"),
                        Some(&self.window.gtk_window),
                        gtk::FileChooserAction::Open,
                        &[
                            ("Cancel", gtk::ResponseType::Cancel),
                            ("Open", gtk::ResponseType::Accept),
                        ],
                    );
                    let filter = gtk::FileFilter::new();
                    filter.set_name(Some("All files"));
                    filter.add_pattern("*");
                    gtk::prelude::FileChooserExt::add_filter(&dialog, filter);
                    dialog.set_modal(true);
                    dialog.show_all();
                    dialog.present();
                    let response = dialog.run();
                    let picked = if response == gtk::ResponseType::Accept {
                        dialog.filename()
                    } else {
                        None
                    };
                    dialog.close();
                    if let Some(path) = picked {
                        let title = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let _ = self
                            .proxy
                            .send_event(AppEvent::ProgramSelected { path, title });
                    } else {
                        let _ = cell;
                        let _ = self.proxy.send_event(AppEvent::OverlayCancelled);
                    }
                }
                Effect::StartWindowPick { cell } => self.start_pick(cell),
                Effect::CancelWindowPick => self.cancel_pick(),
                Effect::FocusContent { cell, input } => {
                    self.views.focus_cell(cell, input);
                }
                Effect::FocusMain => {
                    self.window.gtk_window.set_focus(None::<&gtk::Widget>);
                }
                Effect::ResetContent => self.reset_content(),
                Effect::ResetCell { cell } => self.reset_cell(cell),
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
                    self.fullscreen = !self.fullscreen;
                    if self.fullscreen {
                        self.window.gtk_window.fullscreen();
                    } else {
                        self.window.gtk_window.unfullscreen();
                    }
                }
                Effect::MinimizeWindow => {
                    self.window.gtk_window.iconify();
                }
                Effect::HideWindow => {
                    // Safe/reversible hide behavior, matching Windows.
                    self.window.gtk_window.iconify();
                }
                Effect::Quit => {
                    self.shutdown();
                    app.persist_now();
                    std::process::exit(0);
                }
            }
        }
    }

    fn apply_scene(&mut self, scene: Scene) {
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
        {
            let mut state = self.view_state.borrow_mut();
            state.scene = scene.clone();
        }
        window::set_size(&self.window, scene.area.width, scene.area.height);
        window::set_capture_active(&self.window, !scene.input_mode && !scene.overlay_active);

        if let Err(error) = self.views.reconcile(
            &scene,
            &self.window.content_layer,
            &self.proxy,
            self.picking_cell.is_some(),
        ) {
            warn!(%error, "could not reconcile web views");
            let _ = self
                .proxy
                .send_event(AppEvent::Notify(format!("Failed: {error}")));
        }

        self.reconcile_programs(&scene);
        window::queue_draw(&self.window);
    }

    fn show_menu(&mut self, request: &MenuRequest) -> Result<()> {
        let (area, document) = {
            let state = self.view_state.borrow();
            (state.scene.area, menu::build_html(request))
        };
        self.views
            .show_overlay(&self.window.overlay_layer, area, &document, &self.proxy)?;
        self.window
            .overlay
            .set_overlay_pass_through(&self.window.overlay_layer, false);
        window::set_capture_active(&self.window, false);
        self.views.focus_overlay();
        self.view_state.borrow_mut().scene.overlay_active = true;
        Ok(())
    }

    fn show_prompt(&mut self, request: &PromptRequest) -> Result<()> {
        let (area, document) = {
            let state = self.view_state.borrow();
            (state.scene.area, prompt::build_html(request))
        };
        self.views
            .show_overlay(&self.window.overlay_layer, area, &document, &self.proxy)?;
        self.window
            .overlay
            .set_overlay_pass_through(&self.window.overlay_layer, false);
        window::set_capture_active(&self.window, false);
        self.views.focus_overlay();
        self.view_state.borrow_mut().scene.overlay_active = true;
        Ok(())
    }

    fn close_overlay(&mut self) {
        tracing::debug!("closing overlay");
        self.views.close_overlay();
        self.window
            .overlay
            .set_overlay_pass_through(&self.window.overlay_layer, true);
        self.window.gtk_window.set_focus(None::<&gtk::Widget>);
        let input_mode = {
            let mut state = self.view_state.borrow_mut();
            state.scene.overlay_active = false;
            state.scene.input_mode
        };
        window::set_capture_active(&self.window, !input_mode);
        window::queue_draw(&self.window);
    }

    fn reconcile_programs(&mut self, scene: &Scene) {
        let desired: Vec<(usize, String, Rect, bool)> = scene
            .cells
            .iter()
            .filter(|cell| cell.kind == CellKind::Program && !cell.target.trim().is_empty())
            .map(|cell| {
                (
                    cell.index,
                    cell.target.clone(),
                    cell.geometry.content,
                    cell.visible,
                )
            })
            .collect();

        let stale: Vec<usize> = self
            .programs
            .keys()
            .copied()
            .filter(|cell| !desired.iter().any(|(index, ..)| index == cell))
            .collect();
        for cell in stale {
            self.reset_cell(cell);
        }

        let mut status_updates: Vec<(usize, Option<String>)> = Vec::new();

        for (cell, target, bounds, visible) in desired {
            let target_changed = self
                .programs
                .get(&cell)
                .map(|instance| instance.target != target)
                .unwrap_or(false);
            if target_changed {
                self.reset_cell(cell);
            }
            if !self.programs.contains_key(&cell) {
                self.create_instance(cell, &target);
            }

            let Some(instance) = self.programs.get(&cell) else {
                continue;
            };
            if instance.closed || instance.failed {
                continue;
            }

            // Adoption search for launched programs completes asynchronously.
            if instance.xid.is_none() && instance.searched {
                if let Some(found) = instance.found.lock().ok().and_then(|slot| *slot) {
                    if let Some(instance) = self.programs.get_mut(&cell) {
                        instance.xid = Some(found);
                    }
                }
            }

            let (xid, adopted, searched, search_done) = match self.programs.get(&cell) {
                Some(instance) => (
                    instance.xid,
                    instance.adopted,
                    instance.searched,
                    instance.search_done.load(Ordering::SeqCst),
                ),
                None => continue,
            };

            let Some(xid) = xid else {
                if adopted {
                    status_updates.push((cell, Some(COMPOSITOR_STATUS.to_string())));
                } else if searched && search_done {
                    if let Some(instance) = self.programs.get_mut(&cell) {
                        instance.failed = true;
                    }
                    status_updates.push((cell, Some(NO_WINDOW_STATUS.to_string())));
                }
                continue;
            };

            if !self.embed_supported {
                if adopted {
                    status_updates.push((cell, Some(COMPOSITOR_STATUS.to_string())));
                }
                continue;
            }

            ensure_x11(&mut self.x11, &self.window, true);
            let scaled = Rect::new(
                bounds.x * self.scale,
                bounds.y * self.scale,
                bounds.width * self.scale,
                bounds.height * self.scale,
            );
            let Some(x11) = self.x11.as_mut() else {
                status_updates.push((
                    cell,
                    Some("Failed: X11 embedding is unavailable.".to_string()),
                ));
                continue;
            };

            let embedded = self
                .programs
                .get(&cell)
                .map(|instance| instance.embedded)
                .unwrap_or(false);
            if !embedded {
                match x11.embed(cell, xid, scaled) {
                    Ok(()) => {
                        if let Some(instance) = self.programs.get_mut(&cell) {
                            instance.embedded = true;
                        }
                        status_updates.push((cell, None));
                    }
                    Err(error) => {
                        warn!(%error, cell, "could not embed window");
                        if let Some(instance) = self.programs.get_mut(&cell) {
                            instance.failed = true;
                        }
                        status_updates.push((cell, Some(format!("Failed: {error}"))));
                    }
                }
            } else {
                x11.set_bounds(cell, scaled);
                x11.set_visible(cell, visible);
            }
        }

        for (cell, status) in status_updates {
            self.set_status(cell, status);
        }
    }

    fn create_instance(&mut self, cell: usize, target: &str) {
        let pending = self
            .pending_pick
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .filter(|pending| pending.cell == cell);

        if let Some(pending) = pending {
            self.programs.insert(
                cell,
                ProgramInstance {
                    target: target.to_string(),
                    child: None,
                    adopted: true,
                    xid: pending.xid,
                    embedded: false,
                    found: Arc::new(Mutex::new(None)),
                    search_done: Arc::new(AtomicBool::new(true)),
                    searched: false,
                    failed: false,
                    closed: false,
                },
            );
            return;
        }

        if target.starts_with("niri:") {
            self.programs.insert(
                cell,
                ProgramInstance {
                    target: target.to_string(),
                    child: None,
                    adopted: true,
                    xid: None,
                    embedded: false,
                    found: Arc::new(Mutex::new(None)),
                    search_done: Arc::new(AtomicBool::new(true)),
                    searched: false,
                    failed: false,
                    closed: false,
                },
            );
            self.set_status(cell, Some(COMPOSITOR_STATUS.to_string()));
            return;
        }

        self.launch_program(cell, target);
    }

    fn launch_program(&mut self, cell: usize, target: &str) {
        let path = PathBuf::from(target);
        let (mut command, stem) = if path.is_file() {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            (Command::new(&path), stem)
        } else if !target.contains('/') && !target.contains('\\') && !target.trim().is_empty() {
            // A picked window may only have provided an application/class name.
            (Command::new(target), target.to_string())
        } else {
            self.set_status(cell, Some(format!("Failed: program not found: {target}")));
            return;
        };

        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match command.spawn() {
            Ok(child) => {
                let pid = child.id();
                let found = Arc::new(Mutex::new(None));
                let search_done = Arc::new(AtomicBool::new(!self.embed_supported));
                if self.embed_supported {
                    let slot = found.clone();
                    let done = search_done.clone();
                    std::thread::spawn(move || {
                        if let Ok(mut x11) = X11::open(0) {
                            for _ in 0..80 {
                                if let Some(xid) = x11.owner_window_for_pid_or_class(pid, &stem) {
                                    if let Ok(mut slot) = slot.lock() {
                                        *slot = Some(xid);
                                    }
                                    done.store(true, Ordering::SeqCst);
                                    return;
                                }
                                std::thread::sleep(Duration::from_millis(100));
                            }
                        }
                        done.store(true, Ordering::SeqCst);
                    });
                }
                self.programs.insert(
                    cell,
                    ProgramInstance {
                        target: target.to_string(),
                        child: Some(child),
                        adopted: false,
                        xid: None,
                        embedded: false,
                        found,
                        search_done,
                        searched: self.embed_supported,
                        failed: false,
                        closed: false,
                    },
                );
                if self.embed_supported {
                    self.set_status(cell, Some("Starting program...".to_string()));
                } else {
                    self.set_status(
                        cell,
                        Some(
                            "Launched; the compositor manages this window on Wayland.".to_string(),
                        ),
                    );
                }
            }
            Err(error) => {
                self.set_status(
                    cell,
                    Some(format!("Failed: could not start program ({error})")),
                );
            }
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

    fn reset_cell(&mut self, cell: usize) {
        if let Some(instance) = self.programs.remove(&cell) {
            if instance.adopted {
                if instance.xid.is_some() {
                    if let Some(x11) = self.x11.as_mut() {
                        x11.unembed(cell, true);
                    }
                }
            } else {
                if instance.embedded {
                    if let Some(x11) = self.x11.as_mut() {
                        x11.unembed(cell, false);
                    }
                }
                if let Some(mut child) = instance.child {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
        self.status_sent.remove(&cell);
    }

    fn reset_content(&mut self) {
        self.pick_control.cancel();
        self.picking_cell = None;
        self.view_state.borrow_mut().picking = false;

        let cells: Vec<usize> = self.programs.keys().copied().collect();
        for cell in cells {
            self.reset_cell(cell);
        }
        self.views.clear();
        self.close_overlay();
        self.status_sent.clear();
    }

    fn start_pick(&mut self, cell: usize) {
        self.picking_cell = Some(cell);
        {
            let mut state = self.view_state.borrow_mut();
            state.picking = true;
        }
        self.pick_control.reset();
        window::queue_draw(&self.window);

        // Hide content web views so the top-centre tip is visible.
        let scene = self.view_state.borrow().scene.clone();
        if let Err(error) =
            self.views
                .reconcile(&scene, &self.window.content_layer, &self.proxy, true)
        {
            warn!(%error, "could not hide content for picking");
        }

        let control = self.pick_control.clone();
        let proxy = self.proxy.clone();
        let pending = self.pending_pick.clone();
        let can_embed = self.embed_supported;
        std::thread::spawn(move || {
            let result = if can_embed {
                super::x11::pick_window(&control).map(|result| PickOutcome {
                    target: result
                        .window
                        .exe
                        .clone()
                        .filter(|path| !path.is_empty())
                        .unwrap_or_else(|| {
                            if result.window.class.is_empty() {
                                result.window.title.clone()
                            } else {
                                result.window.class.clone()
                            }
                        }),
                    title: display_title(&result.window.title, &result.window.class),
                    xid: Some(result.window.xid),
                })
            } else {
                niri::pick(&control).map(|picked| PickOutcome {
                    target: picked.target,
                    title: picked.title,
                    xid: None,
                })
            };

            match result {
                Ok(outcome) => {
                    if let Ok(mut slot) = pending.lock() {
                        *slot = Some(PendingPick {
                            cell,
                            xid: outcome.xid,
                        });
                    }
                    let _ = proxy.send_event(AppEvent::WindowPicked {
                        target: outcome.target,
                        title: outcome.title,
                    });
                }
                Err(error) => {
                    let text = error.to_string();
                    let cancelled = text.contains("cancel");
                    if !cancelled {
                        let message = if text == "own-window" {
                            "That window belongs to Grid Display.".to_string()
                        } else {
                            format!("Failed: {text}")
                        };
                        let _ = proxy.send_event(AppEvent::Notify(message));
                    }
                    let _ = proxy.send_event(AppEvent::WindowPickCancelled);
                }
            }
        });
    }

    fn finish_pick(&mut self) {
        self.pick_control.reset();
        self.picking_cell = None;
        self.view_state.borrow_mut().picking = false;
        window::queue_draw(&self.window);
    }

    fn cancel_pick(&mut self) {
        self.pick_control.cancel();
        self.finish_pick();
        let scene = self.view_state.borrow().scene.clone();
        if let Err(error) =
            self.views
                .reconcile(&scene, &self.window.content_layer, &self.proxy, false)
        {
            warn!(%error, "could not restore content after picking");
        }
    }

    fn tick(&mut self) {
        let scene = self.view_state.borrow().scene.clone();
        self.reconcile_programs(&scene);
        self.views.tick_keep_alive();

        let mut closed = Vec::new();
        for (cell, instance) in self.programs.iter_mut() {
            if instance.closed || instance.failed {
                continue;
            }
            let Some(xid) = instance.xid else {
                continue;
            };
            if !self.embed_supported {
                continue;
            }
            let exists = self
                .x11
                .as_mut()
                .map(|x11| x11.window_exists(xid))
                .unwrap_or(true);
            if !exists {
                instance.closed = true;
                if instance.embedded {
                    if let Some(x11) = self.x11.as_mut() {
                        x11.unembed(*cell, false);
                    }
                    instance.embedded = false;
                }
                closed.push(*cell);
            }
        }
        for cell in closed {
            self.set_status(cell, Some("Window closed.".to_string()));
        }
    }

    fn shutdown(&mut self) {
        self.reset_content();
        // Remaining embedded windows (if any) are restored by X11's Drop.
        drop(self.x11.take());
        self.power.release();
    }

    fn install_input(&self) {
        let proxy = self.proxy.clone();
        let view_state = self.view_state.clone();
        let pick_control = self.pick_control.clone();

        // Keyboard handling stays on the toplevel so it also sees keys that
        // bubble up from a focused content web view.
        let proxy_key = proxy.clone();
        let state_key = view_state.clone();
        let control_key = pick_control.clone();
        self.window
            .gtk_window
            .connect_key_press_event(move |_, event| {
                let state = state_key.borrow();
                if state.scene.overlay_active {
                    return glib::Propagation::Proceed;
                }
                let keyval = event.keyval();
                let raw = *keyval;
                if state.picking {
                    if keyval == gtk::gdk::keys::constants::Escape {
                        control_key.cancel();
                        drop(state);
                        let _ = proxy_key.send_event(AppEvent::WindowPickCancelled);
                        return glib::Propagation::Stop;
                    }
                    return glib::Propagation::Proceed;
                }
                let ctrl = event.state().contains(gtk::gdk::ModifierType::CONTROL_MASK);
                if keyval == gtk::gdk::keys::constants::F1 {
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Key {
                        key: Key::F1,
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                    return glib::Propagation::Stop;
                }
                if keyval == gtk::gdk::keys::constants::F2 {
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Key {
                        key: Key::F2,
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                    return glib::Propagation::Stop;
                }
                if keyval == gtk::gdk::keys::constants::F11 {
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Key {
                        key: Key::F11,
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                    return glib::Propagation::Stop;
                }
                if keyval == gtk::gdk::keys::constants::Escape {
                    if state.scene.input_mode {
                        return glib::Propagation::Proceed;
                    }
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Key {
                        key: Key::Escape,
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                    return glib::Propagation::Stop;
                }
                if !state.scene.input_mode && ctrl && (0x31..=0x39).contains(&raw) {
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Key {
                        key: Key::Digit(raw - 0x30),
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                    return glib::Propagation::Stop;
                }
                if ctrl && matches!(raw, 0x2b | 0x3d | 0xffab) {
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Key {
                        key: Key::ZoomIn,
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                    return glib::Propagation::Stop;
                }
                if ctrl && matches!(raw, 0x2d | 0xffad) {
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Key {
                        key: Key::ZoomOut,
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                    return glib::Propagation::Stop;
                }
                if ctrl && raw == 0x30 {
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Key {
                        key: Key::ZoomReset,
                        ctrl,
                        alt: false,
                        repeat: false,
                    });
                    return glib::Propagation::Stop;
                }
                if !state.scene.input_mode && ctrl && (raw == 0x51 || raw == 0x71) {
                    drop(state);
                    let _ = proxy_key.send_event(AppEvent::Quit);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });

        // Pointer events are captured in view mode; input mode lets them fall
        // through to the content web views.
        let proxy_button = proxy.clone();
        let state_button = view_state.clone();
        let last_click = Rc::new(std::cell::Cell::new(0u32));
        self.window
            .capture
            .connect_button_press_event(move |_, event| {
                let state = state_button.borrow();
                if state.scene.overlay_active || state.picking || state.scene.input_mode {
                    return glib::Propagation::Proceed;
                }
                let button = event.button();
                let (x, y) = event.position();

                if button == 1 && state.scene.zoom.is_none() {
                    let niri_target = state
                        .scene
                        .cells
                        .iter()
                        .find(|cell| cell.geometry.outer.contains(x, y))
                        .filter(|cell| {
                            cell.kind == CellKind::Program && cell.target.starts_with("niri:")
                        })
                        .map(|cell| cell.target.clone());
                    if let Some(target) = niri_target {
                        drop(state);
                        let proxy = proxy_button.clone();
                        std::thread::spawn(move || {
                            let message = match niri::focus_target(&target) {
                                Ok(title) if !title.is_empty() => {
                                    format!("Focused: {title}")
                                }
                                Ok(_) => "Focused external window".to_string(),
                                Err(error) => format!("Failed: {error}"),
                            };
                            let _ = proxy.send_event(AppEvent::Notify(message));
                        });
                        return glib::Propagation::Stop;
                    }
                }

                tracing::debug!(button, x, y, "pointer press on capture");
                let mouse = match button {
                    1 => MouseButton::Left,
                    3 => MouseButton::Right,
                    _ => return glib::Propagation::Proceed,
                };
                let time = event.time();
                if mouse == MouseButton::Left
                    && last_click.get() != 0
                    && time.wrapping_sub(last_click.get()) < 250
                {
                    return glib::Propagation::Stop;
                }
                last_click.set(time);
                drop(state);
                let _ = proxy_button.send_event(AppEvent::PointerPressed {
                    x,
                    y,
                    button: mouse,
                });
                glib::Propagation::Stop
            });

        let proxy_motion = proxy.clone();
        let state_motion = view_state.clone();
        self.window
            .capture
            .connect_motion_notify_event(move |_, event| {
                let state = state_motion.borrow();
                if state.scene.overlay_active || state.picking || state.scene.input_mode {
                    return glib::Propagation::Proceed;
                }
                let (x, y) = event.position();
                drop(state);
                let _ = proxy_motion.send_event(AppEvent::PointerMoved { x, y });
                glib::Propagation::Stop
            });

        let proxy_leave = proxy.clone();
        let state_leave = view_state.clone();
        self.window.capture.connect_leave_notify_event(move |_, _| {
            let state = state_leave.borrow();
            if state.scene.overlay_active || state.picking || state.scene.input_mode {
                return glib::Propagation::Proceed;
            }
            drop(state);
            let _ = proxy_leave.send_event(AppEvent::PointerLeft);
            glib::Propagation::Stop
        });

        let state_scroll = view_state.clone();
        self.window.capture.connect_scroll_event(move |_, _| {
            let state = state_scroll.borrow();
            if state.scene.overlay_active || state.picking || state.scene.input_mode {
                return glib::Propagation::Proceed;
            }
            glib::Propagation::Stop
        });
    }
}

fn ensure_x11(slot: &mut Option<X11>, window: &LinuxWindow, supported: bool) {
    if slot.is_some() || !supported {
        return;
    }
    let xid = window
        .gtk_window
        .window()
        .and_then(|gdk_window| gdk_window.downcast::<gdkx11::X11Window>().ok())
        .map(|x11_window| x11_window.xid());
    if let Some(xid) = xid {
        match X11::open(xid) {
            Ok(x11) => *slot = Some(x11),
            Err(error) => warn!(%error, "could not open X11 connection"),
        }
    }
}

struct PickOutcome {
    target: String,
    title: String,
    xid: Option<u64>,
}

fn display_title(title: &str, class: &str) -> String {
    if !title.trim().is_empty() {
        title.to_string()
    } else if !class.is_empty() {
        class.to_string()
    } else {
        "External window".to_string()
    }
}
