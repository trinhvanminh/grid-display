//! Platform abstraction boundaries.
//!
//! Shared code never calls Win32/X11/GTK directly. The platform runtimes
//! implement these interfaces with native integrations and report real runtime
//! capabilities.

use std::path::PathBuf;

use anyhow::Result;

use crate::core::config::PlatformCapabilities;
use crate::core::events::{MenuRequest, PromptRequest, Scene};
use crate::core::layout::Rect;

/// Native integration implemented by every platform runtime.
pub trait PlatformBackend {
    /// Capabilities discovered at runtime (not compile-time assumptions).
    fn capabilities(&self) -> PlatformCapabilities;

    /// Reconcile native webviews and embedded/adopted application windows with
    /// the shared scene, then repaint the chrome.
    fn reconcile(&mut self, scene: &Scene) -> Result<()>;

    /// Switch between view mode and input mode for the zoomed cell.
    fn set_input_mode(&mut self, scene: &Scene, cell: Option<usize>, enabled: bool) -> Result<()>;

    /// Move native focus to the content of `cell`.
    fn focus_content(&mut self, scene: &Scene, cell: usize) -> Result<()>;

    /// Show the HTML context menu overlay.
    fn show_menu(&mut self, request: &MenuRequest) -> Result<()>;

    /// Show the HTML text/number prompt overlay.
    fn show_prompt(&mut self, request: &PromptRequest) -> Result<()>;

    /// Destroy the menu/prompt overlay.
    fn close_overlay(&mut self) -> Result<()>;

    /// Open the native executable file picker.
    fn pick_program_file(&mut self) -> Option<PathBuf>;

    /// Start platform window picking. Must report support through
    /// `PlatformCapabilities::can_pick_external_windows` first.
    fn start_window_pick(&mut self, cell: usize) -> Result<()>;

    fn cancel_window_pick(&mut self);

    /// Native/toast overlay notification.
    fn toast(&mut self, text: &str) -> Result<()>;

    /// Release all native resources, processes and inhibitors.
    fn shutdown(&mut self);
}

/// The primary monitor work area used to size the main window. Platforms that
/// do not expose a work area return `None`; the compositor then decides.
pub trait WorkAreaProvider {
    fn work_area(&self) -> Option<Rect>;
}
