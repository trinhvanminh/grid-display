# Development guide

This is the maintainer handover for Grid Display: how the project is organized,
how to build and test it, and which invariants to preserve when changing it.

Release steps live in [`RELEASING.md`](RELEASING.md).

---

## 1. What you are maintaining

Grid Display is one Rust crate with three layers:

| Layer | Location | Rule |
| --- | --- | --- |
| Platform-independent core | `src/core`, `src/ui`, `src/webview` | No Win32, GTK, X11, Tao or Wry imports. Unit-testable anywhere. |
| Platform runtimes | `src/platform/linux`, `src/platform/windows` | Own every native handle and apply `Effect`s. |
| Entry point | `src/main.rs`, `src/lib.rs` | Thin wrapper around `platform::run()`. |

Supported targets:

- Linux x86_64 with GTK3 + WebKitGTK 4.1 (X11, XWayland, Wayland).
- Windows x86_64 with WebView2 and the VC++ 2015–2022 x64 runtime.

The current version is `0.1.0`. `rust-version = "1.92"` in `Cargo.toml`.

---

## 2. Toolchain and prerequisites

### Linux

- Rust stable 1.92 or newer with `rustfmt` and `clippy`.
- C toolchain and `pkg-config`.
- GTK 3, WebKitGTK 4.1 and X11 development headers.

Arch/CachyOS:

```bash
sudo pacman -S --needed base-devel rust clang pkgconf \
  gtk3 webkit2gtk-4.1 libx11
```

Debian/Ubuntu:

```bash
sudo apt install build-essential pkg-config libgtk-3-dev \
  libwebkit2gtk-4.1-dev libx11-dev clang
```

### Windows (native)

- Rust stable with the `x86_64-pc-windows-msvc` target.
- Visual Studio 2022 Build Tools with the **Desktop development with C++**
  workload and a Windows 10/11 SDK.
- Microsoft Edge WebView2 Runtime (for running, not for building).
- Visual C++ 2015–2022 Redistributable (for running).
- Inno Setup 6.3+ (only to build the installer).

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --target x86_64-pc-windows-msvc --release
```

### Cross-compiling Windows from Linux

- `rustup target add x86_64-pc-windows-msvc`
- `cargo install cargo-xwin --locked`
- LLVM tooling (`clang`, `clang-cl`, `lld-link`, `llvm-rc`, `llvm-lib`)

```bash
cargo check --target x86_64-pc-windows-msvc
cargo xwin build --target x86_64-pc-windows-msvc --release
```

`cargo-xwin` downloads the MSVC CRT and Windows SDK into its cache on first
use, so the first build is slow. The original development environment used an
isolated toolchain under `/tmp/opencode`; that is not required for normal work.

### On-demand Windows build from GitHub Actions

CI only validates (format, lint, tests, build) and never uploads artifacts.
When you need Windows binaries to test by hand, run the `Windows build`
workflow:

```bash
gh workflow run windows-build.yml
gh run watch
gh run download <run-id> -n grid-display-windows-exe
gh run download <run-id> -n grid-display-windows-setup
```

The workflow runs the test suite on `windows-latest`, builds the standalone
`grid-display.exe` and the Inno Setup installer, and uploads them as separate
artifacts with SHA-256 files. Both artifacts are kept for seven days. The
standalone executable is convenient for testing; the setup artifact exercises
installation and prerequisite handling. Tagged releases remain the only source
of official installers.

### CI triggers and docs-only changes

CI runs once per pull request and once on each push to `main`; pushes to a
feature branch do not start a separate run. Newer pushes to the same pull
request cancel the previous run.

A `Detect changes` job decides whether the Linux and Windows jobs need to run.
When a pull request only touches Markdown or `docs/`, those jobs are skipped.
Skipped jobs satisfy required status checks, so the pull request can still be
merged; this avoids the usual `paths-ignore` deadlock where a skipped workflow
never reports its required checks. If change detection itself fails, the heavy
jobs run anyway rather than being skipped.

---

## 3. First run

```bash
git clone <your-remote> grid-display
cd grid-display
./scripts/dev-check.sh
cargo run --release
```

`./scripts/dev-check.sh` runs exactly the project gate:

```text
cargo fmt --check
cargo clippy --all-targets
cargo test
cargo build --release
scripts/check-version.sh
```

To also check and build the Windows target:

```bash
WITH_WINDOWS=1 ./scripts/dev-check.sh
```

### Isolated profiles while testing

The application uses the real per-user state and WebView directories. Override
them so experiments never touch your daily state:

```bash
XDG_CONFIG_HOME=/tmp/grid-display/config \
XDG_DATA_HOME=/tmp/grid-display/data \
GDK_BACKEND=x11 \
RUST_LOG=grid_display=debug \
cargo run --release
```

Reset a test profile:

```bash
rm -rf /tmp/grid-display
```

### Wayland versus XWayland on Linux

- Native Wayland: no embedding; Niri picking uses `niri msg --json pick-window`.
- X11/XWayland: best-effort embedding and X11 picking.

```bash
# Native Wayland (default on a Wayland session)
cargo run --release

