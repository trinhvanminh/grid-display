//! Platform-independent description of desired WebView instances.
//!
//! The platform manager owns native `wry::WebView` handles; this module only
//! derives what should exist from the shared scene so both platforms reconcile
//! identically.

use crate::core::cell::CellKind;
use crate::core::events::{Scene, ZoomAction};
use crate::core::layout::Rect;

const ZOOM_LEVELS: [f64; 13] = [
    0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];

#[derive(Clone, Debug, PartialEq)]
pub struct WebCellSpec {
    pub cell: usize,
    pub url: String,
    pub bounds: Rect,
    pub visible: bool,
    pub interactive: bool,
    pub profile: String,
    pub zoom_factor: f64,
    pub prevent_logout: bool,
    pub keep_alive_seconds: u32,
}

pub fn web_cells(scene: &Scene) -> Vec<WebCellSpec> {
    scene
        .cells
        .iter()
        .filter(|cell| cell.kind == CellKind::Web && !cell.target.trim().is_empty())
        .map(|cell| WebCellSpec {
            cell: cell.index,
            url: cell.target.clone(),
            bounds: cell.geometry.content,
            visible: cell.visible,
            interactive: scene.input_mode && scene.zoom == Some(cell.index),
            profile: cell.profile.clone(),
            zoom_factor: cell.zoom_factor,
            prevent_logout: cell.prevent_logout,
            keep_alive_seconds: cell.keep_alive_seconds,
        })
        .collect()
}

/// Decide whether a navigation to `loaded` should be preserved instead of
/// recreating the webview because the shared state now records that URL.
pub fn same_url(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('/') == b.trim().trim_end_matches('/')
}

pub fn next_zoom_factor(current: f64, action: ZoomAction) -> f64 {
    let index = ZOOM_LEVELS
        .iter()
        .position(|factor| (*factor - current).abs() < 0.001)
        .unwrap_or(5);
    let next = match action {
        ZoomAction::In => (index + 1).min(ZOOM_LEVELS.len() - 1),
        ZoomAction::Out => index.saturating_sub(1),
        ZoomAction::Reset => 5,
    };
    ZOOM_LEVELS[next]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::events::CellView;
    use crate::core::layout::cell_geometry;

    #[test]
    fn derives_only_web_cells() {
        let scene = Scene {
            area: Rect::new(0.0, 0.0, 100.0, 100.0),
            rows: 1,
            cols: 2,
            cells: vec![
                CellView {
                    index: 0,
                    geometry: cell_geometry(Rect::new(0.0, 0.0, 50.0, 100.0), false),
                    kind: CellKind::Web,
                    target: "https://example.com".into(),
                    title: String::new(),
                    caption: None,
                    status: None,
                    visible: true,
                    profile: String::new(),
                    zoom_factor: 1.0,
                    prevent_logout: false,
                    keep_alive_seconds: 60,
                    args: String::new(),
                    workdir: String::new(),
                    window_title_match: String::new(),
                    attach_running: false,
                    close_on_release: true,
                },
                CellView {
                    index: 1,
                    geometry: cell_geometry(Rect::new(50.0, 0.0, 50.0, 100.0), false),
                    kind: CellKind::Empty,
                    target: String::new(),
                    title: String::new(),
                    caption: None,
                    status: None,
                    visible: true,
                    profile: String::new(),
                    zoom_factor: 1.0,
                    prevent_logout: false,
                    keep_alive_seconds: 60,
                    args: String::new(),
                    workdir: String::new(),
                    window_title_match: String::new(),
                    attach_running: false,
                    close_on_release: true,
                },
            ],
            zoom: None,
            hover: None,
            input_mode: false,
            overlay_active: false,
            toolbar_visible: true,
            fullscreen: false,
            preset_name: "Preset 1".to_string(),
            toast: None,
            scale: 1.0,
        };
        let specs = web_cells(&scene);
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].cell, 0);
        assert!(specs[0].visible);
    }

    #[test]
    fn url_comparison_ignores_trailing_slash_and_space() {
        assert!(same_url("https://a.test/", " https://a.test "));
        assert!(!same_url("https://a.test/a", "https://a.test/b"));
    }

    #[test]
    fn zoom_steps_are_bounded_and_reset_to_default() {
        assert_eq!(next_zoom_factor(1.0, ZoomAction::In), 1.1);
        assert_eq!(next_zoom_factor(1.0, ZoomAction::Out), 0.9);
        assert_eq!(next_zoom_factor(3.0, ZoomAction::In), 3.0);
        assert_eq!(next_zoom_factor(0.5, ZoomAction::Out), 0.5);
        assert_eq!(next_zoom_factor(2.0, ZoomAction::Reset), 1.0);
    }
}
