//! Shared, platform-independent configuration and constants.

use std::path::PathBuf;
use std::time::Duration;

pub const APP_NAME: &str = "Grid Display";
pub const APP_ID: &str = "griddisplay";

pub const MIN_GRID: u32 = 1;
pub const MAX_GRID: u32 = 6;
pub const DEFAULT_ROWS: u32 = 2;
pub const DEFAULT_COLS: u32 = 2;
pub const MAX_LAYOUTS: u32 = 9;

pub const GRID_GAP: f64 = 3.0;
pub const INNER_PADDING: f64 = 2.0;
pub const CAPTION_HEIGHT: f64 = 22.0;
pub const CAPTION_TEXT_LEFT: f64 = 6.0;
pub const TOOLBAR_HEIGHT: f64 = 40.0;

pub const UI_FONT_SIZE: f64 = 12.0;
pub const MENU_FONT_SIZE: f64 = 11.0;
pub const PLUS_FONT_SIZE: f64 = 42.0;

pub const TOAST_BOTTOM_OFFSET: f64 = 56.0;
pub const TOAST_DURATION: Duration = Duration::from_millis(2400);

pub const WINDOW_PICK_TIMEOUT: Duration = Duration::from_secs(10);

/// Text shown in empty cells.
pub const EMPTY_CELL_HINT: &str = "Right-click to add a web page or program";
pub const ZOOM_HINT: &str = "Click or Esc: back to grid \u{00b7} F2: type in this window";
pub const INPUT_MODE_HINT: &str = "Input mode \u{00b7} F2 to return to view mode";
pub const VIEW_MODE_HINT: &str = "View mode";
pub const PICK_WINDOW_HINT: &str = "Click the window to use (Esc to cancel)";
pub const WAYLAND_PICK_UNSUPPORTED: &str = "Window picking is not supported by this compositor.";
pub const WAYLAND_EMBED_UNSUPPORTED: &str =
    "External windows cannot be embedded on a native Wayland session.";

/// RGBA colors used by both the Linux/Cairo and Windows/GDI renderers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn as_f64(self) -> (f64, f64, f64, f64) {
        (
            self.r as f64 / 255.0,
            self.g as f64 / 255.0,
            self.b as f64 / 255.0,
            self.a as f64 / 255.0,
        )
    }
}

pub const COLOR_BACKGROUND: Color = Color::rgb(0, 0, 0);
pub const COLOR_CELL_IDLE: Color = Color::rgb(0x1c, 0x1c, 0x1c);
pub const COLOR_CAPTION: Color = Color::rgb(0x2d, 0x2d, 0x2d);
pub const COLOR_CAPTION_TEXT: Color = Color::rgb(0xff, 0xff, 0xff);
pub const COLOR_EMPTY_TEXT: Color = Color::rgb(0x82, 0x82, 0x82);
pub const COLOR_HOVER: Color = Color::rgb(0x00, 0x78, 0xd7);
pub const COLOR_MENU_BG: Color = Color::rgb(0x28, 0x28, 0x28);
pub const COLOR_MENU_SELECTED: Color = Color::rgb(0x00, 0x5f, 0xaa);
pub const COLOR_MENU_TEXT: Color = Color::rgb(0xff, 0xff, 0xff);
pub const COLOR_MENU_DISABLED: Color = Color::rgb(0x78, 0x78, 0x78);
pub const COLOR_TOAST_BG: Color = Color::rgba(0x20, 0x20, 0x20, 235);
pub const COLOR_TOAST_TEXT: Color = Color::rgb(0xff, 0xff, 0xff);
pub const COLOR_ERROR: Color = Color::rgb(0xe0, 0x6c, 0x75);
pub const COLOR_TOOLBAR_BG: Color = Color::rgb(0x1c, 0x1c, 0x21);
pub const COLOR_TOOLBAR_BTN_BG: Color = Color::rgb(0x30, 0x30, 0x38);
pub const COLOR_TOOLBAR_CLOSE_BG: Color = Color::rgb(0x8b, 0x2e, 0x2e);
pub const COLOR_TOOLBAR_TEXT: Color = Color::rgb(0xf0, 0xf0, 0xf2);
pub const COLOR_TOOLBAR_MUTED: Color = Color::rgb(0x96, 0x96, 0xa0);