# XWayland
GDK_BACKEND=x11 cargo run --release
```

If a WebKit view renders blank on a particular compositor/GPU driver, first try:

```bash
WEBKIT_DISABLE_COMPOSITING_MODE=1 GDK_BACKEND=x11 cargo run --release
```

---

## 4. Repository map

```text
src/
  main.rs                    binary entry point
  lib.rs                     crate root
  core/
    config.rs                constants, colors, paths, PlatformCapabilities
    layout.rs                pure grid/zoom geometry and hit testing
    cell.rs                  cell model and URL normalization
    state.rs                 nine layouts, validation and repair
    persistence.rs           atomic JSON load/save, corrupt-file recovery
    events.rs                AppEvent, Effect, Scene, menu/prompt DTOs
    app.rs                   platform-independent controller
  ui/
    renderer.rs              shared display-list chrome renderer
    menu.rs                  context-menu HTML
    prompt.rs                text and grid-size prompt HTML
    toast.rs                 toast wording/state helpers
  webview/
    manager.rs               desired webviews derived from a Scene
  platform/
    traits.rs                native backend boundary
    mod.rs                   platform selection
    linux/
      mod.rs                 capabilities, runtime start
      runtime.rs             Tao event loop, effects, menus, prompts, picking
      window.rs              GTK overlay structure, Cairo chrome
      webviews.rs            WebKitGTK content/overlay lifetime
      x11.rs                 X11 connection, embedding, picking
      niri.rs                Niri IPC target/focus/pick
      pick.rs                pick control/cancellation
      power.rs               systemd-inhibit child
    windows/
      mod.rs                 capabilities, runtime start
      runtime.rs             Tao event loop and effects
      window.rs              window creation, work area, DPI, paint helpers
      chrome.rs              GDI chrome and layered-window canvas
      overlay.rs             layered hover/toast/pick-tip decoration
      webviews.rs            WebView2 content/overlay lifetime
      programs.rs            launch, embed, adopt, restore, pick support
      hotkeys.rs             global low-level keyboard hook
      pick.rs                global low-level mouse hook
      power.rs               SetThreadExecutionState
assets/app.manifest          DPI awareness, OS compatibility, long paths
packaging/linux/             desktop entry and install helper
packaging/windows/           Inno Setup script
scripts/                     developer and release gates
docs/                        this guide and the release guide
```

---

## 5. Control flow and invariants

Every interaction follows the same path:

```text
native event (GTK/Tao/hook)
        │
        ▼
    AppEvent
        │
        ▼
 App::handle(&mut self, event) -> Vec<Effect>
        │
        ├── persists state when needed
        └── returns an immutable Scene + effects
        │
        ▼
 platform runtime applies effects
 (reconcile webviews/programs, paint chrome, show overlays)
```

Preserve these invariants:

1. **The core stays portable.** Do not add GTK, X11, Tao, Wry or Win32 imports
   under `src/core`, `src/ui` or `src/webview`. Native types belong in
   `src/platform`.
2. **The platform never mutates `AppState` directly.** Send an `AppEvent`.
   Behaviour changes belong in `App::handle`.
3. **`Scene` is the single view truth.** Renderers consume it; they should not
   infer layout from native controls.
4. **Every `Effect` is handled by both runtimes.** Adding a variant forces you
   to update both platform `apply` implementations.
5. **Capabilities must be truthful.** `PlatformCapabilities` is a runtime
   promise. When a hook or embedding path fails, downgrade the flag and show an
   explanation instead of pretending.
6. **Never persist native handles.** Cells store a URL or an executable path.
   Adopted windows are restored, never terminated; launched processes are owned
   by Grid Display and are terminated.
7. **Save after meaningful changes and before exit.** Saves are atomic.
8. **Release everything.** Webviews, hooks, child processes, inhibitors and
   adopted windows must be cleaned up on cell reset, layout switch and exit.
   `std::process::exit` skips destructors, so the explicit shutdown path must
   release the Linux inhibitor itself.
9. **Keep menus/prompts as HTML overlays.** They are the only reliable way to
   get identical dark styling across Win32 and GTK.
10. **Do not change persisted paths or the Inno Setup `AppId`** without a
    migration plan. The paths and ID are user-visible compatibility contracts.

### Persistence compatibility

`Cell` uses `#[serde(default, flatten)]` for unknown fields, so fields written
by a newer version survive a round-trip. `AppState` does not currently carry a
schema version and unknown top-level fields are dropped. Before making a
breaking state change, add a schema version field and a migration path.

