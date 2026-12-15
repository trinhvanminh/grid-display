//! Launching, embedding and restoring external application windows.
//!
//! Windows can genuinely embed foreign top-level windows with `SetParent`. The
//! original style, parent and placement are saved so adopted windows can be put
//! back exactly where they were; processes Grid Display launched itself are
//! terminated on teardown. Windows that were merely adopted are never killed.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetClassNameW, GetParent, GetWindowLongPtrW, GetWindowPlacement,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, SetParent, SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, ShowWindow,
    GA_ROOT, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOWNA, SW_SHOWNOACTIVATE,
    WINDOWPLACEMENT, WS_BORDER, WS_CAPTION, WS_CHILD, WS_CLIPSIBLINGS, WS_DLGFRAME,
    WS_EX_APPWINDOW, WS_EX_DLGMODALFRAME, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_WINDOWEDGE,
    WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

use crate::core::cell::CellKind;
use crate::core::config::APP_NAME;
use crate::core::events::Scene;
use crate::core::layout::Rect;

const SEARCH_TIMEOUT: Duration = Duration::from_secs(12);
const EXE_MATCH_DELAY: Duration = Duration::from_millis(700);
const STARTING_STATUS: &str = "Starting program...";
const NO_WINDOW_STATUS: &str = "No window was found for this program.";
const CLOSED_STATUS: &str = "Window closed.";
const SELF_WINDOW_STATUS: &str = "Grid Display cannot be embedded inside itself.";

#[derive(Clone, Debug)]
pub(crate) struct WindowInfo {
    pub title: String,
    pub class: String,
    pub exe: Option<String>,
}

#[derive(Clone)]
struct SavedWindow {
    style: isize,
    ex_style: isize,
    parent: Option<HWND>,
    placement: WINDOWPLACEMENT,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaunchSpec {
    pub target: String,
    pub args: String,
    pub workdir: String,
    pub window_title_match: String,
    pub attach_running: bool,
    pub close_on_release: bool,
}

struct Instance {
    spec: LaunchSpec,
    child: Option<Child>,
    pid: Option<u32>,
    hwnd: Option<HWND>,
    adopted: bool,
    embedded: bool,
    saved: Option<SavedWindow>,
    launched_at: Instant,
    searched: bool,
    timeout_reported: bool,
    failed: bool,
    closed: bool,
    bounds: Rect,
    visible: bool,
    interactive: bool,
}

pub struct ProgramManager {
    instances: HashMap<usize, Instance>,
    pending_adopt: Option<(usize, HWND)>,
}

impl ProgramManager {
    pub fn new() -> Self {
        Self {
            instances: HashMap::new(),
            pending_adopt: None,
        }
    }

    /// Attach the next window created for `cell` to an already existing window
    /// instead of launching a process. Produced by the picker.
    pub fn set_pending_adopt(&mut self, cell: usize, hwnd: HWND) {
        self.pending_adopt = Some((cell, hwnd));
    }

