//! Windows runtime (Tao + WebView2 + Win32).
//!
//! The main window paints its chrome with GDI. Web content is hosted in
//! WebView2 child windows, external applications are embedded with
//! `SetParent`, decoration that must float above native children is drawn in a
//! click-through layered window, and global hotkeys are observed with a
//! low-level keyboard hook.

mod chrome;
mod hotkeys;
mod overlay;
mod pick;
mod power;
mod programs;
mod runtime;
mod webviews;
mod window;

use anyhow::Result;

use crate::core::config::{DisplaySession, LinuxWindowBackend, PlatformCapabilities};

pub fn run() -> Result<()> {
    runtime::run()
}

/// Capabilities of the Win32 backend. Global input and picking are downgraded
/// by the runtime if the corresponding hooks cannot be installed.
pub(crate) fn config_capabilities() -> PlatformCapabilities {
    let mut caps = PlatformCapabilities::baseline(DisplaySession::Windows);
    caps.backend = LinuxWindowBackend::NotLinux;
    caps.supports_webview = true;
    caps.can_embed_external_windows = true;
    caps.can_pick_external_windows = true;
    caps.can_intercept_global_input = true;
    caps.can_show_global_overlay = true;
    caps.embedding_note =
        "Windows can embed most classic Win32 windows; Store apps hosted by ApplicationFrameHost.exe cannot."
            .into();
    caps
}
