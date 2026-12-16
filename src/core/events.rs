//! Events, effects and the render scene shared between the core and platform
//! runtimes. Nothing in this module depends on Win32, X11 or GTK.

use std::path::PathBuf;
use std::time::Instant;

use crate::core::cell::CellKind;
use crate::core::layout::{CellGeometry, Rect};
use crate::core::state::AppState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarAction {
    Minimize,
    Hide,
    Close,
    PresetName,
    GridSize,
    ToggleFullscreen,
    CellSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    F1,
    F2,
    F11,
    Digit(u32),
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomAction {
    In,
    Out,
    Reset,
}

/// User actions in the native context menu, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    SetWebAddress,
    SetProgram,
    PickWindow,
    SetName,
    ToggleKeepAlive,
    SwapWithCell,
    ReloadCell,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    ClearCell,
    GridSize,
    SetPresetName,
    Exit,
}

impl MenuCommand {
    pub const ORDER: [MenuCommand; 14] = [
        MenuCommand::SetWebAddress,
        MenuCommand::SetProgram,
        MenuCommand::PickWindow,
        MenuCommand::SetName,
        MenuCommand::ToggleKeepAlive,
        MenuCommand::SwapWithCell,
        MenuCommand::ReloadCell,
        MenuCommand::ZoomIn,
        MenuCommand::ZoomOut,
        MenuCommand::ResetZoom,
        MenuCommand::ClearCell,
        MenuCommand::GridSize,
        MenuCommand::SetPresetName,
        MenuCommand::Exit,
    ];

    pub fn id(self) -> &'static str {
        match self {
            MenuCommand::SetWebAddress => "web",
            MenuCommand::SetProgram => "program",
            MenuCommand::PickWindow => "pick",
            MenuCommand::SetName => "name",
            MenuCommand::ToggleKeepAlive => "keep-alive",
            MenuCommand::SwapWithCell => "swap-cell",
            MenuCommand::ReloadCell => "reload",
            MenuCommand::ZoomIn => "zoom-in",
            MenuCommand::ZoomOut => "zoom-out",
            MenuCommand::ResetZoom => "zoom-reset",
            MenuCommand::ClearCell => "clear",
            MenuCommand::GridSize => "grid",
            MenuCommand::SetPresetName => "preset-name",
            MenuCommand::Exit => "exit",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "web" => Some(MenuCommand::SetWebAddress),
            "program" => Some(MenuCommand::SetProgram),
            "pick" => Some(MenuCommand::PickWindow),
            "name" => Some(MenuCommand::SetName),
            "keep-alive" => Some(MenuCommand::ToggleKeepAlive),
            "swap-cell" => Some(MenuCommand::SwapWithCell),
            "reload" => Some(MenuCommand::ReloadCell),
            "zoom-in" => Some(MenuCommand::ZoomIn),
            "zoom-out" => Some(MenuCommand::ZoomOut),
            "zoom-reset" => Some(MenuCommand::ResetZoom),
            "clear" => Some(MenuCommand::ClearCell),
            "grid" => Some(MenuCommand::GridSize),
            "preset-name" => Some(MenuCommand::SetPresetName),
            "exit" => Some(MenuCommand::Exit),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MenuCommand::SetWebAddress => "Set web address...",
            MenuCommand::SetProgram => "Set program...",
            MenuCommand::PickWindow => "Pick open window...",
            MenuCommand::SetName => "Set name...",
            MenuCommand::ToggleKeepAlive => "Keep page active (toggle)",
            MenuCommand::SwapWithCell => "Swap with cell...",
            MenuCommand::ReloadCell => "Reload / restart cell",
            MenuCommand::ZoomIn => "Zoom in",
            MenuCommand::ZoomOut => "Zoom out",
            MenuCommand::ResetZoom => "Reset website zoom",
            MenuCommand::ClearCell => "Clear cell",
            MenuCommand::GridSize => "Grid size (rows, columns)...",
            MenuCommand::SetPresetName => "Set preset name...",
            MenuCommand::Exit => "Exit",
        }
    }

    pub fn separator_before(self) -> bool {
        matches!(
            self,
            MenuCommand::ToggleKeepAlive | MenuCommand::ReloadCell | MenuCommand::GridSize
        )
    }
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub command: MenuCommand,
    pub label: String,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    WebAddress,
    Name,
    GridSize,
    PresetName,
    SwapCell,
}

#[derive(Clone, Debug)]
pub enum PromptInitial {
    Text(String),
    GridSize { rows: u32, cols: u32 },
}