    pub fn reconcile(
        &mut self,
        scene: &Scene,
        main: HWND,
        suppress: bool,
    ) -> Vec<(usize, Option<String>)> {
        let mut statuses = Vec::new();
        let desired: Vec<(usize, LaunchSpec, Rect, bool)> = scene
            .cells
            .iter()
            .filter(|cell| cell.kind == CellKind::Program && !cell.target.trim().is_empty())
            .map(|cell| {
                (
                    cell.index,
                    LaunchSpec {
                        target: cell.target.clone(),
                        args: cell.args.clone(),
                        workdir: cell.workdir.clone(),
                        window_title_match: cell.window_title_match.clone(),
                        attach_running: cell.attach_running,
                        close_on_release: cell.close_on_release,
                    },
                    cell.geometry.content,
                    cell.visible,
                )
            })
            .collect();

        let stale: Vec<usize> = self
            .instances
            .keys()
            .copied()
            .filter(|cell| !desired.iter().any(|(index, ..)| index == cell))
            .collect();
        for cell in stale {
            self.reset_cell(cell);
        }

        let mut used: HashSet<isize> = self
            .instances
            .values()
            .filter_map(|instance| instance.hwnd)
            .map(|hwnd| hwnd.0 as isize)
            .collect();

        for (cell, spec, bounds, visible) in desired {
            let changed = self
                .instances
                .get(&cell)
                .map(|instance| instance.spec != spec)
                .unwrap_or(false);
            if changed {
                self.reset_cell(cell);
            }
            if !self.instances.contains_key(&cell) {
                statuses.extend(self.create_instance(cell, spec.clone()));
            }

            self.poll_window(cell, &mut used);

            let Some(instance) = self.instances.get_mut(&cell) else {
                continue;
            };
            if instance.closed || instance.failed {
                continue;
            }
            let Some(hwnd) = instance.hwnd else {
                if instance.searched && !instance.adopted && !instance.timeout_reported {
                    instance.timeout_reported = true;
                    instance.failed = true;
                    statuses.push((cell, Some(NO_WINDOW_STATUS.to_string())));
                }
                continue;
            };

            if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
                instance.closed = true;
                instance.embedded = false;
                instance.visible = false;
                instance.interactive = false;
                statuses.push((cell, Some(CLOSED_STATUS.to_string())));
                continue;
            }

            if suppress {
                if instance.visible {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    instance.visible = false;
                }
                if instance.interactive {
                    unsafe {
                        let _ = EnableWindow(hwnd, false);
                    }
                    instance.interactive = false;
                }
                continue;
            }

            let interactive = scene.input_mode && scene.zoom == Some(cell);
            if !instance.embedded {
                match embed(hwnd, main, bounds, scene.scale) {
                    Ok(saved) => {
                        // `embed` shows the window, so record it as visible and
                        // let `place` hide it again when the cell is hidden.
                        instance.saved = Some(saved);
                        instance.embedded = true;
                        instance.visible = true;
                        instance.interactive = false;
                        instance.bounds = bounds;
                        statuses.push((cell, None));
                    }
                    Err(error) => {
                        tracing::warn!(%error, cell, "could not embed window");
                        instance.failed = true;
                        statuses.push((cell, Some(format!("Failed: {error}"))));
                        continue;
                    }
                }
            }

            if let Err(error) = place(instance, bounds, scene.scale, visible, interactive) {
                tracing::warn!(%error, cell, "could not position embedded window");
                instance.failed = true;
                statuses.push((cell, Some(format!("Failed: {error}"))));
            }
        }

        statuses
    }

