# Changelog

All notable changes to Grid Display are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0] - 2026-12-16

### Added

- Port minary cell options, presets and toolbar shell on Windows

- *(linux)* Keep parity with toolbar keys and keep-alive ticks


### Fixed

- *(windows)* Avoid full repaint on hover updates

- *(windows)* Paint final scene immediately at startup

- *(windows)* Use post-fullscreen size for initial scene

- *(linux)* Complete toolbar, keep-alive and fullscreen parity

- *(linux)* Avoid unsupported gtk is_fullscreen


## [0.2.2] - 2026-12-14

### Added

- *(windows)* Expose WebView2 developer tools


### Fixed

- *(windows)* Avoid overlay black flash and add GUI smoke test


### Other

- Merge remote-tracking branch 'origin/main' into feat/webview2-devtools

# Conflicts:
#	docs/DEVELOPMENT.md
#	src/platform/windows/webviews.rs


## [0.2.1] - 2026-12-10

### Fixed

- Ensure correct window focus behavior in headless mode


### Other

- Improve embedded cell interactions and prevent recursion (#1)


## [0.2.0] - 2026-12-09

### Added

- Enable SetProgram command based on external window embedding capability


### Fixed

- *(windows)* Hide the console window in release builds

- *(windows)* Report fatal errors with a message box when console is hidden


### Documentation

- Describe CI triggers and docs-only skip


### Other

- Publish nested Windows release artifacts



- Upgrade actions to Node 24 runtimes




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
