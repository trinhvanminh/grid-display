//! Automatic feature smoke tests.
//!
//! These exercise the platform-independent controller as a scripted scenario,
//! covering the same flows the UI exposes: web cells, zoom, F2 input mode,
//! context menu actions, prompts, layout switching, and persistence.

use grid_display::core::cell::CellKind;
use grid_display::core::config::{self, DisplaySession, PlatformCapabilities};
use grid_display::core::events::{
    AppEvent, Effect, Key, MenuCommand, MouseButton, OverlayKind, PromptKind,
};
use grid_display::core::persistence::Persistence;
use grid_display::core::state::AppState;
use grid_display::core::App;

fn test_app() -> (App, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let persistence = Persistence::new(dir.path().join("state.json"));
    let caps = PlatformCapabilities::baseline(DisplaySession::X11);
    let mut app = App::new(AppState::default(), Vec::new(), persistence, caps);
    // Simulate a 1000x600 window at scale 1.0.
    app.handle(AppEvent::Resized {
        width: 1000.0,
        height: 600.0,
        scale: 1.0,
    });
    (app, dir)
}

fn has_scene(effects: &[Effect]) -> bool {
    effects.iter().any(|e| matches!(e, Effect::Scene(_)))
}

fn has_effect<F: Fn(&Effect) -> bool>(effects: &[Effect], f: F) -> bool {
    effects.iter().any(f)
}

/// Right-click the centre of a cell using the current scene geometry.
fn right_click_cell(app: &mut App, index: usize) -> Vec<Effect> {
    let (x, y) = {
        let scene = app.scene();
        let cell = scene
            .cells
            .iter()
            .find(|c| c.index == index)
            .expect("cell exists");
        cell.geometry.outer.center()
    };
    app.handle(AppEvent::PointerPressed {
        x,
        y,
        button: MouseButton::Right,
    })
}