    /// Periodic bookkeeping: finish adoption searches and notice windows the
    /// user closed themselves.
    pub fn tick(&mut self) -> Vec<(usize, Option<String>)> {
        let mut statuses = Vec::new();
        let mut used: HashSet<isize> = self
            .instances
            .values()
            .filter_map(|instance| instance.hwnd)
            .map(|hwnd| hwnd.0 as isize)
            .collect();
        let cells: Vec<usize> = self.instances.keys().copied().collect();
        for cell in cells {
            self.poll_window(cell, &mut used);
            let Some(instance) = self.instances.get_mut(&cell) else {
                continue;
            };
            if instance.closed || instance.failed {
                continue;
            }
            match instance.hwnd {
                None => {
                    if instance.searched && !instance.adopted && !instance.timeout_reported {
                        instance.timeout_reported = true;
                        instance.failed = true;
                        statuses.push((cell, Some(NO_WINDOW_STATUS.to_string())));
                    }
                }
                Some(hwnd) => {
                    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
                        instance.closed = true;
                        instance.embedded = false;
                        instance.visible = false;
                        instance.interactive = false;
                        statuses.push((cell, Some(CLOSED_STATUS.to_string())));
                    }
                }
            }
        }
        statuses
    }

    pub fn focus_cell(&self, cell: usize) {
        let Some(instance) = self.instances.get(&cell) else {
            return;
        };
        let Some(hwnd) = instance.hwnd else {
            return;
        };
        if !instance.embedded || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return;
        }
        unsafe {
            let _ = EnableWindow(hwnd, true);
        }
        focus_window(hwnd);
    }

    pub fn reset_cell(&mut self, cell: usize) {
        if let Some(mut instance) = self.instances.remove(&cell) {
            let restore = instance.adopted;
            if instance.embedded {
                restore_window(&mut instance, restore);
            }
            if !instance.adopted && instance.spec.close_on_release {
                if let Some(mut child) = instance.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }

    pub fn reset_all(&mut self) {
        let cells: Vec<usize> = self.instances.keys().copied().collect();
        for cell in cells {
            self.reset_cell(cell);
        }
        self.pending_adopt = None;
    }

    fn create_instance(&mut self, cell: usize, spec: LaunchSpec) -> Vec<(usize, Option<String>)> {
        let pending = self
            .pending_adopt
            .take()
            .and_then(|(pending_cell, hwnd)| (pending_cell == cell).then_some(hwnd));

        if let Some(hwnd) = pending {
            let window_exists = unsafe { IsWindow(Some(hwnd)).as_bool() };
            let self_window = window_exists && is_own_window(hwnd);
            let valid = window_exists && !self_window;
            self.instances.insert(
                cell,
                Instance {
                    spec,
                    child: None,
                    pid: window_pid(hwnd),
                    hwnd: valid.then_some(hwnd),
                    adopted: true,
                    embedded: false,
                    saved: None,
                    launched_at: Instant::now(),
                    searched: true,
                    timeout_reported: !valid,
                    failed: !valid,
                    closed: false,
                    bounds: Rect::default(),
                    visible: true,
                    interactive: false,
                },
            );
            return if valid {
                Vec::new()
            } else {
                vec![(
                    cell,
                    Some(if self_window {
                        SELF_WINDOW_STATUS.to_string()
                    } else {
                        CLOSED_STATUS.to_string()
                    }),
                )]
            };
        }

        if spec.attach_running {
            let mut used: HashSet<isize> = self
                .instances
                .values()
                .filter_map(|i| i.hwnd)
                .map(|hwnd| hwnd.0 as isize)
                .collect();
            if let Some(hwnd) = find_running_window(&spec, &mut used) {
                used.insert(hwnd.0 as isize);
                self.instances.insert(
                    cell,
                    Instance {
                        spec,
                        child: None,
                        pid: window_pid(hwnd),
                        hwnd: Some(hwnd),
                        adopted: true,
                        embedded: false,
                        saved: None,
                        launched_at: Instant::now(),
                        searched: true,
                        timeout_reported: false,
                        failed: false,
                        closed: false,
                        bounds: Rect::default(),
                        visible: true,
                        interactive: false,
                    },
                );
                return vec![(cell, None)];
            }
            // Fall through to launch if not found.
        }

        self.launch(cell, spec)
    }

    fn launch(&mut self, cell: usize, spec: LaunchSpec) -> Vec<(usize, Option<String>)> {
        let target = spec.target.trim().to_string();
        if target.is_empty() {
            return vec![(cell, Some("Failed: empty program path.".to_string()))];
        }
        if is_grid_display_executable(Path::new(&target)) {
            return vec![(cell, Some(SELF_WINDOW_STATUS.to_string()))];
        }
        let path = Path::new(&target);
        let mut command = if path.is_file() {
            Command::new(path)
        } else if !target.contains('/') && !target.contains('\\') && !target.trim().is_empty() {
            Command::new(&target)
        } else {
            return vec![(cell, Some(format!("Failed: program not found: {target}")))];
        };

        let args = split_args_windows(&spec.args);
        if !args.is_empty() {
            command.args(args);
        }
        let workdir = spec.workdir.trim();
        if !workdir.is_empty() {
            command.current_dir(workdir);
        } else if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            if path.is_file() {
                command.current_dir(parent);
            }
        }

        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match command.spawn() {
            Ok(child) => {
                let pid = child.id();
                self.instances.insert(
                    cell,
                    Instance {
                        spec,
                        child: Some(child),
                        pid: Some(pid),
                        hwnd: None,
                        adopted: false,
                        embedded: false,
                        saved: None,
                        launched_at: Instant::now(),
                        searched: false,
                        timeout_reported: false,
                        failed: false,
                        closed: false,
                        bounds: Rect::default(),
                        visible: false,
                        interactive: false,
                    },
                );
                vec![(cell, Some(STARTING_STATUS.to_string()))]
            }
            Err(error) => vec![(
                cell,
                Some(format!("Failed: could not start program ({error})")),
            )],
        }
    }

    fn poll_window(&mut self, cell: usize, used: &mut HashSet<isize>) {
        let Some(instance) = self.instances.get_mut(&cell) else {
            return;
        };
        if instance.hwnd.is_some()
            || instance.searched
            || instance.failed
            || instance.closed
            || instance.adopted
        {
            return;
        }
        let Some(pid) = instance.pid else {
            instance.searched = true;
            return;
        };
        let elapsed = instance.launched_at.elapsed();
        if elapsed > SEARCH_TIMEOUT {
            instance.searched = true;
            return;
        }
        let allow_exe_match = elapsed >= EXE_MATCH_DELAY;
        if let Some(hwnd) = find_window(pid, &instance.spec, used, allow_exe_match) {
            used.insert(hwnd.0 as isize);
            instance.hwnd = Some(hwnd);
            instance.searched = true;
        }
    }
}

