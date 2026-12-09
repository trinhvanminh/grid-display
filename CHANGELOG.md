# Changelog

All notable changes to Grid Display are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Linux web pages support browser-style zoom in input mode: `Ctrl` + `+`/`-`,
  `Ctrl` + `0`, `Ctrl` + scroll, and Zoom In / Zoom Out / Reset Zoom entries in
  the WebKit context menu.
- Integration tests in `tests/feature_smoke.rs` covering website setup, zoom,
  F2 input mode, context-menu commands, layouts, persistence and startup flows.
- `scripts/smoke-gui.sh`, an opt-in X11/XWayland smoke test driven by `xdotool`
  that verifies live WebKitGTK input, page zoom and menu behavior. `--headless`
  runs it inside Xvfb without taking over the desktop.
- CI now runs the full test suite on `windows-latest`, and the on-demand
  `Windows build` workflow produces a downloadable `.exe` for manual testing
  without uploading artifacts from every CI run.

### Fixed

- Windows release builds are now a GUI subsystem executable, so launching the
  app no longer opens a black console window. Debug builds keep the console for
  logs. CI verifies the release executable's subsystem is GUI.
- Because release builds have no console, a fatal startup error or panic now
  shows a native Windows message box instead of failing silently.
- Pointer and scroll input now reach the zoomed web page in `F2` input mode on
  Linux. The capture layer previously kept its input region even when marked
  pass-through, so it swallowed events meant for the web view.

## [0.1.0] - 2026-12-09

Initial release.

### Added

- Borderless, work-area-sized grid window with high-DPI and monitor/scale
  handling on Windows and Linux.
- Configurable 1–6 row/column layouts, defaulting to 2×2, with nine switchable
  layouts (`Ctrl+1`…`Ctrl+9`).
- Web cells backed by a persistent WebView2 profile on Windows and a persistent
  WebKitGTK profile on Linux, with URL normalization and navigation tracking.
- Program cells with real Win32 window embedding on Windows, best-effort X11
  embedding on Linux, and honest Niri/Wayland compositor targeting.
- Click-to-zoom, `F2` input mode, `Esc` behavior, hover border, captions and
  empty-cell hints using the specified colors and metrics.
- In-window dark context menu and prompts on both platforms.
- Windows window picking with a global mouse hook, UWP rejection and a
  click-through picking tip; Linux X11 picking and Niri `pick-window`.
- Bottom-center toast overlay with auto-hide.
- JSON state persistence with corrupt-state recovery, atomic writes and no
  persisted native handles.
- Session-scoped sleep/idle inhibition using `SetThreadExecutionState` on
  Windows and `systemd-inhibit` on Linux.
- Windows Inno Setup installer script and Linux desktop entry.
- Unit tests for layout, state, persistence, menu, prompt and renderer logic.

### Platform notes

- Linux Wayland does not permit embedding another application's surface; this
  is reported honestly rather than faked.
- The Windows backend is compile-verified only in the original development
  environment. See `docs/DEVELOPMENT.md` for the runtime test matrix that must
  be completed on Windows.
- No code-signing certificate is configured. Release artifacts are unsigned.
