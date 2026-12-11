# Grid Display

Grid Display is a cross-platform Rust desktop application that tiles live web
pages and external desktop application windows into a configurable grid. One
borderless window fills the primary work area with a dark, gap-separated grid;
each cell can hold a web page or another application's window.

- **Windows:** Tao + WebView2 (Wry), native Win32 window embedding, native
  window picking, global keyboard shortcuts, layered click-through decoration.
- **Linux:** Tao + WebKitGTK 4.1 (Wry), best-effort X11/XWayland embedding,
  X11 window picking, and honest compositor integration on Niri/Wayland.

The application is intentionally a single shared core with two native runtimes.
The core has no Win32, X11 or GTK dependencies and is unit-tested on any host.

---

## Features

- Borderless window covering the primary monitor work area (taskbar aware).
- 1–6 rows and columns per layout; default 2 × 2.
- Three-pixel gaps, two-pixel inner padding, black background, `#1C1C1C` cells.
- Optional 22 px caption (`#2D2D2D`, white text) when a cell has a name.
- Empty cells show a large `+` and the hint
  `Right-click to add a web page or program`.
- **Web cells** use a persistent WebView profile (cookies, local storage,
  sessions). Bare addresses get `https://` automatically.
- **Program cells** launch an executable or attach an already-open window.
  - Windows: real `SetParent` embedding with original style/placement saved.
  - Linux X11/XWayland: best-effort `XReparentWindow` embedding.
  - Linux Wayland/Niri: compositor-managed targeting through `niri` IPC, with
    an explicit note instead of pretending to embed.
- **Zoom:** click a cell to fill the grid area; captions and other cells hide,
  while web pages and program state stay alive.
- **Input mode:** while zoomed, `F2` toggles keyboard/mouse input to the content;
  browser zoom shortcuts `Ctrl++`, `Ctrl+-` and `Ctrl+0` work in both modes;
  `Esc` leaves zoom only when input mode is off.
- **Website zoom:** `Ctrl++`, `Ctrl+-` and `Ctrl+0` zoom/reset the selected web
  cell whether or not F2 input mode is active.
- **Nine layouts:** `Ctrl+1` … `Ctrl+9`, created on demand as empty 2 × 2 grids.
- Dark in-window context menu with the shared menu/prompt overlays.
- Toast messages in the bottom-centre of the screen.
- Persistent JSON state plus a persistent WebView data directory.
- Session-scoped sleep/idle inhibition while the grid is displayed.
- Clean shutdown: launched processes are terminated, adopted windows are
  restored but never killed, webviews are closed, inhibitors are released.

---

## Architecture

```
src/
  main.rs                 thin entry point
  lib.rs                  crate root
  core/
    config.rs             constants, colors, paths, PlatformCapabilities
    layout.rs             pure grid/zoom geometry and hit testing
    cell.rs               cell model and URL normalization
    state.rs              nine layouts, validation/normalization
    persistence.rs        atomic JSON load/save, corrupt-file recovery
    events.rs             AppEvent / Effect / Scene / render DTOs
    app.rs                platform-independent controller
  ui/
    renderer.rs           shared display-list chrome renderer
    menu.rs               context-menu HTML
    prompt.rs             text / grid-size prompt HTML
    toast.rs              shared toast wording/state helpers
  webview/
    manager.rs            desired webview instances derived from a Scene
  platform/
    traits.rs             native backend boundary
    linux/                Tao + GTK3 + WebKitGTK + X11 + Niri runtime
    windows/              Tao + WebView2 + Win32 runtime
assets/app.manifest       DPI awareness, OS compatibility, long paths
packaging/linux/          desktop entry and install helper
packaging/windows/        Inno Setup script
scripts/                  developer and release gates
docs/                     development and release handover
.github/workflows/        CI and tag-triggered release pipelines
```

The core owns all behavior: zoom, mode changes, menus, prompts, layout
switching, persistence and validation. It emits an immutable `Scene` plus
`Effect`s. Each platform runtime applies effects to native objects and renders
the same scene.

- Linux chrome is drawn with Cairo into GTK drawing areas. A `GtkOverlay`
  separates the base layer, the pointer-capture/decoration layer and the
  HTML overlay views. X11 embedding uses a separate `Xlib` connection.
- Windows chrome is drawn with GDI on `WM_PAINT`. Content lives in WebView2
  child HWNDs and programs are embedded with `SetParent`. Hover borders,
  toasts and the picking tip are painted into layered, click-through,
  no-activate top-level windows so they float above native children.
- Menus and prompts are Wry HTML surfaces on both platforms, which keeps the
  exact dark styling identical and avoids native menu theming differences.

---

## Building on Linux

### Requirements

