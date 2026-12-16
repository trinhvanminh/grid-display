//! Shared chrome renderer.
//!
//! The renderer turns a platform-neutral `Scene` into a display list. Linux
//! paints it with Cairo/Pango; Windows paints it with GDI. This keeps captions,
//! empty-cell hints, hover borders and toasts pixel-consistent across systems.

use crate::core::cell::CellKind;
use crate::core::config::{
    self, CAPTION_TEXT_LEFT, COLOR_BACKGROUND, COLOR_CAPTION, COLOR_CAPTION_TEXT, COLOR_CELL_IDLE,
    COLOR_EMPTY_TEXT, COLOR_ERROR, COLOR_HOVER, INNER_PADDING, PLUS_FONT_SIZE, TOAST_BOTTOM_OFFSET,
    TOOLBAR_HEIGHT, UI_FONT_SIZE,
};
use crate::core::events::{CellView, Scene};
use crate::core::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DrawOp {
    Fill(Rect, crate::core::config::Color),
    Stroke {
        rect: Rect,
        color: crate::core::config::Color,
        width: f64,
    },
    Text {
        rect: Rect,
        text: String,
        color: crate::core::config::Color,
        size: f64,
        align: TextAlign,
        bold: bool,
    },
    /// The platform measures the text and draws the rounded dark box at the
    /// bottom centre of `area`, 56 logical px above the bottom edge.
    Toast {
        text: String,
        area: Rect,
        bottom_offset: f64,
    },
}

pub fn ui_font_family() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "Segoe UI"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "Sans"
    }
}

/// Chrome layers. Native web views always sit above the base layer, so only
/// decoration that must remain visible on top of them belongs to `Overlay`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Base,
    Overlay,
}

/// Build the complete chrome display list for the current scene.
pub fn render(scene: &Scene) -> Vec<DrawOp> {
    let mut ops = render_layer(scene, Layer::Base);
    ops.extend(render_layer(scene, Layer::Overlay));
    ops
}

pub fn render_layer(scene: &Scene, layer: Layer) -> Vec<DrawOp> {
    let mut ops = Vec::new();

    match layer {
        Layer::Base => {
            ops.push(DrawOp::Fill(scene.area, COLOR_BACKGROUND));
            render_toolbar(&mut ops, scene);
            for cell in scene.cells.iter().filter(|cell| cell.visible) {
                render_cell(&mut ops, cell);
            }
        }
        Layer::Overlay => {
            // Hover decoration must stay visible above content web views, so it
            // belongs to the overlay layer rather than the base chrome.
            if scene.zoom.is_none() {
                if let Some(index) = scene.hover {
                    if let Some(cell) = scene.cells.get(index) {
                        if cell.visible {
                            ops.push(DrawOp::Stroke {
                                rect: cell.geometry.border,
                                color: COLOR_HOVER,
                                width: INNER_PADDING,
                            });
                        }
                    }
                }
            }
            if let Some(text) = &scene.toast {
                if !scene.overlay_active {
                    ops.push(DrawOp::Toast {
                        text: text.clone(),
                        area: scene.area,
                        bottom_offset: TOAST_BOTTOM_OFFSET,
                    });
                }
            }
        }
    }

    ops
}

