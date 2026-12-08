//! Linux runtime (GTK 3 + WebKitGTK + Tao).
//!
//! Native Wayland cannot embed other applications. On X11 (or XWayland) the
//! runtime offers best-effort reparenting; on Niri it uses compositor IPC to
//! pick and focus external windows and is explicit that they stay
//! compositor-managed.

mod niri;
mod pick;
mod power;
mod runtime;
mod webviews;
mod window;
mod x11;

use anyhow::Result;

pub fn run() -> Result<()> {
    runtime::run()
}