- Rust stable 1.92 or newer
- GTK 3 development files
- WebKitGTK 4.1 development files
- X11 development headers (for the X11/XWayland backend)
- A C linker/toolchain (`clang`/`gcc`, `pkg-config`)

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

### Build and test

```bash
cargo fmt --check
cargo clippy --all-targets
cargo test
cargo build --release
```

The same gate is available as a script. Add `WITH_WINDOWS=1` to also check and
cross-build the Windows target:

```bash
./scripts/dev-check.sh
WITH_WINDOWS=1 ./scripts/dev-check.sh
```

Linux executable:

```
target/release/grid-display
```

### Install for the current user

```bash
install -Dm755 target/release/grid-display ~/.local/bin/grid-display
install -Dm644 packaging/linux/grid-display.desktop \
  ~/.local/share/applications/grid-display.desktop
```

Or build a relocatable release tarball with an install helper:

```bash
./scripts/package-linux.sh
tar -tzf dist/linux/grid-display-*.tar.gz
```

On a Wayland session where X11 embedding/picking is wanted, launch with XWayland:

```bash
GDK_BACKEND=x11 grid-display
```

The desktop entry calls `grid-display`. Edit its `Exec=` line (for example to
`env GDK_BACKEND=x11 grid-display`) if you want XWayland by default.

---

## Building for Windows x64

### Native Windows build

Install the Microsoft C++ Build Tools, Rust, and the MSVC target, then:

```powershell
cargo build --target x86_64-pc-windows-msvc --release
```

Executable:

```
target\x86_64-pc-windows-msvc\release\grid-display.exe
```

`build.rs` embeds `assets/app.manifest` (Per-Monitor V2 DPI awareness, Windows
10/11 compatibility, long paths).

### Cross-compilation from Linux

```bash
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked

cargo check --target x86_64-pc-windows-msvc
cargo xwin build --target x86_64-pc-windows-msvc --release
```

Executable produced by this repository:

```
target/x86_64-pc-windows-msvc/release/grid-display.exe
```

The MSVC build links `WebView2Loader` statically, so no extra DLL is required.
The target machine needs:

- Microsoft Edge **WebView2 Evergreen Runtime** (ships with current Windows
  10/11/Edge installations; otherwise install it from Microsoft).
- **Microsoft Visual C++ 2015–2022 Redistributable (x64)**, because the Rust
  MSVC target links the C runtime dynamically.

The Inno Setup script downloads and embeds both prerequisites, then installs
them silently when they are missing.

### Windows installer

`packaging/windows/grid-display.iss` is an Inno Setup 6.3+ script. Build the
executable first, then run this from PowerShell:

```powershell
.\scripts\package-windows.ps1
```

The script reads the version from `Cargo.toml`, downloads and embeds the
WebView2 and VC++ runtime installers, and passes everything to Inno Setup.
The installer is written to `dist\windows\GridDisplay-<version>-x64-setup.exe`.
It installs for all users, offers a desktop shortcut, and installs missing
runtime prerequisites silently.

---

## Development and release

Everything needed to take over maintenance is in [`docs/`](docs/):

| Document | Contents |
| --- | --- |
| [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) | Architecture, invariants, repo map, dev loop, debugging notes, manual test matrices, known gaps, handover checklist |
| [`docs/RELEASING.md`](docs/RELEASING.md) | Versioning, release checklist, Linux and Windows packaging, signing, publishing, CI, rollback, ownership handover |
| [`CHANGELOG.md`](CHANGELOG.md) | User-visible history |

Helper scripts:

```bash
./scripts/dev-check.sh                 # fmt, clippy, test, release build, versions
WITH_WINDOWS=1 ./scripts/dev-check.sh  # also Windows check + cargo-xwin build
./scripts/check-version.sh             # verify all version references
./scripts/package-linux.sh             # tarball + SHA-256 in dist/linux
```

`.github/workflows/ci.yml` runs the same checks on Linux and Windows once per
pull request and once on each push to `main`; feature-branch pushes only trigger
the pull-request run. Repeated pushes to a PR cancel the previous run. Pull
requests that only touch Markdown or `docs/` skip the Linux and Windows jobs;
the skipped checks still satisfy the required checks, so those PRs merge
normally. `.github/workflows/windows-build.yml` is a manual `workflow_dispatch`
job that uploads separate standalone `.exe` and Inno Setup installer artifacts
for testing.
`.github/workflows/release.yml` builds both artifacts and publishes a GitHub
release when a `v*` tag is pushed. Review and test the workflows in your own
repository before relying on them; they were not executed here.

---

## Using Grid Display