fn render_toolbar(ops: &mut Vec<DrawOp>, scene: &Scene) {
    if !scene.toolbar_visible || scene.area.height < TOOLBAR_HEIGHT {
        return;
    }
    let bar = Rect::new(scene.area.x, scene.area.y, scene.area.width, TOOLBAR_HEIGHT);
    ops.push(DrawOp::Fill(bar, config::COLOR_TOOLBAR_BG));

    let pad = 10.0;
    let btn_w = 30.0;
    let btn_h = 24.0;
    let btn_y = bar.y + (TOOLBAR_HEIGHT - btn_h) / 2.0;
    let right = bar.x + bar.width;

    let mut left_limit = right - pad;
    // Window controls: hide in fullscreen (user request).
    if !scene.fullscreen {
        let close = Rect::new(right - pad - btn_w, btn_y, btn_w, btn_h);
        let hide = Rect::new(close.x - 6.0 - btn_w, btn_y, btn_w, btn_h);
        let min = Rect::new(hide.x - 6.0 - btn_w, btn_y, btn_w, btn_h);
        left_limit = min.x - 8.0;
        ops.push(DrawOp::Fill(close, config::COLOR_TOOLBAR_CLOSE_BG));
        ops.push(DrawOp::Text {
            rect: close,
            text: "X".into(),
            color: config::COLOR_TOOLBAR_TEXT,
            size: 12.0,
            align: TextAlign::Center,
            bold: true,
        });
        ops.push(DrawOp::Fill(hide, config::COLOR_TOOLBAR_BTN_BG));
        ops.push(DrawOp::Text {
            rect: hide,
            text: "H".into(),
            color: config::COLOR_TOOLBAR_TEXT,
            size: 12.0,
            align: TextAlign::Center,
            bold: true,
        });
        ops.push(DrawOp::Fill(min, config::COLOR_TOOLBAR_BTN_BG));
        ops.push(DrawOp::Text {
            rect: min,
            text: "_".into(),
            color: config::COLOR_TOOLBAR_TEXT,
            size: 14.0,
            align: TextAlign::Center,
            bold: true,
        });
    }

    // Left-side title + action buttons.
    let title = format!(
        "{}  {}  {}x{}",
        config::APP_NAME,
        scene.preset_name,
        scene.rows,
        scene.cols
    );
    ops.push(DrawOp::Text {
        rect: Rect::new(bar.x + pad, bar.y, 150.0, TOOLBAR_HEIGHT),
        text: title,
        color: config::COLOR_TOOLBAR_TEXT,
        size: 13.0,
        align: TextAlign::Left,
        bold: true,
    });

    let mut x0 = bar.x + pad + 160.0;
    let labels = [
        ("Preset...", 90.0),
        ("Grid...", 56.0),
        (
            if scene.fullscreen {
                "Windowed"
            } else {
                "Fullscreen"
            },
            84.0,
        ),
        ("Cell menu", 96.0),
    ];
    for (label, w) in labels {
        let r = Rect::new(x0, btn_y, w, btn_h);
        ops.push(DrawOp::Fill(r, config::COLOR_TOOLBAR_BTN_BG));
        ops.push(DrawOp::Text {
            rect: r,
            text: label.into(),
            color: config::COLOR_TOOLBAR_TEXT,
            size: 11.0,
            align: TextAlign::Center,
            bold: false,
        });
        x0 += w + 8.0;
    }

    let hint = "F1 hide bar · F2 input · F11 fullscreen · Ctrl+1~9 presets";
    let hint_x = x0 + 8.0;
    if hint_x < left_limit - 40.0 {
        ops.push(DrawOp::Text {
            rect: Rect::new(
                hint_x,
                bar.y,
                (left_limit - hint_x - 8.0).max(40.0),
                TOOLBAR_HEIGHT,
            ),
            text: hint.into(),
            color: config::COLOR_TOOLBAR_MUTED,
            size: 11.0,
            align: TextAlign::Left,
            bold: false,
        });
    }
}

fn render_cell(ops: &mut Vec<DrawOp>, cell: &CellView) {
    ops.push(DrawOp::Fill(cell.geometry.outer, COLOR_CELL_IDLE));

    if let Some(caption) = &cell.caption {
        if let Some(rect) = cell.geometry.caption {
            ops.push(DrawOp::Fill(rect, COLOR_CAPTION));
            ops.push(DrawOp::Text {
                rect: Rect::new(
                    rect.x + CAPTION_TEXT_LEFT,
                    rect.y,
                    (rect.width - CAPTION_TEXT_LEFT).max(0.0),
                    rect.height,
                ),
                text: caption.clone(),
                color: COLOR_CAPTION_TEXT,
                size: UI_FONT_SIZE,
                align: TextAlign::Left,
                bold: false,
            });
        }
    }

    let content = cell.geometry.content;
    if content.is_empty() {
        return;
    }

    if cell.is_empty() {
        let (cx, cy) = content.center();
        ops.push(DrawOp::Text {
            rect: Rect::new(content.x, cy - 38.0, content.width, 48.0),
            text: "+".into(),
            color: COLOR_EMPTY_TEXT,
            size: PLUS_FONT_SIZE,
            align: TextAlign::Center,
            bold: false,
        });
        ops.push(DrawOp::Text {
            rect: Rect::new(
                content.x + 8.0,
                cy + 22.0,
                (content.width - 16.0).max(0.0),
                20.0,
            ),
            text: crate::core::config::EMPTY_CELL_HINT.into(),
            color: COLOR_EMPTY_TEXT,
            size: UI_FONT_SIZE,
            align: TextAlign::Center,
            bold: false,
        });
        let _ = cx;
        return;
    }

    if let Some(status) = &cell.status {
        let (_, cy) = content.center();
        let label = cell.display_label();
        if !label.is_empty() {
            ops.push(DrawOp::Text {
                rect: Rect::new(
                    content.x + 8.0,
                    cy - 34.0,
                    (content.width - 16.0).max(0.0),
                    22.0,
                ),
                text: label,
                color: COLOR_CAPTION_TEXT,
                size: 14.0,
                align: TextAlign::Center,
                bold: true,
            });
        }
        let color = if status.starts_with("Failed:") {
            COLOR_ERROR
        } else {
            COLOR_EMPTY_TEXT
        };
        let mut line_y = cy - 4.0;
        for line in status.lines().take(6) {
            ops.push(DrawOp::Text {
                rect: Rect::new(
                    content.x + 8.0,
                    line_y,
                    (content.width - 16.0).max(0.0),
                    20.0,
                ),
                text: line.to_string(),
                color,
                size: UI_FONT_SIZE,
                align: TextAlign::Center,
                bold: false,
            });
            line_y += 18.0;
        }
        if cell.kind == CellKind::Program {
            ops.push(DrawOp::Text {
                rect: Rect::new(
                    content.x + 8.0,
                    line_y + 6.0,
                    (content.width - 16.0).max(0.0),
                    20.0,
                ),
                text: "Right-click for options".into(),
                color: COLOR_EMPTY_TEXT,
                size: UI_FONT_SIZE,
                align: TextAlign::Center,
                bold: false,
            });
        }
    }
}