#[test]
fn website_first_then_zoom_f2_input_mode_and_browser_interaction_guards() {
    let (mut app, _dir) = test_app();

    // 1) Website first: add a web address via context menu + prompt.
    // Right-click cell 0 (top-left quadrant) to open menu.
    let effects = app.handle(AppEvent::PointerPressed {
        x: 100.0,
        y: 100.0,
        button: MouseButton::Right,
    });
    assert!(has_effect(&effects, |e| matches!(e, Effect::ShowMenu(_))));
    assert_eq!(app.runtime.overlay, Some(OverlayKind::Menu));

    // Choose "Set web address...".
    let effects = app.handle(AppEvent::MenuCommand(MenuCommand::SetWebAddress));
    assert!(has_effect(&effects, |e| matches!(e, Effect::ShowPrompt(_))));
    assert!(matches!(
        app.runtime.overlay,
        Some(OverlayKind::Prompt(PromptKind::WebAddress))
    ));

    // Enter a bare domain (should normalize to https://).
    let effects = app.handle(AppEvent::PromptResult {
        accepted: true,
        values: vec!["example.com".into()],
    });
    assert!(has_effect(&effects, |e| matches!(e, Effect::CloseOverlay)));
    assert!(has_scene(&effects));
    let cell = app.state.cell(0).expect("cell 0");
    assert_eq!(cell.kind(), CellKind::Web);
    assert_eq!(cell.target, "https://example.com");

    // Scene should contain the web cell.
    let scene = app.scene();
    let web = scene.cells.iter().find(|c| c.index == 0).unwrap();
    assert_eq!(web.kind, CellKind::Web);
    assert_eq!(web.target, "https://example.com");
    assert!(web.visible);

    // 2) Zoom in by left-clicking the web cell.
    let effects = app.handle(AppEvent::PointerPressed {
        x: 100.0,
        y: 100.0,
        button: MouseButton::Left,
    });
    assert_eq!(app.runtime.zoom, Some(0));
    assert!(!app.runtime.input_mode);
    assert!(has_effect(&effects, |e| matches!(e, Effect::FocusMain)));
    let scene = app.scene();
    assert_eq!(scene.zoom, Some(0));
    assert!(!scene.input_mode);
    // Only the zoomed cell is visible; others hidden.
    assert!(scene.cells[0].visible);
    assert!(scene.cells.iter().skip(1).all(|c| !c.visible));
    // Caption is hidden while zoomed.
    assert_eq!(scene.cells[0].caption, None);

    // 3) F2 toggles input mode ON (browser feature: keyboard/mouse go to content).
    let effects = app.handle(AppEvent::Key {
        key: Key::F2,
        ctrl: false,
        alt: false,
        repeat: false,
    });
    assert!(app.runtime.input_mode);
    assert!(has_effect(&effects, |e| matches!(
        e,
        Effect::FocusContent {
            cell: 0,
            input: true
        }
    )));
    let scene = app.scene();
    assert!(scene.input_mode);
    assert_eq!(scene.zoom, Some(0));

    // While in input mode, pointer events must NOT be handled by the controller
    // (they should pass through to the webview/browser). Hover/pointer presses
    // are ignored.
    let effects = app.handle(AppEvent::PointerMoved { x: 900.0, y: 500.0 });
    assert!(effects.is_empty(), "pointer move ignored in input mode");
    let effects = app.handle(AppEvent::PointerPressed {
        x: 900.0,
        y: 500.0,
        button: MouseButton::Left,
    });
    assert!(effects.is_empty(), "pointer press ignored in input mode");
    assert_eq!(app.runtime.zoom, Some(0), "zoom must remain active");

    // Right-click in input mode must pass through to the browser, so the app
    // must not open its own context menu (the native web context menu handles it).
    let effects = app.handle(AppEvent::PointerPressed {
        x: 900.0,
        y: 500.0,
        button: MouseButton::Right,
    });
    assert!(
        effects.is_empty(),
        "right click ignored by controller in input mode"
    );
    assert!(
        app.runtime.overlay.is_none(),
        "app context menu must not open in input mode"
    );

    // Escape must NOT exit zoom while in input mode (browser gets Esc).
    let effects = app.handle(AppEvent::Key {
        key: Key::Escape,
        ctrl: false,
        alt: false,
        repeat: false,
    });
    assert!(effects.is_empty());
    assert_eq!(app.runtime.zoom, Some(0));
    assert!(app.runtime.input_mode);

    // 4) F2 toggles input mode OFF (back to view mode).
    let effects = app.handle(AppEvent::Key {
        key: Key::F2,
        ctrl: false,
        alt: false,
        repeat: false,
    });
    assert!(!app.runtime.input_mode);
    assert!(has_effect(&effects, |e| matches!(e, Effect::FocusMain)));
    assert!(has_scene(&effects));

    // 5) Escape exits zoom (back to grid view).
    let effects = app.handle(AppEvent::Key {
        key: Key::Escape,
        ctrl: false,
        alt: false,
        repeat: false,
    });
    assert_eq!(app.runtime.zoom, None);
    assert!(!app.runtime.input_mode);
    assert!(has_effect(&effects, |e| matches!(e, Effect::FocusMain)));
    let scene = app.scene();
    assert_eq!(scene.zoom, None);
    assert!(scene.cells.iter().all(|c| c.visible));
}

#[test]
fn zoom_click_toggles_out_and_right_click_menu_works_while_zoomed() {
    let (mut app, _dir) = test_app();
    app.state.cell_mut(0).unwrap().kind = "web".into();
    app.state.cell_mut(0).unwrap().target = "https://example.com".into();

    // Zoom in.
    app.handle(AppEvent::PointerPressed {
        x: 100.0,
        y: 100.0,
        button: MouseButton::Left,
    });
    assert_eq!(app.runtime.zoom, Some(0));

    // Left click while zoomed (view mode) exits zoom.
    let effects = app.handle(AppEvent::PointerPressed {
        x: 500.0,
        y: 300.0,
        button: MouseButton::Left,
    });
    assert_eq!(app.runtime.zoom, None);
    assert!(has_scene(&effects));

    // Zoom in again.
    app.handle(AppEvent::PointerPressed {
        x: 100.0,
        y: 100.0,
        button: MouseButton::Left,
    });
    assert_eq!(app.runtime.zoom, Some(0));

    // Right click while zoomed opens menu for the zoomed cell.
    let effects = app.handle(AppEvent::PointerPressed {
        x: 500.0,
        y: 300.0,
        button: MouseButton::Right,
    });
    assert!(has_effect(
        &effects,
        |e| matches!(e, Effect::ShowMenu(r) if r.cell == 0)
    ));
    assert_eq!(app.runtime.overlay, Some(OverlayKind::Menu));
}