| Action | Result |
| --- | --- |
| Left-click a cell (view mode) | Zoom into that cell |
| Left-click the zoomed cell | Leave zoom |
| Right-click a cell | Open the cell context menu |
| `F2` while zoomed | Toggle input mode (web page / program receives keys) |
| `Ctrl` + `+` / `-` in input mode | Zoom the web page in / out |
| `Ctrl` + `0` in input mode | Reset web page zoom |
| `Ctrl` + scroll in input mode | Zoom the web page in / out |
| `Esc` while zoomed, input mode off | Leave zoom |
| `Esc` while input mode on | Sent to the content, does not leave zoom |
| `Ctrl++`, `Ctrl+-`, `Ctrl+0` on a zoomed web cell | Website zoom in, zoom out, reset, including in F2 mode |
| `Ctrl+1` … `Ctrl+9` outside input mode | Switch to that layout |
| `Alt+F4` (Windows) / native close (Linux) | Exit |

Context menu:

- `Set web address...`
- `Set program...`
- `Pick open window...`
- `Set name...`
- `Reload / restart cell`
- `Zoom in`, `Zoom out`, `Reset website zoom` (web cells)
- `Clear cell`
- `Grid size (rows, columns)...`
- `Exit`

Windows URL cells also keep the native WebView2 context menu and append
`Open developer tools`. Release builds include WebView2 DevTools support.

Behaviour notes:

- Web addresses without a scheme get `https://`; `http`, `https`, `file`,
  `data`, `about`, `blob` and `view-source` are preserved.
- Empty or whitespace-only addresses are rejected with a toast.
- A grid change clamps rows and columns to 1–6.
- Switching layouts tears down the previous layout's webviews, launched
  processes and embedding; newly requested layouts are created as empty 2 × 2.
- A cell name is shown as a 22 px caption. Captions are hidden while zoomed.
- Picked windows are persisted as an executable path, so they are launched
  again on restart rather than restoring a stale window handle.

---

## Persistent data

| Data | Windows | Linux |
| --- | --- | --- |
| State | `%APPDATA%\GridDisplay\state.json` | `$XDG_CONFIG_HOME/griddisplay/state.json` or `~/.config/griddisplay/state.json` |
| WebView profile | `%LOCALAPPDATA%\GridDisplay\WebView2` | `$XDG_DATA_HOME/griddisplay/webview` or `~/.local/share/griddisplay/webview` |

The JSON schema is identical on both platforms. No native window handles,
process IDs or webview handles are stored. Missing, empty, corrupt or
structurally invalid state is recovered without failing to start:

- Corrupt JSON is renamed to `state.json.corrupt` (or `.corrupt-N`).
- Invalid grid sizes, layout numbers and cell counts are repaired.
- Unknown fields in a cell are preserved on round-trip.
- Saves are written to a temporary file and atomically renamed.

### Reset saved layouts

Close Grid Display before resetting its state. Back up and remove only
`state.json` to reset the layouts and cells; the application creates a fresh
default state the next time it starts.

Linux (default XDG location; if `XDG_CONFIG_HOME` is set, use that directory
instead of `~/.config`):

```bash
cp ~/.config/griddisplay/state.json ~/.config/griddisplay/state.json.bak
rm ~/.config/griddisplay/state.json
```

Windows PowerShell:

```powershell
Copy-Item "$env:APPDATA\GridDisplay\state.json" "$env:APPDATA\GridDisplay\state.json.bak"
Remove-Item "$env:APPDATA\GridDisplay\state.json"
```

This does not clear WebView cookies, local storage or sessions. To reset those
as well, close the app and remove the separate WebView profile directory from
the table above.

---

## Platform support and limitations

### Runtime capabilities

The application reports what the current backend can really do through
`PlatformCapabilities`:

| Backend | Embed windows | Pick windows | Global input | Global overlay | WebView |
| --- | --- | --- | --- | --- | --- |
| Windows | Yes (`SetParent`) | Yes (mouse hook) | Yes (keyboard hook) | Yes (layered window) | Yes |
| Linux X11 / XWayland | Best effort | Yes | No | No (in-window) | Yes |
| Linux Wayland + Niri | No | Yes (Niri IPC) | No | No (in-window) | Yes |
| Linux Wayland, other | No | No | No | No (in-window) | Yes |

When the Windows keyboard hook cannot be installed, the runtime falls back to
Tao keyboard events and reports `can_intercept_global_input = false`. Likewise,
a failed mouse-hook installation downgrades `can_pick_external_windows`.

### Windows

- Real embedding works for classic Win32 top-level windows. Some applications
  refuse reparenting or behave badly when resized.
- Windows Store/UWP apps hosted by `ApplicationFrameHost.exe` are rejected with
  an explanation; they cannot be embedded this way.
- An elevated application cannot be embedded by a non-elevated Grid Display
  because of UIPI. Run both at the same integrity level.
