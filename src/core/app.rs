//! Shared application controller: input modes, zoom, layout switching, menus,
//! prompts and persistence. Platform runtimes only render and perform native
//! operations requested through `Effect`s.

use tracing::{error, info, warn};

use crate::core::cell::{normalize_url, Cell, CellKind};
use crate::core::config::{
    self, PlatformCapabilities, COLOR_EMPTY_TEXT, EMPTY_CELL_HINT, INPUT_MODE_HINT, TOOLBAR_HEIGHT,
    VIEW_MODE_HINT, ZOOM_HINT,
};
use crate::core::events::{
    AppEvent, CellView, Effect, Key, MenuCommand, MenuItem, MenuRequest, MouseButton, OverlayKind,
    PromptInitial, PromptKind, PromptRequest, RuntimeState, Scene, ToolbarAction, ZoomAction,
};
use crate::core::layout::{clamp_grid, compute_grid, compute_zoom, hit_test, Rect};
use crate::core::persistence::Persistence;
use crate::core::state::{AppState, LayoutSet};

pub struct App {
    pub state: AppState,
    pub runtime: RuntimeState,
    persistence: Persistence,
    pub capabilities: PlatformCapabilities,
    startup_warnings: Vec<String>,
    /// Cell that owns the currently open menu/prompt/file picker.
    overlay_cell: Option<usize>,
}

impl App {
    pub fn new(
        state: AppState,
        startup_warnings: Vec<String>,
        persistence: Persistence,
        capabilities: PlatformCapabilities,
    ) -> Self {
        let mut app = Self {
            state,
            runtime: RuntimeState::default(),
            persistence,
            capabilities,
            startup_warnings,
            overlay_cell: None,
        };
        // Requested default: start fullscreen.
        app.runtime.fullscreen = true;
        let report = app.state.normalize();
        for warning in &report.warnings {
            warn!("{warning}");
        }
        app.startup_warnings.extend(report.warnings);
        app
    }

    pub fn startup_effects(&mut self) -> Vec<Effect> {
        let scene = self.scene();
        let mut effects = vec![Effect::Scene(scene)];
        if let Some(warning) = self.startup_warnings.first() {
            for extra in self.startup_warnings.iter().skip(1) {
                warn!("{extra}");
            }
            effects.push(Effect::Toast(warning.clone()));
        } else {
            effects.push(Effect::Toast(EMPTY_CELL_HINT.to_string()));
        }
        effects
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.runtime.toast = Some((text.into(), std::time::Instant::now()));
    }

    pub fn toggle_toolbar(&mut self) -> Vec<Effect> {
        self.state.toolbar_visible = !self.state.toolbar_visible;
        let msg = if self.state.toolbar_visible {
            "Toolbar shown"
        } else {
            "Toolbar hidden"
        };
        self.save_and_warn();
        self.toast(msg);
        vec![Effect::Scene(self.scene())]
    }

    pub fn handle(&mut self, event: AppEvent) -> Vec<Effect> {
        match event {
            AppEvent::Resized {
                width,
                height,
                scale,
            } => {
                self.runtime.width = width.max(1.0);
                self.runtime.height = height.max(1.0);
                if (self.runtime.scale - scale).abs() > f64::EPSILON {
                    self.runtime.scale = scale.max(0.1);
                    self.runtime.hover = None;
                }
                vec![Effect::Scene(self.scene())]
            }
            AppEvent::PointerMoved { x, y } => self.on_pointer_moved(x, y),
            AppEvent::PointerLeft => {
                if self.runtime.hover.take().is_some() {
                    vec![Effect::Scene(self.scene())]
                } else {
                    Vec::new()
                }
            }
            AppEvent::PointerPressed { x, y, button } => self.on_pointer_pressed(x, y, button),
            AppEvent::Key {
                key,
                ctrl,
                alt,
                repeat,
            } => self.on_key(key, ctrl, alt, repeat),
            AppEvent::MenuCommand(command) => self.on_menu_command(command),
            AppEvent::PromptResult { accepted, values } => self.on_prompt_result(accepted, values),
            AppEvent::OverlayCancelled => {
                self.overlay_cell = None;
                if self.runtime.overlay.take().is_some() {
                    vec![Effect::CloseOverlay, Effect::Scene(self.scene())]
                } else {
                    Vec::new()
                }
            }
            AppEvent::ProgramSelected { path, title } => self.on_program_selected(path, title),
            AppEvent::WindowPicked { target, title } => {
                let Some(cell) = self.runtime.picking.take() else {
                    return Vec::new();
                };
                self.overlay_cell = None;
                if let Some(cell_state) = self.state.cell_mut(cell) {
                    *cell_state = Cell::program(target);
                    cell_state.title = title;
                }
                self.runtime.status.remove(&cell);
                self.runtime.overlay = None;
                self.save_and_warn();
                self.toast("External window attached");
                vec![Effect::CloseOverlay, Effect::Scene(self.scene())]
            }
            AppEvent::WindowPickCancelled => {
                self.runtime.picking = None;
                vec![Effect::Scene(self.scene())]
            }
            AppEvent::Notify(text) => {
                self.toast(text);
                vec![Effect::Scene(self.scene())]
            }
            AppEvent::ProgramStatus { cell, status } => {
                if self.state.cell(cell).is_some() {
                    match status {
                        Some(text) => {
                            self.runtime.status.insert(cell, text);
                        }
                        None => {
                            self.runtime.status.remove(&cell);
                        }
                    }
                }
                vec![Effect::Scene(self.scene())]
            }
            AppEvent::WebNavigated { cell, url } => self.on_web_navigated(cell, url),
            AppEvent::FocusLost => {
                self.runtime.hover = None;
                if self.runtime.overlay.is_some() {
                    // Overlay webviews keep their own focus; do not close here.
                    return Vec::new();
                }
                vec![Effect::Scene(self.scene())]
            }
            AppEvent::Tick => {
                let had_toast = self.runtime.toast.is_some();
                let active = self.runtime.toast_active().is_some();
                if had_toast && !active {
                    self.runtime.toast = None;
                    return vec![Effect::Scene(self.scene())];
                }
                Vec::new()
            }
            AppEvent::Quit => {
                self.persist_now();
                vec![Effect::ResetContent, Effect::Quit]
            }
        }
    }