---

## 6. Where to change what

| Change | Start here |
| --- | --- |
| Colors, gaps, padding, fonts, toast timing | `src/core/config.rs`, `src/ui/renderer.rs`, `src/platform/*/window.rs` or `chrome.rs` |
| Grid geometry, captions, zoom layout | `src/core/layout.rs` (add unit tests) |
| Cell model, URL normalization | `src/core/cell.rs` |
| State repair, layout creation | `src/core/state.rs` |
| Load/save behavior, corrupt files | `src/core/persistence.rs` |
| Menu labels and menu HTML | `src/ui/menu.rs` |
| Prompt labels/validation | `src/ui/prompt.rs` |
| Zoom, input mode, shortcuts, layout switching | `src/core/app.rs`, `src/core/events.rs` |
| Webview reconciliation rules | `src/webview/manager.rs`, `src/platform/*/webviews.rs` |
| X11 embedding or picking | `src/platform/linux/x11.rs`, `runtime.rs` |
| Niri targeting/picking | `src/platform/linux/niri.rs` |
| Win32 embedding, adoption, restoration | `src/platform/windows/programs.rs` |
| Windows picking | `src/platform/windows/pick.rs`, `runtime.rs` |
| Windows shortcuts | `src/platform/windows/hotkeys.rs`, `runtime.rs` |
| Windows layered decoration | `src/platform/windows/overlay.rs`, `chrome.rs` |
| Capability reporting | `src/core/config.rs`, `src/platform/*/mod.rs` |

---

## 7. Adding a feature end to end

1. Model the interaction as an `AppEvent` (or reuse one).
2. Implement the decision in `App::handle` and return `Effect`s.
3. Add or extend a `Scene`/DTO if the view needs new data.
4. Add unit tests in the same module (`#[cfg(test)]`).
5. Handle new effects in **both** `src/platform/linux/runtime.rs` and
   `src/platform/windows/runtime.rs`.
6. Update native resources/lifetime code in the relevant platform modules.
7. Update capabilities if runtime reality changed.
8. Update `README.md`, `CHANGELOG.md` and, if the build/release process
   changed, `docs/DEVELOPMENT.md` / `docs/RELEASING.md`.
9. Run `./scripts/dev-check.sh` and, when touching Windows code,
   `WITH_WINDOWS=1 ./scripts/dev-check.sh`.
10. Manually exercise the feature on real Linux and Windows machines. Unit and
    controller tests do not cover embedding or live WebView behaviour; run the
    GUI smoke test for the platform you changed (`./scripts/smoke-gui.sh` on
    Linux, `pwsh ./scripts/smoke-gui.ps1` on Windows).

---

## 8. Testing

### Automated

```bash
cargo test
cargo test -- --nocapture
```

The suite covers layout geometry, state normalization, persistence recovery,
menu/prompt escaping and the shared renderer (47 unit tests). Integration tests
in `tests/feature_smoke.rs` drive the platform-independent `App` controller
through user-visible flows: adding websites, zoom, F2 input mode, context-menu
commands, layout switching, persistence, toasts and startup effects (15 tests).
Because they only exercise `src/core` and `src/ui`, they run on any host without
a display.

### GUI smoke tests

Linux:

```bash
./scripts/smoke-gui.sh
GRID_DISPLAY_BIN=target/release/grid-display ./scripts/smoke-gui.sh
./scripts/smoke-gui.sh --headless
```

Windows (PowerShell 7, interactive desktop with WebView2):

```powershell
pwsh ./scripts/smoke-gui.ps1
$env:GRID_DISPLAY_BIN = "target/release/grid-display.exe"; pwsh ./scripts/smoke-gui.ps1
pwsh ./scripts/smoke-gui.ps1 -KeepArtifacts
```

