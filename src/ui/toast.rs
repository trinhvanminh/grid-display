//! Toast strings and overlay behaviour shared by the platform hosts.

pub use crate::core::config::{
    EMPTY_CELL_HINT, INPUT_MODE_HINT, PICK_WINDOW_HINT, VIEW_MODE_HINT, ZOOM_HINT,
};

pub fn layout_toast(number: u32) -> String {
    format!("Layout {number}")
}

/// Windows shows this in a separate click-through layered window. Linux draws
/// the same box inside the main window (no layer-shell dependency).
pub const TOAST_ANIMATION_MS: u64 = 0;