    fn on_pointer_moved(&mut self, x: f64, y: f64) -> Vec<Effect> {
        if self.runtime.zoom.is_some()
            || self.runtime.overlay.is_some()
            || self.runtime.picking.is_some()
            || self.runtime.input_mode
        {
            if self.runtime.hover.take().is_some() {
                return vec![Effect::Scene(self.scene())];
            }
            return Vec::new();
        }
        let hover = self.cell_at(x, y);
        if hover != self.runtime.hover {
            self.runtime.hover = hover;
            return vec![Effect::Scene(self.scene())];
        }
        Vec::new()
    }

    fn on_pointer_pressed(&mut self, x: f64, y: f64, button: MouseButton) -> Vec<Effect> {
        if self.runtime.overlay.is_some() || self.runtime.picking.is_some() {
            return Vec::new();
        }
        if button == MouseButton::Left {
            if let Some(action) = self.toolbar_action_at(x, y) {
                return match action {
                    ToolbarAction::Minimize => vec![Effect::MinimizeWindow],
                    ToolbarAction::Hide => {
                        // "Hide" = minimize to taskbar (safe, reversible) for now.
                        vec![Effect::HideWindow]
                    }
                    ToolbarAction::Close => {
                        self.persist_now();
                        vec![Effect::ResetContent, Effect::Quit]
                    }
                    ToolbarAction::PresetName => return self.open_preset_name_prompt(),
                    ToolbarAction::GridSize => return self.open_grid_prompt(),
                    ToolbarAction::ToggleFullscreen => {
                        self.runtime.fullscreen = !self.runtime.fullscreen;
                        return vec![Effect::ToggleFullscreen, Effect::Scene(self.scene())];
                    }
                    ToolbarAction::CellSettings => {
                        let cell = self.selected_or_first_cell();
                        return self.show_menu(cell, x.max(20.0), (TOOLBAR_HEIGHT + 8.0).max(y));
                    }
                };
            }
        }
        if self.runtime.input_mode {
            return Vec::new();
        }

        if let Some(zoomed) = self.runtime.zoom {
            if button == MouseButton::Right {
                self.runtime.zoom = None;
                self.runtime.input_mode = false;
                let effects = self.show_menu(zoomed, x, y);
                return std::iter::once(Effect::Scene(self.scene()))
                    .chain(effects)
                    .collect();
            }
            if button == MouseButton::Left {
                return self.exit_zoom();
            }
            return Vec::new();
        }

        let Some(cell) = self.cell_at(x, y) else {
            return Vec::new();
        };
        if button == MouseButton::Right {
            return self.show_menu(cell, x, y);
        }
        if button != MouseButton::Left {
            return Vec::new();
        }

        let empty = self
            .state
            .cell(cell)
            .map(|c| c.kind() == CellKind::Empty)
            .unwrap_or(true);
        if empty {
            self.toast(EMPTY_CELL_HINT);
            return vec![Effect::Scene(self.scene())];
        }

        self.runtime.zoom = Some(cell);
        self.runtime.input_mode = false;
        self.runtime.hover = None;
        self.runtime.overlay = None;
        self.toast(ZOOM_HINT);
        vec![
            Effect::CloseOverlay,
            Effect::FocusMain,
            Effect::Scene(self.scene()),
        ]
    }

    fn exit_zoom(&mut self) -> Vec<Effect> {
        if self.runtime.zoom.take().is_some() {
            self.runtime.input_mode = false;
            self.runtime.hover = None;
            self.toast(VIEW_MODE_HINT);
            vec![Effect::Scene(self.scene()), Effect::FocusMain]
        } else {
            Vec::new()
        }
    }

    fn on_key(&mut self, key: Key, ctrl: bool, alt: bool, repeat: bool) -> Vec<Effect> {
        if repeat && !matches!(key, Key::Digit(_)) {
            return Vec::new();
        }
        if alt {
            return Vec::new();
        }

        match key {
            Key::F1 => self.toggle_toolbar(),
            Key::F11 => {
                self.runtime.fullscreen = !self.runtime.fullscreen;
                vec![Effect::ToggleFullscreen, Effect::Scene(self.scene())]
            }
            Key::F2 => {
                if self.runtime.zoom.is_none() {
                    return Vec::new();
                }
                self.runtime.input_mode = !self.runtime.input_mode;
                if self.runtime.input_mode {
                    self.toast(INPUT_MODE_HINT);
                } else {
                    self.toast(VIEW_MODE_HINT);
                }
                if self.runtime.input_mode {
                    vec![
                        Effect::Scene(self.scene()),
                        Effect::FocusContent {
                            cell: self.runtime.zoom.unwrap_or(0),
                            input: true,
                        },
                    ]
                } else {
                    vec![Effect::Scene(self.scene()), Effect::FocusMain]
                }
            }
            Key::Escape => {
                if self.runtime.input_mode {
                    return Vec::new();
                }
                if self.runtime.zoom.is_some() {
                    return self.exit_zoom();
                }
                Vec::new()
            }
            Key::ZoomIn | Key::ZoomOut | Key::ZoomReset if ctrl => {
                let Some(cell) = self.runtime.zoom else {
                    return Vec::new();
                };
                if self.state.cell(cell).map(Cell::kind) != Some(CellKind::Web) {
                    return Vec::new();
                }
                let action = match key {
                    Key::ZoomIn => ZoomAction::In,
                    Key::ZoomOut => ZoomAction::Out,
                    Key::ZoomReset => ZoomAction::Reset,
                    _ => unreachable!(),
                };
                self.toast("Website zoom changed");
                vec![
                    Effect::ZoomWebView { cell, action },
                    Effect::Scene(self.scene()),
                ]
            }
            Key::Digit(n) if ctrl && !self.runtime.input_mode && (1..=9).contains(&n) => {
                self.switch_layout(n)
            }
            _ => Vec::new(),
        }
    }