impl Drop for ProgramManager {
    fn drop(&mut self) {
        self.reset_all();
    }
}

fn embed(hwnd: HWND, main: HWND, bounds: Rect, scale: f64) -> Result<SavedWindow> {
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        anyhow::bail!("window is no longer available");
    }
    if is_own_window(hwnd) {
        anyhow::bail!("{SELF_WINDOW_STATUS}");
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetWindowPlacement(hwnd, &mut placement);
    }
    let parent = unsafe { GetParent(hwnd).ok() };
    let saved = SavedWindow {
        style,
        ex_style,
        parent,
        placement,
    };

    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetParent(hwnd, Some(main));
    }

    let remove = WS_POPUP.0
        | WS_CAPTION.0
        | WS_THICKFRAME.0
        | WS_MINIMIZEBOX.0
        | WS_MAXIMIZEBOX.0
        | WS_SYSMENU.0
        | WS_BORDER.0
        | WS_DLGFRAME.0;
    let new_style = (style as u32 & !remove) | WS_CHILD.0 | WS_CLIPSIBLINGS.0;
    let remove_ex =
        WS_EX_APPWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_WINDOWEDGE.0 | WS_EX_DLGMODALFRAME.0;
    let new_ex = (ex_style as u32 & !remove_ex) | WS_EX_TOOLWINDOW.0;

    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, new_style as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex as isize);
    }

    let rect = physical(bounds, scale);
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        )
        .context("positioning embedded window")?;
    }
    Ok(saved)
}

fn place(
    instance: &mut Instance,
    bounds: Rect,
    scale: f64,
    visible: bool,
    interactive: bool,
) -> Result<()> {
    let Some(hwnd) = instance.hwnd else {
        return Ok(());
    };
    if !instance.embedded || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return Ok(());
    }

    if interactive != instance.interactive {
        unsafe {
            let _ = EnableWindow(hwnd, interactive);
        }
        instance.interactive = interactive;
        if interactive {
            focus_window(hwnd);
        }
    }

    let rect = physical(bounds, scale);
    let bounds_changed = instance.bounds != bounds;
    let visibility_changed = instance.visible != visible;

    if !visible && instance.visible {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    if bounds_changed || visibility_changed {
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | if visible {
                        SWP_SHOWWINDOW
                    } else {
                        Default::default()
                    },
            )
            .context("resizing embedded window")?;
        }
        if visible && !instance.visible {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNA);
            }
        }
    }

    instance.bounds = bounds;
    instance.visible = visible;
    Ok(())
}