/// Asset-independent HTML/CSS helpers shared by the menu and prompt overlays.
pub mod html {
    pub fn document(title: &str, style: &str, body: &str, script: &str) -> String {
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
             <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
             <style>\
             :root{{color-scheme:dark;}}\
             html,body{{margin:0;padding:0;width:100%;height:100%;background:transparent;overflow:hidden;}}\
             body{{font-family:'Segoe UI','Noto Sans','DejaVu Sans',system-ui,sans-serif;}}\
             {style}\
             </style></head><body>{body}<script>{script}</script></body></html>"
        )
    }

    pub fn escape(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#39;")
    }

    pub fn json_string(text: &str) -> String {
        serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::DisplaySession;
    use crate::core::layout::compute_grid;
    use crate::core::state::AppState;

    fn scene_with_cell(kind: &str, caption: Option<&str>) -> Scene {
        let mut state = AppState::default();
        state.cell_mut(0).unwrap().kind = kind.into();
        state.cell_mut(0).unwrap().target = "https://example.com".into();
        state.cell_mut(0).unwrap().title = caption.unwrap_or("").into();
        let layout = state.current_layout();
        let captions: Vec<bool> = layout.cells.iter().map(|c| c.caption().is_some()).collect();
        let geometry = compute_grid(
            Rect::new(0.0, 0.0, 1000.0, 600.0),
            layout.rows,
            layout.cols,
            &captions,
        );
        let cells = layout
            .cells
            .iter()
            .enumerate()
            .map(|(index, cell)| CellView {
                index,
                geometry: geometry[index],
                kind: cell.kind(),
                target: cell.target.clone(),
                title: cell.title.clone(),
                caption: cell.caption().map(str::to_string),
                status: None,
                visible: true,
                profile: cell.profile.clone(),
                zoom_factor: cell.zoom_factor,
                prevent_logout: cell.prevent_logout,
                keep_alive_seconds: cell.keep_alive_seconds,
                args: cell.args.clone(),
                workdir: cell.workdir.clone(),
                window_title_match: cell.window_title_match.clone(),
                attach_running: cell.attach_running,
                close_on_release: cell.close_on_release,
            })
            .collect();
        Scene {
            area: Rect::new(0.0, 0.0, 1000.0, 600.0),
            rows: layout.rows,
            cols: layout.cols,
            cells,
            zoom: None,
            hover: None,
            input_mode: false,
            overlay_active: false,
            toolbar_visible: true,
            fullscreen: false,
            preset_name: "Preset 1".to_string(),
            toast: None,
            scale: 1.0,
        }
    }

    #[test]
    fn empty_cells_render_plus_and_hint() {
        let scene = scene_with_cell("", None);
        let ops = render(&scene);
        assert!(ops
            .iter()
            .any(|op| matches!(op, DrawOp::Text { text, .. } if text == "+")));
        assert!(ops
            .iter()
            .any(|op| matches!(op, DrawOp::Text { text, .. } if text.contains("Right-click"))));
        let _ = DisplaySession::Windows;
    }

    #[test]
    fn captions_are_rendered_when_present() {
        let scene = scene_with_cell("web", Some("Work"));
        let ops = render(&scene);
        assert!(ops
            .iter()
            .any(|op| matches!(op, DrawOp::Text { text, .. } if text == "Work")));
    }

    #[test]
    fn hover_border_is_drawn_only_when_not_zoomed() {
        let mut scene = scene_with_cell("web", None);
        scene.hover = Some(0);
        let ops = render(&scene);
        assert!(ops.iter().any(|op| matches!(op, DrawOp::Stroke { .. })));
        scene.zoom = Some(0);
        let ops = render(&scene);
        assert!(!ops.iter().any(|op| matches!(op, DrawOp::Stroke { .. })));
    }

    #[test]
    fn toast_is_suppressed_under_overlay() {
        let mut scene = scene_with_cell("web", None);
        scene.toast = Some("Hi".into());
        assert!(render(&scene)
            .iter()
            .any(|op| matches!(op, DrawOp::Toast { .. })));
        scene.overlay_active = true;
        assert!(!render(&scene)
            .iter()
            .any(|op| matches!(op, DrawOp::Toast { .. })));
    }
}
