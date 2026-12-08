//! Shared, platform-independent application core.

pub mod app;
pub mod cell;
pub mod config;
pub mod events;
pub mod layout;
pub mod persistence;
pub mod state;

pub use app::App;