fn restore_window(instance: &mut Instance, show: bool) {
    let Some(hwnd) = instance.hwnd else {
        return;
    };
    instance.embedded = false;
    instance.visible = false;
    instance.interactive = false;
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let Some(saved) = instance.saved.take() else {
        return;
    };
    unsafe {
        let _ = SetParent(hwnd, saved.parent);
        SetWindowLongPtrW(hwnd, GWL_STYLE, saved.style);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, saved.ex_style);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = SetWindowPlacement(hwnd, &saved.placement);
        if show {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

fn focus_window(hwnd: HWND) {
    unsafe {
        let target = GetWindowThreadProcessId(hwnd, None);
        let current = GetCurrentThreadId();
        if target != 0 && target != current {
            let _ = AttachThreadInput(current, target, true);
            let _ = SetFocus(Some(hwnd));
            let _ = AttachThreadInput(current, target, false);
        } else {
            let _ = SetFocus(Some(hwnd));
        }
    }
}

fn physical(rect: Rect, scale: f64) -> RECT {
    let scale = scale.max(0.1);
    let x = (rect.x * scale).round() as i32;
    let y = (rect.y * scale).round() as i32;
    let width = (rect.width * scale).round().max(1.0) as i32;
    let height = (rect.height * scale).round().max(1.0) as i32;
    RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

fn find_window(
    pid: u32,
    spec: &LaunchSpec,
    used: &HashSet<isize>,
    allow_exe_match: bool,
) -> Option<HWND> {
    let target = &spec.target;
    let target_exe = Path::new(target)
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .filter(|name| !name.is_empty());
    let title_match = spec.window_title_match.trim().to_ascii_lowercase();
    let own_pid = unsafe { GetCurrentProcessId() };
    let mut exe_match = None;
    for hwnd in top_level_windows() {
        if used.contains(&(hwnd.0 as isize)) {
            continue;
        }
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            continue;
        }
        let Some(window_pid) = window_pid(hwnd) else {
            continue;
        };
        if window_pid == own_pid || window_title(hwnd).trim().eq_ignore_ascii_case(APP_NAME) {
            continue;
        }
        let class = window_class(hwnd);
        if is_shell_class(&class) {
            continue;
        }
        if window_pid == pid {
            if executable_path(window_pid)
                .as_deref()
                .is_some_and(|path| is_grid_display_executable(Path::new(path)))
            {
                continue;
            }
            if !title_match.is_empty() {
                let title = window_title(hwnd).to_ascii_lowercase();
                if !title.contains(&title_match) {
                    continue;
                }
            }
            return Some(hwnd);
        }
        if allow_exe_match {
            let Some(target_exe) = &target_exe else {
                continue;
            };
            if unsafe { GetWindowTextLengthW(hwnd) } <= 0 {
                continue;
            }
            if let Some(exe) = executable_path(window_pid) {
                if is_grid_display_executable(Path::new(&exe)) {
                    continue;
                }
                let exe_name = Path::new(&exe)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_ascii_lowercase());
                if exe_name.as_deref() == Some(target_exe.as_str()) {
                    if !title_match.is_empty() {
                        let title = window_title(hwnd).to_ascii_lowercase();
                        if !title.contains(&title_match) {
                            continue;
                        }
                    }
                    if exe_match.is_none() {
                        exe_match = Some(hwnd);
                    }
                }
            }
        }
    }
    exe_match
}

fn find_running_window(spec: &LaunchSpec, used: &mut HashSet<isize>) -> Option<HWND> {
    let target = spec.target.trim();
    let target_exe = Path::new(target)
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .filter(|name| !name.is_empty());
    let title_match = spec.window_title_match.trim().to_ascii_lowercase();
    let own_pid = unsafe { GetCurrentProcessId() };
    for hwnd in top_level_windows() {
        if used.contains(&(hwnd.0 as isize)) {
            continue;
        }
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            continue;
        }
        let Some(window_pid) = window_pid(hwnd) else {
            continue;
        };
        if window_pid == own_pid || window_title(hwnd).trim().eq_ignore_ascii_case(APP_NAME) {
            continue;
        }
        let class = window_class(hwnd);
        if is_shell_class(&class) {
            continue;
        }
        let exe_ok = if let Some(target_exe) = &target_exe {
            executable_path(window_pid)
                .and_then(|exe| {
                    Path::new(&exe)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase())
                })
                .as_deref()
                == Some(target_exe.as_str())
        } else {
            false
        };
        let title_ok = if title_match.is_empty() {
            true
        } else {
            window_title(hwnd)
                .to_ascii_lowercase()
                .contains(&title_match)
        };
        if title_match.is_empty() {
            if exe_ok {
                return Some(hwnd);
            }
        } else if title_ok && (exe_ok || target_exe.is_none()) {
            return Some(hwnd);
        }
    }
    None
}