    fn switch_layout(&mut self, number: u32) -> Vec<Effect> {
        info!("switching to layout {number}");
        self.runtime.clear_transient();
        self.overlay_cell = None;
        self.state.current = number.clamp(1, config::MAX_LAYOUTS);
        let layout = self.state.ensure_layout(self.state.current);
        if layout.cells.is_empty() {
            *layout = LayoutSet::default();
        }
        self.save_and_warn();
        self.toast(format!("Preset {}", self.state.current_name()));
        vec![
            Effect::CancelWindowPick,
            Effect::CloseOverlay,
            Effect::ResetContent,
            Effect::FocusMain,
            Effect::Scene(self.scene()),
        ]
    }

    fn show_menu(&mut self, cell: usize, x: f64, y: f64) -> Vec<Effect> {
        let empty = self
            .state
            .cell(cell)
            .map(|c| c.kind() == CellKind::Empty)
            .unwrap_or(true);
        let items = MenuCommand::ORDER
            .iter()
            .map(|command| {
                let enabled = match command {
                    MenuCommand::SetProgram => self.capabilities.can_embed_external_windows,
                    MenuCommand::PickWindow => self.capabilities.can_pick_external_windows,
                    MenuCommand::ReloadCell | MenuCommand::ClearCell => !empty,
                    MenuCommand::ToggleKeepAlive => {
                        self.state.cell(cell).map(Cell::kind) == Some(CellKind::Web)
                    }
                    MenuCommand::SwapWithCell => self.state.current_layout().cells.len() > 1,
                    MenuCommand::ZoomIn | MenuCommand::ZoomOut | MenuCommand::ResetZoom => {
                        self.state.cell(cell).map(Cell::kind) == Some(CellKind::Web)
                    }
                    _ => true,
                };
                let label = match command {
                    MenuCommand::ToggleKeepAlive => {
                        let on = self.state.cell(cell).is_some_and(|c| c.prevent_logout);
                        if on {
                            "Keep page active (on)".to_string()
                        } else {
                            "Keep page active (off)".to_string()
                        }
                    }
                    _ => command.label().to_string(),
                };
                MenuItem {
                    command: *command,
                    label,
                    enabled,
                }
            })
            .collect();
        let note = if !self.capabilities.can_pick_external_windows {
            Some(config::WAYLAND_PICK_UNSUPPORTED.to_string())
        } else if !self.capabilities.can_embed_external_windows {
            Some(self.capabilities.embedding_note.clone()).filter(|s| !s.is_empty())
        } else {
            None
        };
        self.runtime.overlay = Some(OverlayKind::Menu);
        self.overlay_cell = Some(cell);
        vec![Effect::ShowMenu(MenuRequest {
            cell,
            x,
            y,
            items,
            note,
        })]
    }