The scripts start a local web page, drive the real application, and verify
end-to-end flows that cannot be covered by the shared core tests:

- adding a website through the context menu and prompt
- opening/closing the overlay without flashing or blacking out the grid
- zooming a cell in and out
- F2 input mode
- mouse, wheel and keyboard input reaching the web view in input mode
- page zoom shortcuts

The Linux script uses `xdotool` and can run headlessly with `--headless`
(`xvfb-run`). The Windows script uses Win32 input/screenshot APIs and needs an
unlocked interactive desktop session.

The GUI smoke tests are intentionally not part of `cargo test`: they require a
real desktop session (and on Windows, WebView2). Both accept a prebuilt binary
(`GRID_DISPLAY_BIN` / `--bin` on Linux, `-Binary` / `GRID_DISPLAY_BIN` on
Windows) and can keep artifacts for debugging (`--keep-artifacts` /
`-KeepArtifacts`).

### Linux manual matrix

Run once with XWayland and once on native Wayland/Niri:

- [ ] Fresh profile starts as an empty 2×2 grid with the `+` hint.
- [ ] Right-click opens the menu with all required items.
- [ ] `Set web address...` loads a page; `https://` is added when omitted.
- [ ] Cookie/session survives an application restart.
- [ ] Click zooms; `Esc` leaves zoom; `F2` enables input; `Esc` in input mode
      does not leave zoom; mouse and keyboard reach the focused content.
- [ ] `Ctrl++`, `Ctrl+-`, and `Ctrl+0` adjust web-cell zoom both inside and outside F2 mode.
- [ ] Right-clicking a zoomed cell restores the other cells before opening its menu.
- [ ] `Reload / restart cell` reloads web pages and restarts launched programs.
- [ ] Captions appear/hide correctly; hover border is `#0078D7`.
- [ ] Grid-size prompt accepts 3×4 and persists.
- [ ] `Set name...`, `Clear cell`, `Exit` work.
- [ ] `Ctrl+1` / `Ctrl+2` switch layouts and save.
- [ ] X11: embed a test window, resize it, pick it, restore it on exit without
      terminating it.
- [ ] Layout switch/exit terminates launched programs but leaves adopted ones
      alive.
- [ ] Toast appears bottom-center for ~2.4 s.
- [ ] `systemd-inhibit --list` shows the inhibitor while running and none after
      exit.
- [ ] Native Wayland: embedding is reported unsupported, not faked.

### Windows manual matrix (must be completed by you)

The Windows backend builds on Windows, but these behaviors still need manual verification:

- [ ] Work-area sizing, taskbar avoidance, Per-Monitor V2 DPI changes.
- [ ] WebView2 content creation, navigation, bounds, focus, input mode.
- [ ] Website zoom shortcuts change WebView2 zoom both inside and outside F2 mode.
- [ ] Right-clicking a zoomed cell restores the other cells before opening its menu.
- [ ] Reload/restart works for web cells and launched programs after their window closes.
- [ ] F2 toggles input mode both ways while a WebView2 cell is focused.
- [ ] `Grid Display > Open developer tools` opens DevTools in a release build.
- [ ] `SetParent` embedding, resize, restore, z-order.
- [ ] Mouse picking, `WindowFromPoint`, UWP/`ApplicationFrameHost.exe` rejection.
- [ ] Low-level keyboard hooks, `Alt+F4`, hook-failure fallback.
- [ ] Layered hover/toast/pick-tip rendering and click-through behaviour.
- [ ] `SetThreadExecutionState` release on exit.
- [ ] Inno Setup install, automatic prerequisite installation, uninstall.

---

## 9. Debugging notes

### Both platforms

```bash
RUST_LOG=grid_display=debug cargo run
```

State and profile locations:

| Platform | State | WebView profile |
| --- | --- | --- |
| Windows | `%APPDATA%\GridDisplay\state.json` | `%LOCALAPPDATA%\GridDisplay\WebView2` |
| Linux | `$XDG_CONFIG_HOME/griddisplay/state.json` or `~/.config/griddisplay/state.json` | `$XDG_DATA_HOME/griddisplay/webview` or `~/.local/share/griddisplay/webview` |

A corrupt state file is renamed to `state.json.corrupt` (or `.corrupt-N`) and a
default state is used.

### Linux

- GTK3 has no `add_controller`; the runtime uses legacy `connect_*_event`
  signals and returns `glib::Propagation`.