- Protected content (DRM, some games, some security software) may not render.
- Global low-level hooks can be blocked by security software or policy.
- The WebView2 Evergreen Runtime and the VC++ 2015–2022 x64 Redistributable
  must be present.
- The primary monitor's work area is used. Moving the window to another monitor
  triggers DPI/resize handling, but the application is designed as a
  single-monitor wall rather than a multi-monitor tiler.
- Multiple running instances share the same state file; the last writer wins.

### Linux

- Native Wayland does not let a client embed another application's surface or
  position it at absolute coordinates. Grid Display does not fake this.
- On X11/XWayland, embedding is best effort: override-redirect windows, some
  toolkits and some compositor policies can prevent it.
- Window picking on X11 is implemented with the X server; on Niri it uses
  `niri msg --json pick-window`. Other Wayland compositors report
  `Window picking is not supported by this compositor.`
- Program cells picked through Niri are focused through compositor IPC; they are
  not embedded and are clearly marked as compositor-managed.
- Global input interception and global overlays are not advertised. Menus,
  prompts, hover borders and toasts are in-window surfaces.
- Sleep/idle inhibition uses a session-scoped `systemd-inhibit` child. It does
  not require root. Without `systemd-inhibit`, the app still runs but may not
  prevent sleep.
- The Linux file picker is a synchronous GTK `FileChooserDialog`; the xdg
  desktop portal is avoided because it can hang under some compositors.
- Compositor-level opacity/window rules (for example a Niri `opacity` rule)
  apply to Grid Display like any other window and can make it translucent.

### Both platforms

- Adopted external windows are restored to their original parent, style and
  placement on exit and are never terminated.
- Processes launched by Grid Display itself are terminated when their cell is
  cleared, a layout is switched, or the app exits.
- If a program spawns a separate process that owns its window, that window may
  not be tracked as part of the launched process.

---

## Verification status

### Automated checks performed

| Command | Result |
| --- | --- |
| `cargo fmt --check` | Passed |
| `cargo clippy --all-targets` | Passed (no warnings) |
| `cargo test` | 47 passed, 0 failed |
| `cargo build --release` | Passed |
| `cargo check --target x86_64-pc-windows-msvc` | Passed |
| `cargo xwin build --target x86_64-pc-windows-msvc --release` | Passed |
| `./scripts/check-version.sh` | Passed |
| `./scripts/package-linux.sh` | Passed; tarball and SHA-256 verified |
| Tarball install + release smoke test | Passed |

### Linux runtime tested

Interaction-tested on CachyOS with Niri 26.04, GTK 3.24.52, WebKitGTK 4.1
2.54.4, using `GDK_BACKEND=x11`/XWayland:

- Page loading and persistent WebView data directory.
- Click-to-zoom, `Esc` to leave zoom, `F2` input-mode toggle, input-mode `Esc`
  passthrough.
- `Ctrl+1`/`Ctrl+2` layout switching with persistence.
- Context menu, prompts, grid-size changes, naming, clearing cells, exit.
- X11 embedding of a test window and X11 picking/adoption.
- Adopted window restored on quit; launched test process terminated.

A final release-binary smoke test started the app, detected X11 capabilities
(`embed=true`, `pick=true`), resized to the work area and ran until it was
stopped by the test timeout.

### Windows runtime: compile-verified only

This environment cannot run Windows binaries. The Windows backend compiles for
`x86_64-pc-windows-msvc`, but the following need testing on a real Windows
machine:

1. Borderless work-area sizing and Per-Monitor V2 DPI changes.
2. WebView2 creation, navigation, bounds, focus and input-mode hit testing.
3. Native `SetParent` embedding, resize, restore and z-order.
4. Mouse picking, `WindowFromPoint`, UWP/ApplicationFrameHost rejection.
5. Low-level keyboard hook shortcuts, Alt+F4, and hook-failure fallback.
6. Layered hover/toast/picking-tip rendering and click-through behaviour.
7. `SetThreadExecutionState` release during normal exit.
8. Inno Setup installation and WebView2 runtime detection.

---

## Assumptions and design defaults

- The grid covers the **primary** monitor work area. A single instance behaves
  as a dedicated wall display rather than a general window manager.
- `Segoe UI` is used on Windows; the system sans font is used on Linux.
- Windows uses the MSVC toolchain and an Evergreen WebView2 Runtime.
- Linux Wayland support is compositor-specific; Niri is the only compositor
  with an implemented picking/focus IPC path.
- Menus and prompts are implemented as HTML overlays to guarantee identical
  dark styling and avoid native menu theming differences.
- Picked/adopted windows are identified by executable path for persistence;
  runtime handle reuse across restarts is deliberately not attempted.