#[test]
fn context_menu_set_name_clear_and_grid_size() {
    let (mut app, _dir) = test_app();
    // Prepare a web cell.
    app.state.cell_mut(1).unwrap().kind = "web".into();
    app.state.cell_mut(1).unwrap().target = "https://example.com".into();

    // Open menu on cell 1 (top-right quadrant).
    right_click_cell(&mut app, 1);
    assert_eq!(app.runtime.overlay, Some(OverlayKind::Menu));

    // Set name.
    app.handle(AppEvent::MenuCommand(MenuCommand::SetName));
    assert!(matches!(
        app.runtime.overlay,
        Some(OverlayKind::Prompt(PromptKind::Name))
    ));
    app.handle(AppEvent::PromptResult {
        accepted: true,
        values: vec!["Dashboard".into()],
    });
    assert_eq!(app.state.cell(1).unwrap().title, "Dashboard");
    assert_eq!(app.state.cell(1).unwrap().caption(), Some("Dashboard"));

    // Scene shows caption.
    let scene = app.scene();
    let cell = scene.cells.iter().find(|c| c.index == 1).unwrap();
    assert_eq!(cell.caption.as_deref(), Some("Dashboard"));

    // Clear name via prompt (empty string removes caption).
    right_click_cell(&mut app, 1);
    app.handle(AppEvent::MenuCommand(MenuCommand::SetName));
    app.handle(AppEvent::PromptResult {
        accepted: true,
        values: vec!["   ".into()],
    });
    assert_eq!(app.state.cell(1).unwrap().caption(), None);

    // Grid size change.
    right_click_cell(&mut app, 1);
    app.handle(AppEvent::MenuCommand(MenuCommand::GridSize));
    assert!(matches!(
        app.runtime.overlay,
        Some(OverlayKind::Prompt(PromptKind::GridSize))
    ));
    let effects = app.handle(AppEvent::PromptResult {
        accepted: true,
        values: vec!["3".into(), "4".into()],
    });
    assert!(has_scene(&effects));
    let layout = app.state.current_layout();
    assert_eq!((layout.rows, layout.cols), (3, 4));
    assert_eq!(layout.cells.len(), 12);
    // Existing cell preserved after resize.
    assert_eq!(app.state.cell(1).unwrap().target, "https://example.com");

    // Clear cell.
    right_click_cell(&mut app, 1);
    let effects = app.handle(AppEvent::MenuCommand(MenuCommand::ClearCell));
    assert!(has_effect(&effects, |e| matches!(
        e,
        Effect::ResetCell { cell: 1 }
    )));
    assert!(app.state.cell(1).unwrap().is_empty());
}

#[test]
fn layout_switching_ctrl_digits_and_persistence() {
    let (mut app, dir) = test_app();
    app.state.cell_mut(0).unwrap().kind = "web".into();
    app.state.cell_mut(0).unwrap().target = "https://one.example".into();
    app.persist_now();

    // Switch to layout 2.
    let effects = app.handle(AppEvent::Key {
        key: Key::Digit(2),
        ctrl: true,
        alt: false,
        repeat: false,
    });
    assert_eq!(app.state.current, 2);
    assert!(has_effect(&effects, |e| matches!(e, Effect::ResetContent)));
    assert!(
        app.state.cell(0).unwrap().is_empty(),
        "layout 2 starts empty"
    );

    // Add something in layout 2.
    app.state.cell_mut(0).unwrap().kind = "web".into();
    app.state.cell_mut(0).unwrap().target = "https://two.example".into();
    app.persist_now();

    // Switch back to layout 1.
    app.handle(AppEvent::Key {
        key: Key::Digit(1),
        ctrl: true,
        alt: false,
        repeat: false,
    });
    assert_eq!(app.state.cell(0).unwrap().target, "https://one.example");

    // Reload from disk to confirm persistence.
    let persistence = Persistence::new(dir.path().join("state.json"));
    let loaded = persistence.load();
    assert!(loaded.warnings.is_empty());
    assert_eq!(
        loaded.state.layout(1).unwrap().cells[0].target,
        "https://one.example"
    );
    assert_eq!(
        loaded.state.layout(2).unwrap().cells[0].target,
        "https://two.example"
    );
}

