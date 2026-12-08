//! Platform-independent description of desired WebView instances.
//!
//! The platform manager owns native `wry::WebView` handles; this module only
//! derives what should exist from the shared scene so both platforms reconcile
//! identically.

use crate::core::cell::CellKind;
use crate::core::events::Scene;
use crate::core::layout::Rect;

#[derive(Clone, Debug, PartialEq)]
pub struct WebCellSpec {
    pub cell: usize,
    pub url: String,
    pub bounds: Rect,
    pub visible: bool,
    pub interactive: bool,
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
        })
        .collect()
}

/// Decide whether a navigation to `loaded` should be preserved instead of
/// recreating the webview because the shared state now records that URL.
pub fn same_url(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('/') == b.trim().trim_end_matches('/')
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
                },
            ],
            zoom: None,
            hover: None,
            input_mode: false,
            overlay_active: false,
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
}