fn split_args_windows(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

fn is_shell_class(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "Windows.UI.Core.CoreWindow"
            | "ApplicationFrameWindow"
    )
}

pub(crate) fn window_info(hwnd: HWND) -> Option<WindowInfo> {
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let pid = window_pid(hwnd)?;
    Some(WindowInfo {
        title: window_title(hwnd),
        class: window_class(hwnd),
        exe: executable_path(pid),
    })
}

/// Reject a window that belongs to Grid Display itself.
pub(crate) fn is_own_window(hwnd: HWND) -> bool {
    let Some(pid) = window_pid(hwnd) else {
        return true;
    };
    pid == unsafe { GetCurrentProcessId() }
        || window_title(hwnd).trim().eq_ignore_ascii_case(APP_NAME)
        || executable_path(pid)
            .as_deref()
            .is_some_and(|path| is_grid_display_executable(Path::new(path)))
}

fn is_grid_display_executable(path: &Path) -> bool {
    let name_matches = path.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        name.eq_ignore_ascii_case("grid-display.exe") || name.eq_ignore_ascii_case("grid-display")
    });
    if name_matches {
        return true;
    }

    static CURRENT_EXECUTABLE: OnceLock<Option<String>> = OnceLock::new();
    let current = CURRENT_EXECUTABLE.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .map(|path| normalized_path(&path))
    });
    current
        .as_deref()
        .is_some_and(|current| current == normalized_path(path))
}

fn normalized_path(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub(crate) fn root_window(hwnd: HWND) -> HWND {
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.is_invalid() {
        hwnd
    } else {
        root
    }
}

pub(crate) fn window_title(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    if length <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; length as usize + 1];
    let written = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if written <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..written as usize])
}

pub(crate) fn window_class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let written = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if written <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..written as usize])
}

pub(crate) fn window_pid(hwnd: HWND) -> Option<u32> {
    let mut pid = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (thread != 0 && pid != 0).then_some(pid)
}

pub(crate) fn executable_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        // Long paths and extended-length paths can exceed MAX_PATH.
        let mut buffer = vec![0u16; 32_768];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(process);
        if result.is_err() || size == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

fn top_level_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<HWND>);
        list.push(hwnd);
        BOOL(1)
    }

    let mut list = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::is_grid_display_executable;
    use std::path::Path;

    #[test]
    fn identifies_grid_display_executable_names_case_insensitively() {
        assert!(is_grid_display_executable(Path::new(
            r"C:\Apps\GRID-DISPLAY.EXE"
        )));
        assert!(is_grid_display_executable(Path::new(
            r"C:\Apps\Grid-Display"
        )));
        assert!(!is_grid_display_executable(Path::new(
            r"C:\Apps\notepad.exe"
        )));
    }

    #[test]
    fn identifies_the_current_executable_even_if_renamed() {
        let current = std::env::current_exe().expect("test executable path");
        assert!(is_grid_display_executable(&current));
    }
}