#[test]
fn web_navigation_persists_url_for_web_cells_only() {
    let (mut app, _dir) = test_app();
    app.state.cell_mut(0).unwrap().kind = "web".into();
    app.state.cell_mut(0).unwrap().target = "https://example.com".into();

    // Navigation update (simulates webview page change).
    let effects = app.handle(AppEvent::WebNavigated {
        cell: 0,
        url: "https://example.com/dashboard".into(),
    });
    assert!(has_scene(&effects));
    assert_eq!(
        app.state.cell(0).unwrap().target,
        "https://example.com/dashboard"
    );

    // Non-web cell should not be updated.
    app.state.cell_mut(1).unwrap().kind = "app".into();
    app.state.cell_mut(1).unwrap().target = "/usr/bin/true".into();
    let effects = app.handle(AppEvent::WebNavigated {
        cell: 1,
        url: "https://should-not-apply.example".into(),
    });
    assert!(effects.is_empty());
    assert_eq!(app.state.cell(1).unwrap().target, "/usr/bin/true");
}

#[test]
fn overlay_cancel_and_escape_behaviors() {
    let (mut app, _dir) = test_app();

    // Open menu then cancel via OverlayCancelled.
    app.handle(AppEvent::PointerPressed {
        x: 100.0,
        y: 100.0,
        button: MouseButton::Right,
    });
    assert!(app.runtime.overlay.is_some());
    let effects = app.handle(AppEvent::OverlayCancelled);
    assert!(has_effect(&effects, |e| matches!(e, Effect::CloseOverlay)));
    assert!(app.runtime.overlay.is_none());

    // Open prompt then cancel via PromptResult(accepted=false).
    app.handle(AppEvent::PointerPressed {
        x: 100.0,
        y: 100.0,
        button: MouseButton::Right,
    });
    app.handle(AppEvent::MenuCommand(MenuCommand::SetWebAddress));
    assert!(matches!(
        app.runtime.overlay,
        Some(OverlayKind::Prompt(PromptKind::WebAddress))
    ));
    let effects = app.handle(AppEvent::PromptResult {
        accepted: false,
        values: vec![],
    });
    assert!(has_effect(&effects, |e| matches!(e, Effect::CloseOverlay)));
    assert!(app.runtime.overlay.is_none());
    // Cell remains unchanged.
    assert!(app.state.cell(0).unwrap().is_empty());
}

#[test]
fn f2_does_nothing_when_not_zoomed() {
    let (mut app, _dir) = test_app();
    let effects = app.handle(AppEvent::Key {
        key: Key::F2,
        ctrl: false,
        alt: false,
        repeat: false,
    });
    assert!(effects.is_empty());
    assert!(!app.runtime.input_mode);
    assert_eq!(app.runtime.zoom, None);
}

#[test]
fn browser_webviews_receive_input_only_in_input_mode() {
    use grid_display::webview::manager::web_cells;

    let (mut app, _dir) = test_app();
    app.state.cell_mut(0).unwrap().kind = "web".into();
    app.state.cell_mut(0).unwrap().target = "https://one.example".into();
    app.state.cell_mut(1).unwrap().kind = "web".into();
    app.state.cell_mut(1).unwrap().target = "https://two.example".into();
    app.state.cell_mut(2).unwrap().kind = "web".into();
    app.state.cell_mut(2).unwrap().target = "https://three.example".into();

    // Grid view: both visible, neither interactive.
    let specs = web_cells(&app.scene());
    assert_eq!(specs.len(), 3);
    assert!(specs.iter().all(|s| s.visible && !s.interactive));

    // Zoom a web cell: only that view is visible, still not interactive.
    app.runtime.zoom = Some(1);
    let specs = web_cells(&app.scene());
    let zoomed = specs.iter().find(|s| s.cell == 1).unwrap();
    assert!(zoomed.visible);
    assert!(!zoomed.interactive, "view mode must not forward input");
    assert_eq!(specs.iter().filter(|s| s.visible).count(), 1);
    assert!(specs.iter().filter(|s| s.cell != 1).all(|s| !s.visible));

    // Enter input mode: the zoomed browser view becomes interactive, others stay hidden.
    app.runtime.input_mode = true;
    let specs = web_cells(&app.scene());
    let zoomed = specs.iter().find(|s| s.cell == 1).unwrap();
    assert!(zoomed.visible);
    assert!(zoomed.interactive, "input mode forwards input to browser");
    assert!(specs
        .iter()
        .filter(|s| s.cell != 1)
        .all(|s| !s.visible && !s.interactive));

    // Leave input mode: browser stops receiving input.
    app.runtime.input_mode = false;
    let specs = web_cells(&app.scene());
    assert!(specs.iter().all(|s| !s.interactive));
    assert_eq!(specs.iter().filter(|s| s.visible).count(), 1);
}