    fn on_menu_command(&mut self, command: MenuCommand) -> Vec<Effect> {
        let Some(cell) = self.overlay_cell else {
            // Commands arriving outside a menu are ignored.
            return Vec::new();
        };
        if self.runtime.overlay.is_none() {
            return Vec::new();
        }

        match command {
            MenuCommand::SetWebAddress => {
                let initial = self
                    .state
                    .cell(cell)
                    .filter(|c| c.kind() == CellKind::Web)
                    .map(|c| c.target.clone())
                    .unwrap_or_default();
                self.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::WebAddress));
                self.overlay_cell = Some(cell);
                vec![Effect::ShowPrompt(PromptRequest {
                    cell,
                    kind: PromptKind::WebAddress,
                    initial: PromptInitial::Text(initial),
                })]
            }
            MenuCommand::SetProgram => {
                if !self.capabilities.can_embed_external_windows {
                    self.runtime.overlay = None;
                    let note = if self.capabilities.embedding_note.is_empty() {
                        config::WAYLAND_EMBED_UNSUPPORTED.to_string()
                    } else {
                        self.capabilities.embedding_note.clone()
                    };
                    self.toast(note);
                    return vec![Effect::CloseOverlay, Effect::Scene(self.scene())];
                }
                self.runtime.overlay = None;
                self.overlay_cell = Some(cell);
                vec![Effect::CloseOverlay, Effect::OpenFilePicker { cell }]
            }
            MenuCommand::PickWindow => {
                if !self.capabilities.can_pick_external_windows {
                    self.runtime.overlay = None;
                    self.toast(config::WAYLAND_PICK_UNSUPPORTED);
                    return vec![Effect::CloseOverlay, Effect::Scene(self.scene())];
                }
                self.runtime.overlay = None;
                self.overlay_cell = Some(cell);
                self.runtime.picking = Some(cell);
                self.toast(config::PICK_WINDOW_HINT);
                vec![
                    Effect::CloseOverlay,
                    Effect::StartWindowPick { cell },
                    Effect::Scene(self.scene()),
                ]
            }
            MenuCommand::SetName => {
                let initial = self
                    .state
                    .cell(cell)
                    .map(|c| c.title.clone())
                    .unwrap_or_default();
                self.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::Name));
                self.overlay_cell = Some(cell);
                vec![Effect::ShowPrompt(PromptRequest {
                    cell,
                    kind: PromptKind::Name,
                    initial: PromptInitial::Text(initial),
                })]
            }
            MenuCommand::ToggleKeepAlive => {
                let Some(cell_state) = self.state.cell_mut(cell) else {
                    return Vec::new();
                };
                if cell_state.kind() != CellKind::Web {
                    self.runtime.overlay = None;
                    self.overlay_cell = None;
                    return vec![
                        Effect::CloseOverlay,
                        Effect::Toast("Keep page active is only for web cells.".to_string()),
                    ];
                }
                cell_state.prevent_logout = !cell_state.prevent_logout;
                if cell_state.prevent_logout && cell_state.keep_alive_seconds == 0 {
                    cell_state.keep_alive_seconds = 60;
                }
                let on = cell_state.prevent_logout;
                self.runtime.overlay = None;
                self.overlay_cell = None;
                self.save_and_warn();
                let msg = if on {
                    "Keep page active: on"
                } else {
                    "Keep page active: off"
                };
                vec![
                    Effect::CloseOverlay,
                    Effect::Scene(self.scene()),
                    Effect::FocusMain,
                    Effect::Toast(msg.to_string()),
                ]
            }
            MenuCommand::ReloadCell => {
                if self
                    .state
                    .cell(cell)
                    .map(Cell::kind)
                    .unwrap_or(CellKind::Empty)
                    == CellKind::Empty
                {
                    return Vec::new();
                }
                self.runtime.overlay = None;
                self.overlay_cell = None;
                self.runtime.status.remove(&cell);
                self.toast("Reloading cell");
                vec![
                    Effect::CloseOverlay,
                    Effect::ResetCell { cell },
                    Effect::FocusMain,
                    Effect::Scene(self.scene()),
                ]
            }
            MenuCommand::ZoomIn | MenuCommand::ZoomOut | MenuCommand::ResetZoom => {
                if self.state.cell(cell).map(Cell::kind) != Some(CellKind::Web) {
                    return Vec::new();
                }
                self.runtime.overlay = None;
                self.overlay_cell = None;
                let action = match command {
                    MenuCommand::ZoomIn => ZoomAction::In,
                    MenuCommand::ZoomOut => ZoomAction::Out,
                    MenuCommand::ResetZoom => ZoomAction::Reset,
                    _ => unreachable!(),
                };
                self.toast("Website zoom changed");
                vec![
                    Effect::CloseOverlay,
                    Effect::ZoomWebView { cell, action },
                    Effect::FocusMain,
                    Effect::Scene(self.scene()),
                ]
            }
            MenuCommand::ClearCell => {
                self.runtime.overlay = None;
                self.overlay_cell = None;
                self.runtime.status.remove(&cell);
                if self.runtime.zoom == Some(cell) {
                    self.runtime.zoom = None;
                    self.runtime.input_mode = false;
                }
                if let Some(cell_state) = self.state.cell_mut(cell) {
                    cell_state.clear();
                }
                self.save_and_warn();
                self.toast(EMPTY_CELL_HINT);
                vec![
                    Effect::CloseOverlay,
                    Effect::ResetCell { cell },
                    Effect::FocusMain,
                    Effect::Scene(self.scene()),
                ]
            }
            MenuCommand::GridSize => {
                let layout = self.state.current_layout();
                self.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::GridSize));
                self.overlay_cell = Some(cell);
                vec![Effect::ShowPrompt(PromptRequest {
                    cell,
                    kind: PromptKind::GridSize,
                    initial: PromptInitial::GridSize {
                        rows: layout.rows,
                        cols: layout.cols,
                    },
                })]
            }
            MenuCommand::SetPresetName => {
                let initial = self.state.current_layout().name.clone();
                self.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::PresetName));
                self.overlay_cell = Some(cell);
                vec![Effect::ShowPrompt(PromptRequest {
                    cell,
                    kind: PromptKind::PresetName,
                    initial: PromptInitial::Text(initial),
                })]
            }
            MenuCommand::SwapWithCell => {
                let suggested = if cell + 1 < self.state.current_layout().cells.len() {
                    (cell + 2).to_string()
                } else if cell > 0 {
                    cell.to_string()
                } else {
                    "1".to_string()
                };
                self.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::SwapCell));
                self.overlay_cell = Some(cell);
                vec![Effect::ShowPrompt(PromptRequest {
                    cell,
                    kind: PromptKind::SwapCell,
                    initial: PromptInitial::Text(suggested),
                })]
            }
            MenuCommand::Exit => {
                self.persist_now();
                vec![Effect::ResetContent, Effect::Quit]
            }
        }
    }

    fn on_prompt_result(&mut self, accepted: bool, values: Vec<String>) -> Vec<Effect> {
        let Some(overlay) = self.runtime.overlay.clone() else {
            return Vec::new();
        };
        let cell = self.overlay_cell.unwrap_or(0);
        let OverlayKind::Prompt(kind) = overlay else {
            return Vec::new();
        };

        if !accepted {
            self.runtime.overlay = None;
            self.overlay_cell = None;
            return vec![Effect::CloseOverlay, Effect::Scene(self.scene())];
        }

        match kind {
            PromptKind::WebAddress => {
                let raw = values.first().cloned().unwrap_or_default();
                let url = match normalize_url(&raw) {
                    Ok(url) => url,
                    Err(error) => {
                        self.toast(format!("Failed: {error}"));
                        return vec![Effect::Scene(self.scene())];
                    }
                };
                if let Some(cell_state) = self.state.cell_mut(cell) {
                    cell_state.kind = "web".into();
                    cell_state.target = url;
                }
                self.runtime.status.remove(&cell);
                self.runtime.overlay = None;
                self.overlay_cell = None;
                self.save_and_warn();
                vec![Effect::CloseOverlay, Effect::Scene(self.scene())]
            }
            PromptKind::Name => {
                let value = values.first().cloned().unwrap_or_default();
                if let Some(cell_state) = self.state.cell_mut(cell) {
                    cell_state.title = value.trim().to_string();
                }
                self.runtime.overlay = None;
                self.overlay_cell = None;
                self.save_and_warn();
                vec![Effect::CloseOverlay, Effect::Scene(self.scene())]
            }
            PromptKind::GridSize => {
                let rows = values
                    .first()
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .unwrap_or(self.state.current_layout().rows);
                let cols = values
                    .get(1)
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .unwrap_or(self.state.current_layout().cols);
                let (rows, cols) = clamp_grid(rows, cols);
                self.state.set_grid(rows, cols);
                self.runtime.zoom = None;
                self.runtime.input_mode = false;
                self.runtime.hover = None;
                self.runtime.overlay = None;
                self.overlay_cell = None;
                self.runtime.status.clear();
                self.save_and_warn();
                self.toast(format!("Grid {rows}\u{00d7}{cols}"));
                vec![
                    Effect::CloseOverlay,
                    Effect::FocusMain,
                    Effect::Scene(self.scene()),
                ]
            }
            PromptKind::PresetName => {
                let value = values.first().cloned().unwrap_or_default();
                let name = value.trim().to_string();
                self.state.current_layout_mut().name = name.clone();
                self.runtime.overlay = None;
                self.overlay_cell = None;
                self.save_and_warn();
                let msg = if name.is_empty() {
                    format!("Preset name cleared (Layout {})", self.state.current)
                } else {
                    format!("Preset name: {name}")
                };
                self.toast(msg);
                vec![Effect::CloseOverlay, Effect::Scene(self.scene())]
            }
            PromptKind::SwapCell => {
                let raw = values.first().cloned().unwrap_or_default();
                let target = raw.trim().parse::<usize>().ok();
                self.runtime.overlay = None;
                self.overlay_cell = None;
                let Some(target_one_based) = target else {
                    self.toast("Invalid cell number.");
                    return vec![Effect::CloseOverlay, Effect::Scene(self.scene())];
                };
                if target_one_based == 0 {
                    self.toast("Invalid cell number.");
                    return vec![Effect::CloseOverlay, Effect::Scene(self.scene())];
                }
                let other = target_one_based - 1;
                let len = self.state.current_layout().cells.len();
                if other >= len {
                    self.toast(format!("Cell number must be between 1 and {len}."));
                    return vec![Effect::CloseOverlay, Effect::Scene(self.scene())];
                }
                if other == cell {
                    self.toast("Choose a different cell to swap.");
                    return vec![Effect::CloseOverlay, Effect::Scene(self.scene())];
                }

                let layout = self.state.current_layout_mut();
                layout.cells.swap(cell, other);
                self.runtime.zoom = None;
                self.runtime.input_mode = false;
                self.runtime.hover = None;
                self.runtime.status.clear();
                self.save_and_warn();
                self.toast(format!("Swapped cell {} and {}.", cell + 1, other + 1));
                vec![
                    Effect::CloseOverlay,
                    Effect::ResetContent,
                    Effect::FocusMain,
                    Effect::Scene(self.scene()),
                ]
            }
        }
    }

    fn on_program_selected(&mut self, path: std::path::PathBuf, title: String) -> Vec<Effect> {
        let cell = self.overlay_cell.unwrap_or(0);
        let target = path.to_string_lossy().to_string();
        let title = if title.trim().is_empty() {
            crate::core::events::program_name(&target)
        } else {
            title
        };
        if let Some(cell_state) = self.state.cell_mut(cell) {
            *cell_state = Cell::program(target);
            cell_state.title = title;
        }
        self.runtime.status.remove(&cell);
        self.runtime.overlay = None;
        self.overlay_cell = None;
        self.save_and_warn();
        vec![Effect::CloseOverlay, Effect::Scene(self.scene())]
    }

    fn on_web_navigated(&mut self, cell: usize, url: String) -> Vec<Effect> {
        let Some(cell_state) = self.state.cell_mut(cell) else {
            return Vec::new();
        };
        if cell_state.kind() != CellKind::Web {
            return Vec::new();
        }
        if cell_state.target == url {
            return Vec::new();
        }
        cell_state.target = url;
        self.save_and_warn();
        vec![Effect::Scene(self.scene())]
    }

    fn selected_or_first_cell(&self) -> usize {
        self.runtime
            .zoom
            .or(self.runtime.hover)
            .or(self.overlay_cell)
            .unwrap_or(0)
            .min(self.state.current_layout().cells.len().saturating_sub(1))
    }

    fn open_grid_prompt(&mut self) -> Vec<Effect> {
        let cell = self.selected_or_first_cell();
        let layout = self.state.current_layout();
        self.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::GridSize));
        self.overlay_cell = Some(cell);
        vec![Effect::ShowPrompt(PromptRequest {
            cell,
            kind: PromptKind::GridSize,
            initial: PromptInitial::GridSize {
                rows: layout.rows,
                cols: layout.cols,
            },
        })]
    }

    fn open_preset_name_prompt(&mut self) -> Vec<Effect> {
        let cell = self.selected_or_first_cell();
        let initial = self.state.current_layout().name.clone();
        self.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::PresetName));
        self.overlay_cell = Some(cell);
        vec![Effect::ShowPrompt(PromptRequest {
            cell,
            kind: PromptKind::PresetName,
            initial: PromptInitial::Text(initial),
        })]
    }

    fn toolbar_action_at(&self, x: f64, y: f64) -> Option<ToolbarAction> {
        if !self.show_toolbar() {
            return None;
        }
        let bar = Rect::new(0.0, 0.0, self.runtime.width, TOOLBAR_HEIGHT);
        if !bar.contains(x, y) {
            return None;
        }
        let pad = 10.0;
        let btn_h = 24.0;
        let btn_y = (TOOLBAR_HEIGHT - btn_h) / 2.0;
        let right = self.runtime.width;

        // left action buttons (match renderer)
        let mut x0 = 10.0 + 160.0; // after title block
        let actions = [
            (ToolbarAction::PresetName, 90.0),
            (ToolbarAction::GridSize, 56.0),
            (ToolbarAction::ToggleFullscreen, 84.0),
            (ToolbarAction::CellSettings, 96.0),
        ];
        for (action, w) in actions {
            let r = Rect::new(x0, btn_y, w, btn_h);
            if r.contains(x, y) {
                return Some(action);
            }
            x0 += w + 8.0;
        }

        // Window-control hit areas remain active in windowed mode.
        if !self.runtime.fullscreen {
            let btn_w = 30.0;
            let close = Rect::new(right - pad - btn_w, btn_y, btn_w, btn_h);
            let hide = Rect::new(close.x - 6.0 - btn_w, btn_y, btn_w, btn_h);
            let min = Rect::new(hide.x - 6.0 - btn_w, btn_y, btn_w, btn_h);
            if close.contains(x, y) {
                return Some(ToolbarAction::Close);
            }
            if hide.contains(x, y) {
                return Some(ToolbarAction::Hide);
            }
            if min.contains(x, y) {
                return Some(ToolbarAction::Minimize);
            }
        }
        None
    }

    fn show_toolbar(&self) -> bool {
        // F1 toggles toolbar. Keep toolbar visible by default (including fullscreen)
        // so users can see it; window-control buttons are hidden in fullscreen.
        self.state.toolbar_visible
    }

    fn grid_area(&self) -> Rect {
        let mut area = Rect::new(0.0, 0.0, self.runtime.width, self.runtime.height);
        if self.show_toolbar() {
            let top = TOOLBAR_HEIGHT.min(area.height);
            area = Rect::new(
                area.x,
                area.y + top,
                area.width,
                (area.height - top).max(0.0),
            );
        }
        area
    }

    pub fn cell_at(&self, x: f64, y: f64) -> Option<usize> {
        let layout = self.state.current_layout();
        let area = self.grid_area();
        let captions: Vec<bool> = layout
            .cells
            .iter()
            .map(|c| self.state.toolbar_visible && c.caption().is_some())
            .collect();
        let cells = compute_grid(area, layout.rows, layout.cols, &captions);
        hit_test(&cells, x, y)
    }

    pub fn scene(&self) -> Scene {
        let layout = self.state.current_layout();
        let area = Rect::new(0.0, 0.0, self.runtime.width, self.runtime.height);
        let grid_area = self.grid_area();
        let captions: Vec<bool> = layout
            .cells
            .iter()
            .map(|c| self.state.toolbar_visible && c.caption().is_some())
            .collect();
        let mut geometry = compute_grid(grid_area, layout.rows, layout.cols, &captions);

        if let Some(zoom) = self.runtime.zoom {
            if zoom < geometry.len() {
                geometry[zoom] = compute_zoom(grid_area, false);
            }
        }

        let cells = layout
            .cells
            .iter()
            .enumerate()
            .map(|(index, cell)| {
                let zoomed = self.runtime.zoom == Some(index);
                let visible = self.runtime.zoom.is_none() || zoomed;
                CellView {
                    index,
                    geometry: geometry[index],
                    kind: cell.kind(),
                    target: cell.target.clone(),
                    title: cell.title.clone(),
                    caption: if zoomed || !self.state.toolbar_visible {
                        None
                    } else {
                        cell.caption().map(str::to_string)
                    },
                    status: self.runtime.status.get(&index).cloned(),
                    visible,
                    profile: cell.profile.clone(),
                    zoom_factor: cell.zoom_factor,
                    prevent_logout: cell.prevent_logout,
                    keep_alive_seconds: cell.keep_alive_seconds,
                    args: cell.args.clone(),
                    workdir: cell.workdir.clone(),
                    window_title_match: cell.window_title_match.clone(),
                    attach_running: cell.attach_running,
                    close_on_release: cell.close_on_release,
                }
            })
            .collect();

        Scene {
            area,
            rows: layout.rows,
            cols: layout.cols,
            cells,
            zoom: self.runtime.zoom,
            hover: self.runtime.hover,
            input_mode: self.runtime.input_mode,
            overlay_active: self.runtime.overlay.is_some(),
            toolbar_visible: self.show_toolbar(),
            fullscreen: self.runtime.fullscreen,
            preset_name: self.state.current_name(),
            toast: self.runtime.toast_active().map(str::to_string),
            scale: self.runtime.scale,
        }
    }

    pub fn persist_now(&self) {
        if let Err(error) = self.persistence.save(&self.state) {
            error!(%error, "failed to save state");
        }
    }

    fn save_and_warn(&mut self) {
        if let Err(error) = self.persistence.save(&self.state) {
            error!(%error, "failed to save state");
            self.toast(format!("Failed: could not save state ({error})"));
        }
    }

    /// Color used for the empty-cell hint (kept here so the renderer and tests
    /// share the same palette).
    pub fn empty_text_color(&self) -> config::Color {
        COLOR_EMPTY_TEXT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::DisplaySession;

    fn test_app() -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let persistence = Persistence::new(dir.path().join("state.json"));
        let caps = PlatformCapabilities::baseline(DisplaySession::Windows);
        let mut app = App::new(AppState::default(), Vec::new(), persistence, caps);
        app.runtime.width = 1000.0;
        app.runtime.height = 600.0;
        app.runtime.scale = 1.0;
        (app, dir)
    }

    fn has_scene(effects: &[Effect]) -> bool {
        effects.iter().any(|e| matches!(e, Effect::Scene(_)))
    }

    #[test]
    fn click_zooms_non_empty_cell_and_escape_returns() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.state.cell_mut(0).unwrap().target = "https://example.com".into();

        let effects = app.handle(AppEvent::PointerPressed {
            x: 100.0,
            y: 100.0,
            button: MouseButton::Left,
        });
        assert!(has_scene(&effects));
        assert_eq!(app.runtime.zoom, Some(0));
        assert!(app
            .handle(AppEvent::Key {
                key: Key::Escape,
                ctrl: false,
                alt: false,
                repeat: false
            })
            .iter()
            .any(|e| matches!(e, Effect::FocusMain)));
        assert_eq!(app.runtime.zoom, None);
    }

    #[test]
    fn clicking_empty_cell_does_not_zoom() {
        let (mut app, _dir) = test_app();
        app.handle(AppEvent::PointerPressed {
            x: 100.0,
            y: 100.0,
            button: MouseButton::Left,
        });
        assert_eq!(app.runtime.zoom, None);
    }

    #[test]
    fn f2_requires_zoom_and_toggles_input_mode() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.state.cell_mut(0).unwrap().target = "https://example.com".into();
        app.handle(AppEvent::PointerPressed {
            x: 100.0,
            y: 100.0,
            button: MouseButton::Left,
        });
        let effects = app.handle(AppEvent::Key {
            key: Key::F2,
            ctrl: false,
            alt: false,
            repeat: false,
        });
        assert!(app.runtime.input_mode);
        assert!(effects.iter().any(|e| matches!(
            e,
            Effect::FocusContent {
                cell: 0,
                input: true
            }
        )));
        let scene = effects
            .iter()
            .position(|effect| matches!(effect, Effect::Scene(_)))
            .unwrap();
        let focus = effects
            .iter()
            .position(|effect| matches!(effect, Effect::FocusContent { input: true, .. }))
            .unwrap();
        assert!(scene < focus);

        let effects = app.handle(AppEvent::Key {
            key: Key::F2,
            ctrl: false,
            alt: false,
            repeat: false,
        });
        assert!(!app.runtime.input_mode);
        let scene = effects
            .iter()
            .position(|effect| matches!(effect, Effect::Scene(_)))
            .unwrap();
        let focus = effects
            .iter()
            .position(|effect| matches!(effect, Effect::FocusMain))
            .unwrap();
        assert!(scene < focus);
    }

    #[test]
    fn right_clicking_zoomed_cell_restores_grid_before_menu() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.state.cell_mut(0).unwrap().target = "https://example.com".into();
        app.runtime.zoom = Some(0);

        let effects = app.handle(AppEvent::PointerPressed {
            x: 100.0,
            y: 100.0,
            button: MouseButton::Right,
        });

        assert_eq!(app.runtime.zoom, None);
        assert!(matches!(
            &effects[0],
            Effect::Scene(scene)
                if scene.zoom.is_none() && scene.cells.iter().all(|cell| cell.visible)
        ));
        assert!(effects
            .iter()
            .any(|effect| matches!(effect, Effect::ShowMenu(_))));
    }

    #[test]
    fn reload_cell_resets_runtime_content_without_clearing_cell_config() {
        let (mut app, _dir) = test_app();
        let cell = app.state.cell_mut(0).unwrap();
        *cell = Cell::web("https://example.com");
        app.runtime.overlay = Some(OverlayKind::Menu);
        app.overlay_cell = Some(0);

        let effects = app.handle(AppEvent::MenuCommand(MenuCommand::ReloadCell));

        assert!(effects
            .iter()
            .any(|effect| matches!(effect, Effect::ResetCell { cell: 0 })));
        assert!(app.state.cell(0).unwrap().kind() == CellKind::Web);
        assert!(app.state.cell(0).unwrap().target == "https://example.com");
    }

    #[test]
    fn website_zoom_shortcuts_work_in_and_outside_input_mode() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.state.cell_mut(0).unwrap().target = "https://example.com".into();
        app.runtime.zoom = Some(0);

        let effects = app.handle(AppEvent::Key {
            key: Key::ZoomIn,
            ctrl: true,
            alt: false,
            repeat: false,
        });
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::ZoomWebView {
                cell: 0,
                action: ZoomAction::In
            }
        )));

        app.runtime.input_mode = true;
        let effects = app.handle(AppEvent::Key {
            key: Key::ZoomOut,
            ctrl: true,
            alt: false,
            repeat: false,
        });
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::ZoomWebView {
                cell: 0,
                action: ZoomAction::Out
            }
        )));
    }

    #[test]
    fn escape_is_ignored_in_input_mode() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.state.cell_mut(0).unwrap().target = "https://example.com".into();
        app.runtime.zoom = Some(0);
        app.runtime.input_mode = true;
        app.handle(AppEvent::Key {
            key: Key::Escape,
            ctrl: false,
            alt: false,
            repeat: false,
        });
        assert_eq!(app.runtime.zoom, Some(0));
    }

    #[test]
    fn ctrl_number_switches_layout_and_resets_transient_state() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.runtime.zoom = Some(0);
        let effects = app.handle(AppEvent::Key {
            key: Key::Digit(3),
            ctrl: true,
            alt: false,
            repeat: false,
        });
        assert_eq!(app.state.current, 3);
        assert_eq!(app.runtime.zoom, None);
        assert!(!app.runtime.input_mode);
        assert!(effects.iter().any(|e| matches!(e, Effect::ResetContent)));
        let layout = app.state.layout(3).unwrap();
        assert_eq!((layout.rows, layout.cols), (2, 2));
        assert_eq!(layout.cells.len(), 4);
    }

    #[test]
    fn ctrl_number_is_not_intercepted_in_input_mode() {
        let (mut app, _dir) = test_app();
        app.runtime.zoom = Some(0);
        app.runtime.input_mode = true;

        let effects = app.handle(AppEvent::Key {
            key: Key::Digit(3),
            ctrl: true,
            alt: false,
            repeat: false,
        });

        assert!(effects.is_empty());
        assert_eq!(app.state.current, 1);
        assert_eq!(app.runtime.zoom, Some(0));
    }

    #[test]
    fn clear_cell_resets_name_and_content() {
        let (mut app, _dir) = test_app();
        let cell = app.state.cell_mut(1).unwrap();
        *cell = Cell::web("https://example.com");
        cell.title = "Example".into();
        app.runtime.overlay = Some(OverlayKind::Menu);
        app.overlay_cell = Some(1);
        let effects = app.handle(AppEvent::MenuCommand(MenuCommand::ClearCell));
        assert!(effects
            .iter()
            .any(|e| matches!(e, Effect::ResetCell { cell: 1 })));
        assert!(app.state.cell(1).unwrap().is_empty());
        assert_eq!(app.state.cell(1).unwrap().title, "");
    }

    #[test]
    fn grid_size_prompt_clamps_values() {
        let (mut app, _dir) = test_app();
        app.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::GridSize));
        app.overlay_cell = Some(0);
        app.handle(AppEvent::PromptResult {
            accepted: true,
            values: vec!["9".into(), "0".into()],
        });
        let layout = app.state.current_layout();
        assert_eq!((layout.rows, layout.cols), (6, 1));
        assert_eq!(layout.cells.len(), 6);
    }

    #[test]
    fn web_address_prompt_adds_https_and_updates_cell() {
        let (mut app, _dir) = test_app();
        app.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::WebAddress));
        app.overlay_cell = Some(2);
        app.handle(AppEvent::PromptResult {
            accepted: true,
            values: vec!["example.com".into()],
        });
        let cell = app.state.cell(2).unwrap();
        assert_eq!(cell.kind(), CellKind::Web);
        assert_eq!(cell.target, "https://example.com");
    }

    #[test]
    fn empty_name_removes_caption() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.state.cell_mut(0).unwrap().target = "https://example.com".into();
        app.state.cell_mut(0).unwrap().title = "Name".into();
        app.runtime.overlay = Some(OverlayKind::Prompt(PromptKind::Name));
        app.overlay_cell = Some(0);
        app.handle(AppEvent::PromptResult {
            accepted: true,
            values: vec!["  ".into()],
        });
        assert_eq!(app.state.cell(0).unwrap().caption(), None);
    }

    #[test]
    fn navigation_updates_persisted_target_only_for_web_cells() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.state.cell_mut(0).unwrap().target = "https://example.com".into();
        app.handle(AppEvent::WebNavigated {
            cell: 0,
            url: "https://example.com/page".into(),
        });
        assert_eq!(
            app.state.cell(0).unwrap().target,
            "https://example.com/page"
        );
        app.handle(AppEvent::WebNavigated {
            cell: 0,
            url: "https://example.com/again".into(),
        });
        assert_eq!(
            app.state.cell(0).unwrap().target,
            "https://example.com/again"
        );
    }

    #[test]
    fn hover_has_cell_and_clears_on_zoom() {
        let (mut app, _dir) = test_app();
        // y=60 avoids the top toolbar area.
        app.handle(AppEvent::PointerMoved { x: 10.0, y: 60.0 });
        assert_eq!(app.runtime.hover, Some(0));
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.handle(AppEvent::PointerPressed {
            x: 10.0,
            y: 60.0,
            button: MouseButton::Left,
        });
        assert_eq!(app.runtime.hover, None);
    }

    #[test]
    fn zoom_scene_hides_other_cells_and_caption() {
        let (mut app, _dir) = test_app();
        app.state.cell_mut(0).unwrap().kind = "web".into();
        app.state.cell_mut(0).unwrap().title = "Named".into();
        app.runtime.zoom = Some(0);
        let scene = app.scene();
        assert!(!scene.cells[1].visible);
        assert!(scene.cells[0].visible);
        assert_eq!(scene.cells[0].caption, None);
        assert!(scene.cells[0].geometry.caption.is_none());
    }
}
