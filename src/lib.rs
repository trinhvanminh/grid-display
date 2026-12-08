//! Grid Display: tile web pages and desktop applications into a grid.
//!
//! The crate is split into a platform-independent core, shared UI models and
//! native platform runtimes. Only the platform runtimes touch Win32, X11 or
//! GTK APIs; the core is fully unit-testable on any host.

pub mod core;
pub mod platform;
pub mod ui;
pub mod webview;