#[test]
fn window_pick_flow_and_capability_gate() {
    let (mut app, _dir) = test_app();
    // X11 baseline caps in our helper: can_pick_external_windows defaults false in baseline.
    // Make it explicit.
    app.capabilities = PlatformCapabilities {
        can_pick_external_windows: true,
        can_embed_external_windows: true,
        ..PlatformCapabilities::baseline(DisplaySession::X11)
    };

    // Open menu and pick window.
    app.handle(AppEvent::PointerPressed {
        x: 100.0,
        y: 100.0,
        button: MouseButton::Right,
    });
    let effects = app.handle(AppEvent::MenuCommand(MenuCommand::PickWindow));
    assert!(has_effect(&effects, |e| matches!(
        e,
        Effect::StartWindowPick { cell: 0 }
    )));
    assert_eq!(app.runtime.picking, Some(0));

    // Simulate a picked window.
    let effects = app.handle(AppEvent::WindowPicked {
        target: "0x1234".into(),
        title: "My Window".into(),
    });
    assert!(has_scene(&effects));
    let cell = app.state.cell(0).unwrap();
    assert_eq!(cell.kind(), CellKind::Program);
    assert_eq!(cell.target, "0x1234");
    assert_eq!(cell.title, "My Window");
    assert_eq!(app.runtime.picking, None);

    // When picking is unsupported, menu should disable pick and command should show toast.
    let mut caps = PlatformCapabilities::baseline(DisplaySession::Wayland);
    caps.can_pick_external_windows = false;
    app.capabilities = caps;
    app.handle(AppEvent::PointerPressed {
        x: 100.0,
        y: 100.0,
        button: MouseButton::Right,
    });
    // Force command (as if UI sent it) - should be gated.
    let effects = app.handle(AppEvent::MenuCommand(MenuCommand::PickWindow));
    assert!(has_effect(&effects, |e| matches!(e, Effect::CloseOverlay)));
    assert!(!has_effect(&effects, |e| matches!(
        e,
        Effect::StartWindowPick { .. }
    )));
    // Toast should mention unsupported.
    let toast = app
        .runtime
        .toast
        .as_ref()
        .map(|(t, _)| t.as_str())
        .unwrap_or("");
    assert!(toast.to_lowercase().contains("not supported"));
}

#[test]
fn all_nine_layouts_are_created_on_demand() {
    let (mut app, _dir) = test_app();
    for n in 1..=9u32 {
        let effects = app.handle(AppEvent::Key {
            key: Key::Digit(n),
            ctrl: true,
            alt: false,
            repeat: false,
        });
        assert_eq!(app.state.current, n);
        assert!(has_scene(&effects));
        let layout = app.state.layout(n).expect("layout exists");
        assert_eq!((layout.rows, layout.cols), (2, 2));
        assert_eq!(layout.cells.len(), 4);
    }
    // Out-of-range digit 0 is ignored.
    let effects = app.handle(AppEvent::Key {
        key: Key::Digit(0),
        ctrl: true,
        alt: false,
        repeat: false,
    });
    assert!(effects.is_empty());
    assert_eq!(app.state.current, 9);
}