#[derive(Clone, Debug)]
pub struct MenuRequest {
    pub cell: usize,
    pub x: f64,
    pub y: f64,
    pub items: Vec<MenuItem>,
    pub note: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PromptRequest {
    pub cell: usize,
    pub kind: PromptKind,
    pub initial: PromptInitial,
}

/// Messages posted by the HTML overlay (menu/prompt) through the webview IPC.
#[derive(Clone, Debug)]
pub enum OverlayMessage {
    Menu(MenuCommand),
    PromptOk(Vec<String>),
    PromptCancel,
}

#[derive(Clone, Debug)]
pub enum AppEvent {
    Resized {
        width: f64,
        height: f64,
        scale: f64,
    },
    PointerMoved {
        x: f64,
        y: f64,
    },
    PointerLeft,
    PointerPressed {
        x: f64,
        y: f64,
        button: MouseButton,
    },
    Key {
        key: Key,
        ctrl: bool,
        alt: bool,
        repeat: bool,
    },
    MenuCommand(MenuCommand),
    PromptResult {
        accepted: bool,
        values: Vec<String>,
    },
    OverlayCancelled,
    ProgramSelected {
        path: PathBuf,
        title: String,
    },
    WindowPicked {
        target: String,
        title: String,
    },
    WindowPickCancelled,
    /// Platform-generated informational message shown with the shared toast.
    Notify(String),
    ProgramStatus {
        cell: usize,
        status: Option<String>,
    },
    WebNavigated {
        cell: usize,
        url: String,
    },
    FocusLost,
    Tick,
    Quit,
}

/// Instructions for the platform host. The shared core emits these; platform
/// code performs the native work.
#[derive(Debug)]
pub enum Effect {
    /// Reconcile webviews/program windows with this scene and repaint chrome.
    Scene(Scene),
    ShowMenu(MenuRequest),
    ShowPrompt(PromptRequest),
    CloseOverlay,
    Toast(String),
    OpenFilePicker {
        cell: usize,
    },
    StartWindowPick {
        cell: usize,
    },
    CancelWindowPick,
    FocusContent {
        cell: usize,
        input: bool,
    },
    FocusMain,
    /// Tear down every webview, launched process and adopted window.
    ResetContent,
    /// Tear down the content of one cell.
    ResetCell {
        cell: usize,
    },
    /// Change the zoom factor of a web cell.
    ZoomWebView {
        cell: usize,
        action: ZoomAction,
    },
    ToggleFullscreen,
    MinimizeWindow,
    HideWindow,
    Quit,
}

#[derive(Clone, Debug)]
pub struct CellView {
    pub index: usize,
    pub geometry: CellGeometry,
    pub kind: CellKind,
    pub target: String,
    pub title: String,
    pub caption: Option<String>,
    /// Runtime status shown instead of / below the content (errors, external
    /// compositor-managed windows).
    pub status: Option<String>,
    /// False for cells hidden by zoom.
    pub visible: bool,
    // Web options (used by webview managers).
    pub profile: String,
    pub zoom_factor: f64,
    pub prevent_logout: bool,
    pub keep_alive_seconds: u32,
    // Program options.
    pub args: String,
    pub workdir: String,
    pub window_title_match: String,
    pub attach_running: bool,
    pub close_on_release: bool,
}

impl CellView {
    pub fn is_empty(&self) -> bool {
        self.kind == CellKind::Empty
    }

    pub fn display_label(&self) -> String {
        if let Some(caption) = &self.caption {
            return caption.clone();
        }
        match self.kind {
            CellKind::Web => host_of(&self.target),
            CellKind::Program => program_name(&self.target),
            _ => String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub area: Rect,
    pub rows: u32,
    pub cols: u32,
    pub cells: Vec<CellView>,
    pub zoom: Option<usize>,
    pub hover: Option<usize>,
    pub input_mode: bool,
    pub overlay_active: bool,
    pub toolbar_visible: bool,
    pub fullscreen: bool,
    pub preset_name: String,
    pub toast: Option<String>,
    pub scale: f64,
}

impl Scene {
    pub fn cell(&self, index: usize) -> Option<&CellView> {
        self.cells.get(index)
    }

    pub fn zoomed(&self) -> Option<&CellView> {
        self.zoom.and_then(|index| self.cells.get(index))
    }
}

/// Runtime-only state kept by the shared controller (never persisted).
#[derive(Debug)]
pub struct RuntimeState {
    pub zoom: Option<usize>,
    pub input_mode: bool,
    pub hover: Option<usize>,
    pub picking: Option<usize>,
    pub overlay: Option<OverlayKind>,
    pub status: std::collections::HashMap<usize, String>,
    pub toast: Option<(String, Instant)>,
    pub fullscreen: bool,
    pub scale: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    Menu,
    Prompt(PromptKind),
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            zoom: None,
            input_mode: false,
            hover: None,
            picking: None,
            overlay: None,
            status: Default::default(),
            toast: None,
            fullscreen: false,
            scale: 1.0,
            width: 1024.0,
            height: 768.0,
        }
    }
}

impl RuntimeState {
    pub fn toast_active(&self) -> Option<&str> {
        self.toast.as_ref().and_then(|(text, shown)| {
            if shown.elapsed() < crate::core::config::TOAST_DURATION {
                Some(text.as_str())
            } else {
                None
            }
        })
    }

    pub fn clear_transient(&mut self) {
        self.zoom = None;
        self.input_mode = false;
        self.hover = None;
        self.picking = None;
        self.status.clear();
    }
}

/// Data needed by platform hosts to construct the scene. Kept here so core
/// logic can build a `Scene` without importing the UI layer.
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(rest)
        .trim_start_matches("www.");
    if host.is_empty() {
        url.to_string()
    } else {
        host.to_string()
    }
}

pub fn program_name(target: &str) -> String {
    if let Some(app_id) = target.strip_prefix("niri:app:") {
        return app_id.to_string();
    }
    if let Some(pid) = target.strip_prefix("niri:pid:") {
        return format!("pid {pid}");
    }
    let trimmed = target.trim_end_matches(['/', '\\']);
    let name = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    name.strip_suffix(".exe").unwrap_or(name).to_string()
}

pub fn state_layout_summary(state: &AppState) -> String {
    let layout = state.current_layout();
    format!("{}x{}", layout.rows, layout.cols)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids_roundtrip() {
        for command in MenuCommand::ORDER {
            assert_eq!(MenuCommand::from_id(command.id()), Some(command));
            assert!(!command.label().is_empty());
        }
    }

    #[test]
    fn program_labels() {
        assert_eq!(program_name("niri:app:firefox"), "firefox");
        assert_eq!(program_name("/usr/bin/alacritty"), "alacritty");
        assert_eq!(program_name(r"C:\Tools\thing.exe"), "thing");
    }
}