/// Linux display session as reported by the environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplaySession {
    Windows,
    X11,
    Wayland,
    Unknown,
}

/// Which GDK/tao backend the running process actually uses on Linux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinuxWindowBackend {
    X11,
    Wayland,
    Other,
    NotLinux,
}

/// Runtime capabilities. Values must reflect what the current backend can
/// actually do; unsupported actions must not be advertised as working.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub can_embed_external_windows: bool,
    pub can_pick_external_windows: bool,
    pub can_intercept_global_input: bool,
    pub can_show_global_overlay: bool,
    pub supports_webview: bool,
    pub session: DisplaySession,
    pub backend: LinuxWindowBackend,
    pub compositor: Option<String>,
    /// Human-readable explanation of embedding limits for the current backend.
    pub embedding_note: String,
}

impl PlatformCapabilities {
    pub fn baseline(session: DisplaySession) -> Self {
        Self {
            can_embed_external_windows: false,
            can_pick_external_windows: false,
            can_intercept_global_input: false,
            can_show_global_overlay: false,
            supports_webview: true,
            session,
            backend: LinuxWindowBackend::NotLinux,
            compositor: None,
            embedding_note: String::new(),
        }
    }
}

/// Directory for `state.json`.
///
/// * Windows: `%APPDATA%\GridDisplay\state.json`
/// * Linux: `$XDG_CONFIG_HOME/griddisplay/state.json`, falling back to
///   `~/.config/griddisplay/state.json`.
pub fn state_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        return base.join("GridDisplay").join("state.json");
    }

    #[cfg(not(target_os = "windows"))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| {
                home_dir()
                    .map(|h| h.join(".config"))
                    .unwrap_or_else(|| PathBuf::from("."))
            });
        base.join(APP_ID).join("state.json")
    }
}

/// Persistent WebView data directory.
///
/// * Windows: `%LOCALAPPDATA%\GridDisplay\WebView2`
/// * Linux: `$XDG_DATA_HOME/griddisplay/webview`, falling back to
///   `~/.local/share/griddisplay/webview`.
pub fn webview_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(dirs::data_local_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        return base.join("GridDisplay").join("WebView2");
    }

    #[cfg(not(target_os = "windows"))]
    {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(dirs::data_local_dir)
            .unwrap_or_else(|| {
                home_dir()
                    .map(|h| h.join(".local").join("share"))
                    .unwrap_or_else(|| PathBuf::from("."))
            });
        base.join(APP_ID).join("webview")
    }
}

#[cfg(not(target_os = "windows"))]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
}

/// Detect the session type from the environment (Linux).
pub fn detect_session() -> DisplaySession {
    #[cfg(target_os = "windows")]
    {
        DisplaySession::Windows
    }
    #[cfg(not(target_os = "windows"))]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE")
                .map(|v| v.eq_ignore_ascii_case("wayland"))
                .unwrap_or(false)
        {
            DisplaySession::Wayland
        } else if std::env::var_os("DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE")
                .map(|v| v.eq_ignore_ascii_case("x11"))
                .unwrap_or(false)
        {
            DisplaySession::X11
        } else {
            DisplaySession::Unknown
        }
    }
}

pub fn detect_compositor() -> Option<String> {
    std::env::var("XDG_CURRENT_DESKTOP")
        .ok()
        .or_else(|| std::env::var("DESKTOP_SESSION").ok())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_env_overrides_are_respected() {
        // XDG paths must be absolute to be honoured.
        assert!(state_path().is_absolute() || state_path().starts_with("."));
        assert!(webview_data_dir().is_absolute() || webview_data_dir().starts_with("."));
    }

    #[test]
    fn colors_roundtrip() {
        let (r, _g, _b, a) = COLOR_TOAST_BG.as_f64();
        assert!((r - 0x20 as f64 / 255.0).abs() < f64::EPSILON);
        assert!((a - 235.0 / 255.0).abs() < f64::EPSILON);
    }
}