#[test]
fn set_program_opens_file_picker_and_program_selected_fills_cell() {
    let (mut app, _dir) = test_app();
    // Set program relies on embedding, so it is only available when the
    // backend can embed external windows (X11/XWayland, Windows).
    app.capabilities.can_embed_external_windows = true;
    right_click_cell(&mut app, 2);
    let effects = app.handle(AppEvent::MenuCommand(MenuCommand::SetProgram));
    assert!(has_effect(&effects, |e| matches!(
        e,
        Effect::OpenFilePicker { cell: 2 }
    )));
    assert!(has_effect(&effects, |e| matches!(e, Effect::CloseOverlay)));

    let effects = app.handle(AppEvent::ProgramSelected {
        path: "/usr/bin/firefox".into(),
        title: "Firefox".into(),
    });
    assert!(has_scene(&effects));
    let cell = app.state.cell(2).unwrap();
    assert_eq!(cell.kind(), CellKind::Program);
    assert_eq!(cell.target, "/usr/bin/firefox");
    assert_eq!(cell.title, "Firefox");
}

#[test]
fn exit_menu_command_persists_content_and_requests_quit() {
    let (mut app, dir) = test_app();
    app.state.cell_mut(0).unwrap().kind = "web".into();
    app.state.cell_mut(0).unwrap().target = "https://exit.example".into();
    right_click_cell(&mut app, 0);
    let effects = app.handle(AppEvent::MenuCommand(MenuCommand::Exit));
    assert!(has_effect(&effects, |e| matches!(e, Effect::ResetContent)));
    assert!(has_effect(&effects, |e| matches!(e, Effect::Quit)));

    let loaded = Persistence::new(dir.path().join("state.json")).load();
    assert_eq!(loaded.state.cell(0).unwrap().target, "https://exit.example");
}

#[test]
fn invalid_web_address_shows_error_toast_and_keeps_cell() {
    let (mut app, _dir) = test_app();
    right_click_cell(&mut app, 0);
    app.handle(AppEvent::MenuCommand(MenuCommand::SetWebAddress));
    let effects = app.handle(AppEvent::PromptResult {
        accepted: true,
        values: vec!["   ".into()],
    });
    assert!(has_scene(&effects));
    assert!(app.state.cell(0).unwrap().is_empty());
    let toast = app.runtime.toast_active().unwrap_or("");
    assert!(toast.starts_with("Failed:"), "toast was {toast:?}");
}

#[test]
fn toast_expires_on_tick_and_focus_loss_clears_hover() {
    use std::time::{Duration, Instant};

    let (mut app, _dir) = test_app();
    app.toast("hello");
    assert_eq!(app.scene().toast.as_deref(), Some("hello"));

    // Backdate the toast past its lifetime and tick.
    app.runtime.toast = Some((
        "hello".into(),
        Instant::now() - config::TOAST_DURATION - Duration::from_millis(1),
    ));
    let effects = app.handle(AppEvent::Tick);
    assert!(has_scene(&effects));
    assert!(app.runtime.toast.is_none());
    assert!(app.scene().toast.is_none());

    // Hover is cleared when focus is lost, but an open overlay is left alone.
    // y=60 avoids the top toolbar area.
    app.handle(AppEvent::PointerMoved { x: 10.0, y: 60.0 });
    assert_eq!(app.runtime.hover, Some(0));
    app.handle(AppEvent::FocusLost);
    assert_eq!(app.runtime.hover, None);

    app.runtime.hover = Some(0);
    app.runtime.overlay = Some(OverlayKind::Menu);
    app.handle(AppEvent::FocusLost);
    assert_eq!(app.runtime.hover, None);
    assert_eq!(app.runtime.overlay, Some(OverlayKind::Menu));
}

#[test]
fn startup_effects_show_scene_and_empty_hint_or_warning() {
    let (mut app, _dir) = test_app();
    let effects = app.startup_effects();
    assert!(has_scene(&effects));
    assert!(has_effect(
        &effects,
        |e| matches!(e, Effect::Toast(t) if t == config::EMPTY_CELL_HINT)
    ));

    let dir = tempfile::tempdir().unwrap();
    let persistence = Persistence::new(dir.path().join("state.json"));
    let mut warned = App::new(
        AppState::default(),
        vec!["Saved state was corrupt".into()],
        persistence,
        PlatformCapabilities::baseline(DisplaySession::X11),
    );
    let effects = warned.startup_effects();
    assert!(has_effect(&effects, |e| matches!(
        e,
        Effect::Toast(t) if t.contains("corrupt")
    )));
}