- Overlay WebKit widgets are hidden/unparented immediately and dropped from a
  `glib::idle_add_local_once` callback. Dropping them inside their own IPC
  callback produces GLib-GObject criticals.
- XWayland reports top-level positions as `(0,0)`; use window-local coordinates
  when testing with `xdotool`.
- The program picker is a synchronous GTK `FileChooserDialog` on purpose. The
  xdg desktop portal can hang under Niri; do not replace it with `rfd`'s portal
  backend without re-testing on Niri.
- A compositor opacity rule (for example Niri `opacity 0.85`) also applies to
  Grid Display. Translucency may be the compositor, not the app.
- `systemd-inhibit` is session-scoped and must not require root.

### Windows

- Tao delivers `WM_PAINT` as `Event::RedrawRequested` and then calls
  `DefWindowProc`. Paint between `BeginPaint`/`EndPaint`; do not erase the
  background separately.
- The main window is borderless via `decorations(false)`; Tao removes the
  non-client area in `WM_NCCALCSIZE`.
- Layered windows require premultiplied BGRA pixels and `UpdateLayeredWindow`.
- New child WebView2 windows are placed above older siblings. Raise the overlay
  with `SetWindowPos(HWND_TOP)` when showing menus/prompts.
- The context menu and prompts are hosted in a separate transparent top-level
  window owned by the main window. A child WebView2 cannot blend with the
  GDI-painted grid, so it would hide native chrome; a DWM-transparent top-level
  window only draws the menu/dialog pixels and leaves the grid untouched. As an
  owned window it floats above the main window without becoming globally
  topmost, is excluded from the taskbar and hides when the main window does.
- `Window::request_redraw` only sets `RDW_INTERNALPAINT`, so the resulting
  `WM_PAINT` can have no update region. `chrome::paint_base` must then repaint
  the whole scene through `GetDC`; `BeginPaint` would clip every drawing
  operation away and leave GDI-painted cells black.
- Low-level hooks run on the thread that installed them. Hotkey state is
  thread-local for that reason.
- Store and restore the original parent/style/placement of adopted windows.
- `ApplicationFrameHost.exe` windows cannot be embedded; reject them with an
  explanation.
- Elevated targets cannot be embedded by a non-elevated instance (UIPI).
- The MSVC Rust target links the C runtime dynamically. Targets need the VC++
  redistributable; the installer embeds and installs it when missing.

---

## 10. Known gaps and trade-offs

These are deliberate or accepted for `0.1.0`:

- Windows runtime behaviour is unverified in the original environment.
- Browser automation is opt-in: `tests/feature_smoke.rs` covers controller
  behaviour headlessly. The GUI smoke tests (`scripts/smoke-gui.sh`,
  `scripts/smoke-gui.ps1`) require a real desktop session and are not run in CI.
- Reload/back are not exposed in the UI; navigation is tracked and a changed
  cell target reloads the webview.
- Single primary-monitor wall; no multi-monitor tiling.
- No custom application icon (the desktop entry uses a stock theme icon).
- No code signing, notarization or auto-update.
- English-only UI strings; no localization layer.
- No crash reporting or telemetry.
- Multiple instances share one state file; last writer wins.
- Uninstalling the Windows app leaves `%APPDATA%`/`%LOCALAPPDATA%` data behind.
- Linux global input interception/global overlays are not advertised or faked.
- The Windows picking/embedding APIs are best effort. Protected, elevated,
  UWP and some game/DRM windows cannot be embedded.

---

## 11. Handover checklist

- [ ] Create/push the Git remote and protect the default branch.
- [ ] Confirm `cargo fmt`, `clippy`, `test`, Linux release and Windows
      cross-build pass on your machine.
- [ ] Install the Windows target and verify `WITH_WINDOWS=1 ./scripts/dev-check.sh`.
- [ ] Prepare a Windows 10/11 test VM with WebView2 and the VC++ runtime.
- [ ] Complete the Windows manual matrix and update `README.md` accordingly.
- [ ] Decide whether to buy a code-signing certificate.
- [ ] Decide release cadence and who publishes tags.
- [ ] Keep the Inno Setup `AppId` stable across releases.
- [ ] Keep state/WebView directory names stable, or add migrations.
- [ ] Add a schema version before changing the JSON format incompatibly.
- [ ] Review the GitHub Actions workflows in `.github/workflows/` and enable
      them in your repository.
- [ ] Read [`RELEASING.md`](RELEASING.md) before the first release.
