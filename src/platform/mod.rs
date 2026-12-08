//! Native platform runtimes.
//!
//! The shared core never talks to Win32, X11 or GTK directly. Each platform
//! module creates the main window, applies the effects produced by
//! [`crate::core::App`] and reports its real runtime capabilities.

pub mod traits;

#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(target_os = "windows")]
pub mod windows;

use anyhow::Result;

/// Run Grid Display using the native backend for the current platform.
pub fn run() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        linux::run()
    }
    #[cfg(target_os = "windows")]
    {
        windows::run()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        anyhow::bail!("Grid Display supports Windows and Linux only")
    }
}
